//! Read the private latest-frame export from a real XR compositor.
//! Pixels are CPU readback for now; never substitute desktop capture.
use anyhow::{Context, Result, ensure};
use std::{fs::File, os::unix::fs::FileExt};
const HEADER: usize = 256;
const MAX_EYE_DIMENSION: usize = 4096;
const EYE_BYTES: usize = MAX_EYE_DIMENSION * MAX_EYE_DIMENSION * 4;
pub(crate) const MAP_BYTES: usize = HEADER + 2 * EYE_BYTES;
pub(crate) struct RawFrame {
    pub sequence: u64,
    pub predicted_time: i64,
    pub width: u16,
    pub height: u16,
    pub views: [f32; 22],
    pub bgra: Vec<u8>,
    /// 0 = owned Monado LOCAL space; 1 = external compositor, which the headset
    /// could not place without [`ensure_aligned`].
    pub origin: u32,
    /// External producers only (export version 3): the rendering head pose in
    /// the producer's own space, paired with these eyes.
    pub head: Option<[f32; 7]>,
}
fn valid_eye_geometry(w: usize, h: usize) -> bool {
    (64..=MAX_EYE_DIMENSION).contains(&w)
        && w % 2 == 0
        && (64..=MAX_EYE_DIMENSION).contains(&h)
        && h % 2 == 0
}
/// Both clocks are host CLOCK_MONOTONIC; PICO timestamps must not be compared here.
pub(crate) fn fresh_at(predicted_time: i64, now: i64) -> bool {
    predicted_time > 0
        && now > 0
        && predicted_time.saturating_sub(now) <= 100_000_000
        && now.saturating_sub(predicted_time) <= 250_000_000
}
/// Frame-period-scaled staleness gate (1.5 frames, clamped to 40..=250 ms)
/// matching `pico-connect-linux`'s pre-encode age check.
pub(crate) fn fresh_at_budget(predicted_time: i64, now: i64, frame_period_ns: i64) -> bool {
    let max_age = frame_period_ns
        .saturating_mul(3)
        .checked_div(2)
        .unwrap_or(250_000_000)
        .clamp(40_000_000, 250_000_000);
    predicted_time > 0
        && now > 0
        && predicted_time.saturating_sub(now) <= 100_000_000
        && now.saturating_sub(predicted_time) <= max_age
}
pub(crate) fn fresh_for_budget(predicted_time: i64, frame_period_ns: i64) -> bool {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return false;
    }
    fresh_at_budget(
        predicted_time,
        now.tv_sec
            .saturating_mul(1_000_000_000)
            .saturating_add(now.tv_nsec),
        frame_period_ns,
    )
}
pub(crate) fn fresh(predicted_time: i64) -> bool {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return false;
    }
    fresh_at(
        predicted_time,
        now.tv_sec
            .saturating_mul(1_000_000_000)
            .saturating_add(now.tv_nsec),
    )
}
/// Reusable buffers for reading the compositor export without reallocating
/// 32-64 MiB per frame on the producer hot path.
#[derive(Default)]
pub(crate) struct Reader {
    eye_scratch: Vec<u8>,
    bgra_pool: Vec<u8>,
}
impl Reader {
    pub(crate) fn recycle(&mut self, bgra: Vec<u8>) {
        if bgra.capacity() > 0 && bgra.capacity() <= EYE_BYTES * 2 {
            self.bgra_pool = bgra;
        }
    }
    pub(crate) fn read_latest(&mut self, file: &File, previous: u64) -> Result<Option<RawFrame>> {
        let mut header = [0u8; HEADER];
        file.read_exact_at(&mut header, 0)?;
        let u32_at = |offset| u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
        let u64_at = |offset| u64::from_le_bytes(header[offset..offset + 8].try_into().unwrap());
        let guard = u64_at(0);
        if guard == 0 || guard & 1 != 0 {
            return Ok(None);
        }
        let version = u32_at(12);
        ensure!(
            &header[8..12] == b"OUST" && matches!(version, 2 | 3),
            "invalid compositor export version"
        );
        let origin = u32_at(44);
        ensure!(origin <= 1, "invalid compositor coordinate space");
        let head = if version == 3 {
            let mut pose = [0f32; 7];
            for (i, value) in pose.iter_mut().enumerate() {
                *value = f32::from_le_bytes(header[136 + i * 4..140 + i * 4].try_into().unwrap());
            }
            ensure!(
                pose.iter().all(|v| v.is_finite())
                    && pose[..3].iter().all(|v| v.abs() <= 1000.)
                    && (0.98..=1.02).contains(&pose[3..].iter().map(|v| v * v).sum::<f32>()),
                "invalid compositor head pose"
            );
            Some(pose)
        } else {
            None
        };
        ensure!(
            origin == 0 || head.is_some(),
            "external compositor export lacks the rendering head pose"
        );
        // Producer frame IDs restart at one when an attached application restarts.
        // The export inode's seqlock serial persists across producer ownership, so
        // use completed publications as the transport sequence (same generation).
        ensure!(u64_at(16) > 0, "invalid compositor source frame id");
        let sequence = guard / 2;
        if sequence <= previous {
            return Ok(None);
        }
        let timestamp = u64_at(24);
        let w = u32_at(32) as usize;
        let h = u32_at(36) as usize;
        ensure!(
            valid_eye_geometry(w, h)
                && u32_at(40) == 1
                && timestamp > 0
                && timestamp <= i64::MAX as u64,
            "invalid compositor frame geometry/time"
        );
        let mut views = [0f32; 22];
        for (i, v) in views.iter_mut().enumerate() {
            *v = f32::from_le_bytes(header[48 + i * 4..52 + i * 4].try_into().unwrap());
        }
        for eye in views.chunks_exact(11) {
            ensure!(eye.iter().all(|v| v.is_finite()), "invalid compositor view");
            let norm: f32 = eye[3..7].iter().map(|v| v * v).sum();
            ensure!(
                (0.98..=1.02).contains(&norm)
                    && eye[..3].iter().all(|v| v.abs() <= 1000.)
                    && eye[7..].iter().all(|v| v.abs() < 1.56)
                    && eye[8] - eye[7] > 0.05
                    && eye[9] - eye[10] > 0.05,
                "invalid compositor pose/FOV"
            );
        }
        let eye_bytes = w * h * 4;
        let sbs_bytes = w * h * 8;
        let mut bgra = std::mem::take(&mut self.bgra_pool);
        if bgra.len() != sbs_bytes {
            bgra.resize(sbs_bytes, 0);
        }
        if self.eye_scratch.len() != eye_bytes {
            self.eye_scratch.resize(eye_bytes, 0);
        }
        // Exported eye pixels are tightly packed. One read per eye avoids a
        // syscall for every scanline at headset frame rates; reuse both buffers.
        for eye in 0..2 {
            file.read_exact_at(&mut self.eye_scratch, (HEADER + eye * EYE_BYTES) as u64)?;
            for (y, row) in self.eye_scratch.chunks_exact(w * 4).enumerate() {
                let output = &mut bgra[y * w * 8 + eye * w * 4..y * w * 8 + (eye + 1) * w * 4];
                for (src, dst) in row.chunks_exact(4).zip(output.chunks_exact_mut(4)) {
                    dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
                }
            }
        }
        let mut after = [0; 8];
        file.read_exact_at(&mut after, 0)?;
        if u64::from_le_bytes(after) != guard {
            self.recycle(bgra);
            return Ok(None);
        }
        Ok(Some(RawFrame {
            sequence,
            predicted_time: timestamp as i64,
            width: (w * 2) as u16,
            height: h as u16,
            views,
            bgra,
            origin,
            head,
        }))
    }
}
/// An export whose seqlock guard is still zero has never been published:
/// distinguishing "no new frame yet" from "no producer ever wrote here".
/// Read errors answer `false`, so a claim is never made from a failed read.
pub(crate) fn never_published(file: &File) -> bool {
    let mut guard = [0u8; 8];
    file.read_exact_at(&mut guard, 0).is_ok() && u64::from_le_bytes(guard) == 0
}
pub(crate) fn read_latest(file: &File, previous: u64) -> Result<Option<RawFrame>> {
    Reader::default().read_latest(file, previous)
}

/// The headset can only project views it can place in its own LOCAL space.
/// Owned Monado frames already are in it; an external compositor frame must be
/// carried across by a real registration first, never encoded as if it were.
pub(crate) fn ensure_aligned(
    mut raw: RawFrame,
    align: Option<&super::align::Align>,
) -> Result<RawFrame> {
    if raw.origin == 0 {
        return Ok(raw);
    }
    let align = align.context("external compositor frame has no coordinate alignment")?;
    align.apply(&mut raw.views);
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};
    #[test]
    fn frame_clock_rejects_cached_frames_and_unreasonable_future_times() {
        let now = 1_000_000_000;
        assert!(fresh_at(now, now));
        assert!(fresh_at(now + 20_000_000, now));
        assert!(!fresh_at(now - 250_000_001, now));
        assert!(!fresh_at(now + 100_000_001, now));
        assert!(!fresh_at(0, now));
        assert!(!fresh_at(i64::MAX, now));
        // 90 Hz (~11.1 ms) gets clamped to the 40 ms minimum budget.
        let period_90 = 11_111_111;
        assert!(fresh_at_budget(now - 40_000_000, now, period_90));
        assert!(!fresh_at_budget(now - 40_000_001, now, period_90));
        // 30 Hz (~33.3 ms) gets a 1.5x (~50 ms) age budget.
        assert!(fresh_at_budget(now - 50_000_000, now, 33_333_334));
        assert!(!fresh_at_budget(now - 50_000_002, now, 33_333_334));
    }
    #[test]
    fn reader_reuses_recycled_sbs_buffer() {
        let file = fixture();
        let mut reader = Reader::default();
        let first = reader.read_latest(&file, 0).unwrap().unwrap();
        let ptr = first.bgra.as_ptr();
        reader.recycle(first.bgra);
        file.write_all_at(&4u64.to_le_bytes(), 0).unwrap();
        let second = reader.read_latest(&file, 1).unwrap().unwrap();
        assert_eq!(second.bgra.as_ptr(), ptr);
    }
    #[test]
    fn accepts_native_eye_sizes_up_to_the_sbs_decoder_limit() {
        assert!(valid_eye_geometry(4096, 4096));
        assert!(!valid_eye_geometry(4097, 4096));
        assert!(!valid_eye_geometry(4096, 4097));
        assert!(!valid_eye_geometry(4095, 4096));
        assert!(!valid_eye_geometry(4096, 4095));
    }
    fn fixture() -> File {
        use std::os::unix::fs::OpenOptionsExt;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "oust-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(MAP_BYTES as u64).unwrap();
        let mut header = [0u8; HEADER];
        header[0..8].copy_from_slice(&2u64.to_le_bytes());
        header[8..12].copy_from_slice(b"OUST");
        header[12..16].copy_from_slice(&2u32.to_le_bytes());
        header[16..24].copy_from_slice(&1u64.to_le_bytes());
        header[24..32].copy_from_slice(&99u64.to_le_bytes());
        header[32..36].copy_from_slice(&64u32.to_le_bytes());
        header[36..40].copy_from_slice(&64u32.to_le_bytes());
        header[40..44].copy_from_slice(&1u32.to_le_bytes());
        for eye in 0..2 {
            for (i, v) in [0f32, 0., 0., 0., 0., 0., 1., -0.8, 0.8, 0.8, -0.8]
                .iter()
                .enumerate()
            {
                let p = 48 + (eye * 11 + i) * 4;
                header[p..p + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        file.write_all(&header).unwrap();
        file.seek(SeekFrom::Start(HEADER as u64)).unwrap();
        file.write_all(&[1, 2, 3, 4]).unwrap();
        file.seek(SeekFrom::Start((HEADER + EYE_BYTES) as u64))
            .unwrap();
        file.write_all(&[5, 6, 7, 8]).unwrap();
        file
    }
    #[test]
    fn an_export_no_producer_ever_wrote_is_distinguishable() {
        // A published fixture (guard = 2) is not "never written".
        assert!(!never_published(&fixture()));
        // A fresh, all-zero export has published nothing yet.
        let mut blank = fixture();
        blank.seek(SeekFrom::Start(0)).unwrap();
        blank.write_all(&[0u8; 8]).unwrap();
        assert!(never_published(&blank));
        // A publication in progress (odd guard) must not read as "never".
        blank.seek(SeekFrom::Start(0)).unwrap();
        blank.write_all(&3u64.to_le_bytes()).unwrap();
        assert!(!never_published(&blank));
    }
    #[test]
    fn reads_both_eyes_and_reorders_pixels() {
        let file = fixture();
        let frame = read_latest(&file, 0).unwrap().unwrap();
        assert_eq!(
            (
                frame.width,
                frame.height,
                frame.sequence,
                frame.predicted_time
            ),
            (128, 64, 1, 99)
        );
        assert_eq!(&frame.bgra[..4], &[3, 2, 1, 255]);
        assert_eq!(&frame.bgra[256..260], &[7, 6, 5, 255]);
        assert_eq!(frame.views[6], 1.);
        assert_eq!((frame.origin, frame.head), (0, None));
        assert!(read_latest(&file, 1).unwrap().is_none());
    }
    #[test]
    fn new_application_source_ids_do_not_stall_an_existing_export() {
        let file = fixture();
        file.write_all_at(&200u64.to_le_bytes(), 0).unwrap();
        file.write_all_at(&50_000u64.to_le_bytes(), 16).unwrap();
        let old = read_latest(&file, 0).unwrap().unwrap();
        assert_eq!(old.sequence, 100);
        // A replacement compositor starts at source frame one, in the same map.
        file.write_all_at(&202u64.to_le_bytes(), 0).unwrap();
        file.write_all_at(&1u64.to_le_bytes(), 16).unwrap();
        let replacement = read_latest(&file, old.sequence).unwrap().unwrap();
        assert_eq!(replacement.sequence, 101);
        assert_eq!(replacement.views, old.views);
        assert!(read_latest(&file, replacement.sequence).unwrap().is_none());
    }
    fn head(file: &File, pose: &[f32; 7]) {
        file.write_all_at(&3u32.to_le_bytes(), 12).unwrap();
        for (i, v) in pose.iter().enumerate() {
            file.write_all_at(&v.to_le_bytes(), (136 + i * 4) as u64)
                .unwrap();
        }
    }
    #[test]
    fn external_frames_carry_their_rendering_head_pose_or_are_rejected() {
        let file = fixture();
        file.write_all_at(&1u32.to_le_bytes(), 44).unwrap();
        assert!(
            read_latest(&file, 0).is_err(),
            "a v2 external frame has no pose to register"
        );
        head(&file, &[1., 2., 3., 0., 0., 0., 1.]);
        let frame = read_latest(&file, 0).unwrap().unwrap();
        assert_eq!(frame.origin, 1);
        assert_eq!(frame.head, Some([1., 2., 3., 0., 0., 0., 1.]));
        file.write_all_at(&2u32.to_le_bytes(), 44).unwrap();
        assert!(read_latest(&file, 0).is_err(), "unknown coordinate space");
        file.write_all_at(&0u32.to_le_bytes(), 44).unwrap();
        file.write_all_at(&0f32.to_le_bytes(), 160).unwrap();
        assert!(read_latest(&file, 0).is_err(), "zero quaternion pose");
    }
    #[test]
    fn external_frames_are_never_encoded_before_alignment() {
        let file = fixture();
        head(&file, &[1., 0., 0., 0., 0., 0., 1.]);
        file.write_all_at(&1u32.to_le_bytes(), 44).unwrap();
        let frame = read_latest(&file, 0).unwrap().unwrap();
        assert!(ensure_aligned(frame, None).is_err());
        let frame = read_latest(&file, 0).unwrap().unwrap();
        let align = super::super::align::Align::register(
            &[5., 0., 0., 0., 0., 0., 1.],
            &[1., 0., 0., 0., 0., 0., 1.],
        )
        .unwrap();
        let aligned = ensure_aligned(frame, Some(&align)).unwrap();
        assert_eq!(&aligned.views[..3], &[4., 0., 0.]);
        // Owned Monado frames are already headset-relative and stay untouched.
        file.write_all_at(&0u32.to_le_bytes(), 44).unwrap();
        let frame = read_latest(&file, 0).unwrap().unwrap();
        assert!(ensure_aligned(frame, None).is_ok());
    }
    #[test]
    fn skips_in_progress_and_rejects_invalid_headers() {
        let file = fixture();
        file.write_all_at(&3u64.to_le_bytes(), 0).unwrap();
        assert!(read_latest(&file, 0).unwrap().is_none());
        file.write_all_at(&4u64.to_le_bytes(), 0).unwrap();
        file.write_all_at(&4098u32.to_le_bytes(), 32).unwrap();
        assert!(read_latest(&file, 0).is_err());
    }
}

/// Owned by an authorized device session. The parent is the broker's private
/// directory; inode checking prevents cleanup from deleting a replacement.
pub(crate) struct Export {
    pub file: File,
    path: std::path::PathBuf,
}
impl Export {
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
    pub(crate) fn create(directory: &std::path::Path) -> Result<Self> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let meta = std::fs::symlink_metadata(directory)?;
        ensure!(
            meta.is_dir() && meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0,
            "unsafe stereo export directory"
        );
        let path = directory.join("stereo.shm");
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            ensure!(
                meta.is_file()
                    && meta.uid() == unsafe { libc::getuid() }
                    && meta.mode() & 0o077 == 0,
                "unsafe stale stereo export"
            );
            std::fs::remove_file(&path)?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)?;
        file.set_len(MAP_BYTES as u64)?;
        Ok(Self { file, path })
    }
}
impl Drop for Export {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;
        if std::fs::symlink_metadata(&self.path)
            .ok()
            .zip(self.file.metadata().ok())
            .is_some_and(|(a, b)| a.ino() == b.ino() && a.dev() == b.dev())
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    #[test]
    fn authorized_export_is_private_and_removed_on_drop() {
        let path = std::env::temp_dir().join(format!("oust-lifecycle-{}", std::process::id()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        {
            let export = Export::create(&path).unwrap();
            assert_eq!(export.file.metadata().unwrap().len(), MAP_BYTES as u64);
            assert_eq!(export.file.metadata().unwrap().mode() & 0o077, 0);
            assert!(read_latest(&export.file, 0).unwrap().is_none());
        }
        assert!(!path.join("stereo.shm").exists());
        std::fs::remove_dir(path).unwrap();
    }
}

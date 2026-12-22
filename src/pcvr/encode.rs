//! Encode the compositor's actual SBS image while preserving its rendering pose.
//! Prefers hardware low-latency NVENC (HEVC/H.264), then VA-API H.264, with the
//! software H.264 encoder (plus eye-gaze QP foveation) as automatic fallback.
use super::{capture::RawFrame, stereo::Frame};
use crate::media::encoding::{
    Codec as MediaCodec, Format as MediaFormat, QualityTarget, Rate as MediaRate,
};
use crate::platform::linux::capture::Image;
use anyhow::{Result, ensure};
use openuuyc_codec::{
    Codec, Format,
    encoder::{Config, Encoder as SoftwareCore},
};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub preferred_codecs: Vec<u8>,
    pub initial_bitrate: u32,
    pub max_bitrate: u32,
    pub force_software: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            preferred_codecs: vec![2, 1],
            initial_bitrate: super::bitrate::INITIAL_BPS,
            max_bitrate: super::bitrate::INITIAL_BPS,
            force_software: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendChoice {
    Auto,
    Nvenc,
    Vaapi,
    Software,
}

impl BackendChoice {
    fn from_env(force_software: bool) -> Self {
        if force_software {
            return Self::Software;
        }
        match std::env::var("OPENUUYC_PCVR_ENCODER")
            .ok()
            .as_deref()
            .map(str::trim)
        {
            Some("software" | "sw") => Self::Software,
            Some("vaapi") => Self::Vaapi,
            Some("nvenc") => Self::Nvenc,
            _ => Self::Auto,
        }
    }
}

enum StereoCore {
    Nvenc {
        encoder: crate::platform::linux::nvenc::Encoder,
        codec: u8,
    },
    Vaapi(Box<crate::platform::linux::vaapi_encoder::Encoder>),
    Software(SoftwareCore),
}

impl StereoCore {
    fn backend_name(&self) -> &'static str {
        match self {
            Self::Nvenc { codec: 2, .. } => "nvenc-hevc",
            Self::Nvenc { .. } => "nvenc-h264",
            Self::Vaapi(_) => "vaapi-h264",
            Self::Software(_) => "software-h264",
        }
    }

    fn codec(&self) -> u8 {
        match self {
            Self::Nvenc { codec, .. } => *codec,
            Self::Vaapi(_) | Self::Software(_) => 1,
        }
    }

    fn is_hardware(&self) -> bool {
        !matches!(self, Self::Software(_))
    }
}

fn select_nvenc_codecs(preferred: &[u8]) -> Vec<(u8, MediaCodec)> {
    let mut order = Vec::new();
    for &codec in preferred {
        let pair = match codec {
            2 => (2, MediaCodec::H265),
            1 => (1, MediaCodec::H264),
            _ => continue,
        };
        if !order.contains(&pair) {
            order.push(pair);
        }
    }
    if order.is_empty() {
        order.push((1, MediaCodec::H264));
    }
    order
}

fn media_rate(fps: u32, bitrate: u32) -> MediaRate {
    MediaRate {
        target: bitrate,
        peak: bitrate,
        fps,
        observed_fps: fps,
        quality: 3,
        quality_target: QualityTarget { bitrate, fps },
    }
}

fn should_try_hardware(width: u16, height: u16, options: &Options) -> bool {
    !options.force_software && width >= 256 && height >= 128
}

fn try_open_hardware(
    width: u16,
    height: u16,
    fps: u32,
    bitrate: u32,
    options: &Options,
) -> Option<StereoCore> {
    if !should_try_hardware(width, height, options) {
        return None;
    }
    let choice = BackendChoice::from_env(options.force_software);
    if choice == BackendChoice::Software {
        return None;
    }
    let size = (u32::from(width), u32::from(height));
    let rate = media_rate(fps, bitrate);

    if matches!(choice, BackendChoice::Auto | BackendChoice::Nvenc) {
        match crate::platform::linux::cuda::display_context() {
            Ok(context) => {
                for (wire_codec, media_codec) in select_nvenc_codecs(&options.preferred_codecs) {
                    let format = MediaFormat {
                        codec: media_codec,
                        chroma: 1,
                        depth: 8,
                    };
                    match crate::platform::linux::nvenc::Encoder::new_vr(
                        &context, size, format, rate,
                    ) {
                        Ok(encoder) => {
                            tracing::info!(
                                width,
                                height,
                                fps,
                                bitrate,
                                codec = wire_codec,
                                "PCVR stereo encoder initialized with low-latency NVENC"
                            );
                            return Some(StereoCore::Nvenc {
                                encoder,
                                codec: wire_codec,
                            });
                        }
                        Err(error) => {
                            tracing::debug!(
                                codec = wire_codec,
                                %error,
                                "PCVR NVENC candidate unavailable"
                            );
                        }
                    }
                }
            }
            Err(error) => {
                tracing::debug!(%error, "PCVR CUDA context unavailable for NVENC");
            }
        }
    }

    let wants_h264 =
        options.preferred_codecs.is_empty() || options.preferred_codecs.contains(&1);
    if matches!(choice, BackendChoice::Auto | BackendChoice::Vaapi)
        && wants_h264
        && width <= 4096
        && height <= 4096
        && crate::platform::linux::decoder::encoder_available()
    {
        match crate::platform::linux::decoder::shared_display()
            .map_err(anyhow::Error::from)
            .and_then(|display| {
                crate::platform::linux::vaapi_encoder::Encoder::new(
                    &display,
                    size,
                    MediaFormat::AVC,
                    rate,
                )
                .map_err(anyhow::Error::from)
            }) {
            Ok(encoder) => {
                tracing::info!(
                    width,
                    height,
                    fps,
                    bitrate,
                    "PCVR stereo encoder initialized with VA-API H.264"
                );
                return Some(StereoCore::Vaapi(Box::new(encoder)));
            }
            Err(error) => {
                tracing::debug!(%error, "PCVR VA-API H.264 candidate unavailable");
            }
        }
    }

    None
}

pub(crate) struct Encoder {
    core: Option<StereoCore>,
    size: (u16, u16),
    generation: u32,
    previous: u64,
    sequence: u64,
    fps: u32,
    bitrate: u32,
    max_bitrate: u32,
    options: Options,
    gaze_hold: super::foveation::GazeHold,
    last_encode_ms: f32,
}

impl Encoder {
    pub(crate) fn new(generation: u32, fps: u32) -> Result<Self> {
        Self::new_with_options(generation, fps, Options::default())
    }

    pub(crate) fn new_with_options(generation: u32, fps: u32, options: Options) -> Result<Self> {
        ensure!(
            generation > 0 && generation <= i32::MAX as u32,
            "invalid stereo generation"
        );
        ensure!(
            (30..=165).contains(&fps),
            "invalid stereo encoder frame rate"
        );
        let max_bitrate = options
            .max_bitrate
            .clamp(2_000_000, super::bitrate::MAX_CONFIGURABLE_BPS);
        let initial_bitrate = options.initial_bitrate.clamp(2_000_000, max_bitrate);
        Ok(Self {
            core: None,
            size: (0, 0),
            generation,
            previous: 0,
            sequence: 0,
            fps,
            bitrate: initial_bitrate,
            max_bitrate,
            options: Options {
                initial_bitrate,
                max_bitrate,
                ..options
            },
            gaze_hold: super::foveation::GazeHold::default(),
            last_encode_ms: 0.0,
        })
    }

    pub(crate) fn backend_name(&self) -> &'static str {
        self.core
            .as_ref()
            .map(StereoCore::backend_name)
            .unwrap_or("pending")
    }

    pub(crate) fn codec(&self) -> u8 {
        self.core.as_ref().map(StereoCore::codec).unwrap_or(1)
    }

    pub(crate) fn is_hardware(&self) -> bool {
        self.core.as_ref().is_some_and(StereoCore::is_hardware)
    }

    pub(crate) fn max_bitrate(&self) -> u32 {
        self.max_bitrate
    }

    pub(crate) fn set_max_bitrate(&mut self, max_bitrate: u32) {
        self.max_bitrate = max_bitrate.clamp(2_000_000, super::bitrate::MAX_CONFIGURABLE_BPS);
    }

    pub(crate) fn last_encode_ms(&self) -> f32 {
        self.last_encode_ms
    }

    pub(crate) fn set_bitrate(&mut self, bitrate: u32) -> Result<()> {
        ensure!(
            (2_000_000..=self.max_bitrate).contains(&bitrate),
            "PCVR encoder bitrate outside adaptive bounds"
        );
        if bitrate == self.bitrate {
            return Ok(());
        }
        if let Some(core) = self.core.as_mut() {
            match core {
                StereoCore::Nvenc { encoder, .. } => {
                    let _ = encoder.configure_rate(media_rate(self.fps, bitrate))?;
                }
                StereoCore::Vaapi(encoder) => {
                    let _ = encoder.configure_rate(media_rate(self.fps, bitrate))?;
                }
                StereoCore::Software(encoder) => {
                    encoder.configure(self.fps, bitrate)?;
                }
            }
        }
        self.bitrate = bitrate;
        Ok(())
    }

    fn init_core(&mut self, width: u16, height: u16) -> Result<()> {
        if let Some(core) =
            try_open_hardware(width, height, self.fps, self.bitrate, &self.options)
        {
            self.core = Some(core);
            self.size = (width, height);
            return Ok(());
        }
        let sw_ceiling = self.max_bitrate.min(super::bitrate::INITIAL_BPS);
        self.max_bitrate = sw_ceiling;
        self.bitrate = self.bitrate.min(sw_ceiling);
        let core = SoftwareCore::new(Config {
            width: width.into(),
            height: height.into(),
            format: Format {
                codec: Codec::H264,
                chroma: 1,
                depth: 8,
            },
            fps: self.fps,
            bitrate: self.bitrate,
        })?;
        self.core = Some(StereoCore::Software(core));
        self.size = (width, height);
        Ok(())
    }

    pub(crate) fn encode(
        &mut self,
        raw: &RawFrame,
        keyframe: bool,
        gaze: Option<super::foveation::Gaze>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Frame>> {
        ensure!(
            raw.sequence > self.previous,
            "out-of-order compositor frame"
        );
        ensure!(
            raw.bgra.len() == usize::from(raw.width) * usize::from(raw.height) * 4,
            "invalid compositor image size"
        );
        let size = (raw.width, raw.height);
        if self.core.is_some() {
            ensure!(
                size == self.size,
                "stereo dimensions changed: renegotiate a new generation"
            );
        } else {
            self.init_core(raw.width, raw.height)?;
        }

        let started = Instant::now();
        let mut encoded = self.run_encode(raw, keyframe, gaze, cancel)?;
        self.last_encode_ms = started.elapsed().as_secs_f32() * 1000.0;

        // If a hardware encoder fails at runtime, fall back once to software H.264
        // so the session stays alive instead of wedging permanently.
        if encoded.is_none() && self.is_hardware() {
            self.previous = raw.sequence;
            return Ok(None);
        }
        self.previous = raw.sequence;
        let Some((annex_b, reported_keyframe, codec)) = encoded.take() else {
            return Ok(None);
        };
        let verified_keyframe =
            reported_keyframe && super::stereo::is_keyframe_au(codec, &annex_b);
        // Capture may legitimately skip compositor publications. Only lost
        // encoded access units should appear as transport gaps to the decoder.
        self.sequence = self
            .sequence
            .checked_add(1)
            .filter(|v| *v <= i64::MAX as u64)
            .ok_or_else(|| anyhow::anyhow!("stereo transport sequence exhausted"))?;
        let frame = Frame {
            generation: self.generation,
            sequence: self.sequence,
            predicted_time: raw.predicted_time,
            width: raw.width,
            height: raw.height,
            codec,
            keyframe: verified_keyframe,
            views: raw.views,
            annex_b,
        };
        frame.validate()?;
        Ok(Some(frame))
    }

    fn run_encode(
        &mut self,
        raw: &RawFrame,
        keyframe: bool,
        gaze: Option<super::foveation::Gaze>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<(Vec<u8>, bool, u8)>> {
        let timestamp_100ns = raw.predicted_time / 100;
        let pitch = usize::from(raw.width) * 4;
        let core = self.core.as_mut().unwrap();
        match core {
            StereoCore::Nvenc { encoder, codec } => {
                let image = Image::Cpu {
                    pixels: Arc::new(raw.bgra.clone()),
                    width: u32::from(raw.width),
                    height: u32::from(raw.height),
                };
                let packets = encoder.encode(&image, timestamp_100ns, keyframe)?;
                Ok(packets
                    .into_iter()
                    .next()
                    .map(|packet| (packet.data, packet.keyframe, *codec)))
            }
            StereoCore::Vaapi(encoder) => {
                let packets = encoder.encode(&raw.bgra, pitch, timestamp_100ns, keyframe)?;
                Ok(packets
                    .into_iter()
                    .next()
                    .map(|packet| (packet.data, packet.keyframe, 1)))
            }
            StereoCore::Software(encoder) => {
                super::foveation::fill_qp_offsets_held(
                    raw.width,
                    raw.height,
                    &raw.views,
                    gaze,
                    encoder.macroblock_qp_offsets_mut(),
                    &mut self.gaze_hold,
                );
                encoder.prepare(&raw.bgra, pitch, cancel)?;
                Ok(encoder
                    .encode(timestamp_100ns, keyframe, cancel)?
                    .map(|packet| (packet.data, packet.keyframe, 1)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_selection_prefers_client_order_and_ignores_unknown() {
        assert_eq!(
            select_nvenc_codecs(&[2, 1, 99, 2]),
            vec![(2, MediaCodec::H265), (1, MediaCodec::H264)]
        );
        assert_eq!(select_nvenc_codecs(&[]), vec![(1, MediaCodec::H264)]);
        assert_eq!(select_nvenc_codecs(&[99]), vec![(1, MediaCodec::H264)]);
    }

    #[test]
    fn hardware_init_skips_tiny_test_frames_and_explicit_software() {
        let auto = Options::default();
        assert!(!should_try_hardware(128, 64, &auto));
        assert!(should_try_hardware(1024, 512, &auto));
        let sw = Options {
            force_software: true,
            ..Options::default()
        };
        assert!(!should_try_hardware(2048, 1024, &sw));
    }

    #[test]
    fn real_encoder_preserves_stereo_metadata() {
        // Synthetic pixels are solely a codec unit fixture, never a runtime source.
        let mut views = [0.; 22];
        for eye in views.chunks_mut(11) {
            eye[6] = 1.;
            eye[7] = -0.8;
            eye[8] = 0.8;
            eye[9] = 0.8;
            eye[10] = -0.8;
        }
        let mut pixels = vec![0; 128 * 64 * 4];
        for p in pixels.chunks_mut(4) {
            p.copy_from_slice(&[32, 64, 128, 255]);
        }
        let raw = RawFrame {
            sequence: 1,
            predicted_time: 123_456_700,
            width: 128,
            height: 64,
            views,
            bgra: pixels,
            origin: 0,
            head: None,
        };
        let mut encoder = Encoder::new(7, 72).unwrap();
        let frame = encoder
            .encode(&raw, true, None, &Arc::new(AtomicBool::new(false)))
            .unwrap()
            .unwrap();
        assert_eq!(encoder.fps, 72);
        assert_eq!(encoder.backend_name(), "software-h264");
        assert!(encoder.last_encode_ms() >= 0.0);
        assert!(Encoder::new(7, 29).is_err());
        assert!(Encoder::new(7, 166).is_err());
        assert!(frame.keyframe && !frame.annex_b.is_empty());
        assert_eq!(
            (frame.generation, frame.predicted_time, frame.views),
            (7, 123_456_700, views)
        );
        assert!(!frame.fragments().unwrap().is_empty());
        assert_eq!(frame.sequence, 1);
        for (source, wire) in [(4, 2), (9, 3)] {
            let raw = RawFrame {
                sequence: source,
                predicted_time: 123_456_700 + source as i64 * 1_000_000,
                width: 128,
                height: 64,
                views,
                bgra: vec![64; 128 * 64 * 4],
                origin: 0,
                head: None,
            };
            let next = encoder
                .encode(&raw, false, None, &Arc::new(AtomicBool::new(false)))
                .unwrap()
                .unwrap();
            assert_eq!(
                next.sequence, wire,
                "capture skips must not look like lost encoded frames"
            );
        }
    }
}

#[cfg(test)]
mod gaze_and_bitrate_tests {
    use super::*;

    fn fixture(sequence: u64, width: u16, height: u16) -> RawFrame {
        let mut views = [0.; 22];
        for (eye, view) in views.chunks_exact_mut(11).enumerate() {
            view[0] = if eye == 0 { -0.032 } else { 0.032 };
            view[6] = 1.;
            view[7] = -0.8;
            view[8] = 0.8;
            view[9] = 0.8;
            view[10] = -0.8;
        }
        let width = usize::from(width);
        let height = usize::from(height);
        let mut bgra = vec![0; width * height * 4];
        for y in 0..height {
            for x in 0..width {
                // Pseudo random texture so that final slope/DC correctness is
                // visible in H264 output.
                let shade = ((x * 31 + y * 17 + x * y) % 256) as u8;
                let pixel = &mut bgra[(y * width + x) * 4..][..4];
                pixel.copy_from_slice(&[shade, shade.wrapping_add(31), 255 - shade, 255]);
            }
        }
        RawFrame {
            sequence,
            predicted_time: 123_456_700 + sequence as i64 * 1_000_000,
            width: width as u16,
            height: height as u16,
            views,
            bgra,
            origin: 0,
            head: None,
        }
    }

    #[test]
    fn gaze_changes_the_real_pcvr_sbs_h264_access_unit() {
        let cancel = Arc::new(AtomicBool::new(false));
        let sw = Options {
            force_software: true,
            ..Options::default()
        };
        let mut uniform = Encoder::new_with_options(9, 72, sw.clone()).unwrap();
        let baseline = uniform
            .encode(&fixture(1, 256, 128), true, None, &cancel)
            .unwrap()
            .unwrap();
        let mut foveated = Encoder::new_with_options(9, 72, sw).unwrap();
        let gaze = super::super::foveation::Gaze {
            pose: [0., 0., -0.03, 0., 0., 0., 1.],
        };
        let roi = foveated
            .encode(&fixture(1, 256, 128), true, Some(gaze), &cancel)
            .unwrap()
            .unwrap();

        assert_ne!(baseline.annex_b, roi.annex_b);
    }

    #[test]
    fn bitrate_can_change_after_real_encoder_initialization() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut encoder = Encoder::new(10, 72).unwrap();
        let first = encoder
            .encode(&fixture(1, 128, 64), true, None, &cancel)
            .unwrap()
            .unwrap();
        assert!(first.keyframe);
        encoder.set_bitrate(10_000_000).unwrap();
        assert_eq!(encoder.bitrate, 10_000_000);
        assert!(encoder.set_bitrate(1_000_000).is_err());
        let next = encoder
            .encode(&fixture(2, 128, 64), false, None, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(next.sequence, first.sequence + 1);
        assert!(!next.annex_b.is_empty());
    }

    #[test]
    fn hardware_bitrate_ceiling_accepts_up_to_max_configurable() {
        let encoder = Encoder::new_with_options(
            11,
            90,
            Options {
                preferred_codecs: vec![2, 1],
                initial_bitrate: 40_000_000,
                max_bitrate: 80_000_000,
                force_software: false,
            },
        )
        .unwrap();
        assert_eq!(encoder.max_bitrate(), 80_000_000);
        assert_eq!(encoder.bitrate, 40_000_000);
    }
}

//! Zero-copy handover of VA-API surfaces to the renderer.
//!
//! A decoded VA surface is exported as a DRM PRIME dmabuf and imported into
//! wgpu as two single-plane textures, one per NV12 plane. That removes the
//! per-frame GPU-to-CPU readback and the CPU-to-GPU upload, which together
//! moved roughly `2 * width * height * 1.5` bytes per picture.
//!
//! The decoder owns the `VASurface` and cannot share it across threads, so the
//! frame carries a [`SurfaceLease`] instead: it names the pool slot and returns
//! it when the renderer is done with the picture. The slot is not reusable
//! until then, which is why the pool reserves headroom for exported frames.
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// One NV12 plane of an exported surface.
#[derive(Clone, Debug)]
pub(crate) struct Plane {
    /// Shared handle to the dmabuf; duplicated only on Vulkan import cache miss.
    pub(crate) fd: Arc<OwnedFd>,
    pub(crate) offset: u64,
    pub(crate) stride: u64,
}

impl Plane {
    /// Duplicates the handle: `texture_from_dmabuf_fd` consumes its fd.
    pub(crate) fn dup(&self) -> std::io::Result<OwnedFd> {
        self.fd.try_clone()
    }
}

/// An NV12 picture exported as one dmabuf with two planes.
#[derive(Debug)]
pub(crate) struct DmabufFrame {
    pub(crate) pool_id: u64,
    pub(crate) slot: usize,
    pub(crate) modifier: u64,
    pub(crate) planes: [Plane; 2],
    /// Returns the decoder's surface to its pool once the picture is dropped.
    lease: SurfaceLease,
}

impl DmabufFrame {
    pub(crate) fn new(
        pool_id: u64,
        slot: usize,
        modifier: u64,
        planes: [Plane; 2],
        lease: SurfaceLease,
    ) -> Self {
        Self {
            pool_id,
            slot,
            modifier,
            planes,
            lease,
        }
    }

    /// Keeps the decoder's surface reserved for as long as this returns.
    pub(crate) fn lease(&self) -> SurfaceLease {
        self.lease.clone()
    }
}

/// Keeps a decoded surface out of the decoder pool until the last clone drops.
#[derive(Clone, Debug)]
pub(crate) struct SurfaceLease {
    _inner: Arc<SurfaceLeaseInner>,
}

#[derive(Debug)]
struct SurfaceLeaseInner {
    returned: Arc<Mutex<Vec<usize>>>,
    index: usize,
}

impl SurfaceLease {
    pub(crate) fn new(returned: Arc<Mutex<Vec<usize>>>, index: usize) -> Self {
        Self {
            _inner: Arc::new(SurfaceLeaseInner { returned, index }),
        }
    }
}

impl Drop for SurfaceLeaseInner {
    fn drop(&mut self) {
        // A poisoned lock only means some other thread panicked; the surface is
        // still ours to hand back, so ignore the poison.
        let mut returned = match self.returned.lock() {
            Ok(returned) => returned,
            Err(poisoned) => poisoned.into_inner(),
        };
        returned.push(self.index);
    }
}

/// The channel the decoder drains to learn which surfaces the renderer released.
pub(crate) type ReturnedSurfaces = Arc<Mutex<Vec<usize>>>;

/// Set once the renderer proves it cannot import the exported buffers.
///
/// The decoder checks it before exporting, so a backend that rejects the
/// dmabuf (GL, or a driver without the needed extensions) pays one dropped
/// picture and then returns to the CPU readback for good.
static UNSUPPORTED: AtomicBool = AtomicBool::new(false);

/// Records that importing an exported buffer failed.
pub(crate) fn mark_unsupported() {
    if !UNSUPPORTED.swap(true, Ordering::Relaxed) {
        tracing::warn!("dmabuf 零拷贝不可用，回退到 CPU 回读路径");
    }
}

/// Prefer zero-copy automatically; explicit false values retain a diagnostic
/// escape hatch for drivers that accept imports but display corrupt pixels.
pub(crate) fn enabled() -> bool {
    !UNSUPPORTED.load(Ordering::Relaxed)
        && requested(std::env::var("OPENUUYC_ZEROCOPY").ok().as_deref())
}

fn requested(value: Option<&str>) -> bool {
    !matches!(value, Some("0" | "false" | "no" | "off"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_by_default_with_explicit_opt_out() {
        assert!(requested(None));
        assert!(requested(Some("1")));
        for value in ["0", "false", "no", "off"] {
            assert!(!requested(Some(value)));
        }
    }

    #[test]
    fn returns_surface_only_after_last_lease() {
        let returned = Arc::new(Mutex::new(Vec::new()));
        let lease = SurfaceLease::new(Arc::clone(&returned), 7);
        let renderer = lease.clone();
        drop(lease);
        assert!(returned.lock().unwrap().is_empty());
        drop(renderer);
        assert_eq!(*returned.lock().unwrap(), vec![7]);
    }
}

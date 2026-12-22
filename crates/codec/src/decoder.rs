//! One software decoder session for the supported low-delay video formats.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod av1;
use crate::{Codec, PixelFormat};
use bytes::Bytes;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const MAX_POOLED_FRAMES: usize = 4;

pub(crate) struct FramePool {
    buffers: Mutex<Vec<Vec<u8>>>,
}

impl FramePool {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            buffers: Mutex::new(Vec::with_capacity(MAX_POOLED_FRAMES)),
        })
    }

    pub(crate) fn take(&self) -> Vec<u8> {
        self.buffers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
            .unwrap_or_default()
    }

    pub(crate) fn recycle(&self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        let mut buffers = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        if buffers.len() < MAX_POOLED_FRAMES {
            buffers.push(buf);
        }
    }

    pub(crate) fn wrap(self: &Arc<Self>, buf: Vec<u8>) -> Bytes {
        Bytes::from_owner(PooledBytes {
            buf,
            pool: Arc::clone(self),
        })
    }
}

struct PooledBytes {
    buf: Vec<u8>,
    pool: Arc<FramePool>,
}

impl AsRef<[u8]> for PooledBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        &self.buf
    }
}

impl Drop for PooledBytes {
    fn drop(&mut self) {
        let buf = std::mem::take(&mut self.buf);
        self.pool.recycle(buf);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    Unsupported,
    Allocation,
    NeedKeyframe,
    Closed,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "software decoder: {self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub struct Frame {
    pub pts: i64,
    pub width: u32,
    pub height: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub format: PixelFormat,
    pub data: Bytes,
}
enum Kernel {
    H264(Box<openuuyc_h264::stream::Decoder>),
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    Av1(Box<av1::Session>),
}
pub struct Decoder {
    kernel: Kernel,
    cancel: Arc<AtomicBool>,
    pool: Arc<FramePool>,
}
impl Decoder {
    pub fn new(codec: Codec, extra: &[u8]) -> Result<Self> {
        let pool = FramePool::new();
        let kernel = match codec {
            Codec::H264 => {
                let mut core = openuuyc_h264::stream::Decoder::new();
                core.seed(extra).map_err(h264_error)?;
                Kernel::H264(Box::new(core))
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            Codec::Av1 => Kernel::Av1(Box::new(av1::Session::new(extra, Arc::clone(&pool))?)),
            #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
            Codec::Av1 => return Err(Error::Unsupported),
            Codec::H265 => return Err(Error::Unsupported),
        };
        let mut session = Self {
            kernel,
            cancel: Arc::new(AtomicBool::new(false)),
            pool,
        };
        session.set_cancellation(session.cancel.clone());
        Ok(session)
    }
    pub fn set_cancellation(&mut self, cancel: Arc<AtomicBool>) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if let Kernel::Av1(core) = &mut self.kernel {
            core.set_cancellation(cancel.clone());
        }
        self.cancel = cancel;
    }
    pub fn reset(&mut self) -> Result<()> {
        match &mut self.kernel {
            Kernel::H264(core) => core.reset().map_err(h264_error),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            Kernel::Av1(core) => core.reset(),
        }
    }
    pub fn push(&mut self, data: &[u8], token: i64) -> Result<Vec<Frame>> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        if data.len() > i32::MAX as usize {
            return Err(Error::InvalidInput);
        }
        match &mut self.kernel {
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            Kernel::Av1(core) => Ok(core.push(data, token, &self.cancel)?.into_iter().collect()),
            Kernel::H264(core) => {
                let pictures = core
                    .submit_with_cancel(data, token as u64, &self.cancel)
                    .map_err(h264_error)?;
                let mut frames = Vec::with_capacity(pictures.len());
                for output in pictures {
                    let picture = output.picture;
                    let mut packed = self.pool.take();
                    packed.clear();
                    if let Err(err) = picture.pack_into(&mut packed) {
                        self.pool.recycle(packed);
                        return Err(h264_error(err));
                    }
                    if self.cancel.load(Ordering::Acquire) {
                        self.pool.recycle(packed);
                        core.reset().map_err(h264_error)?;
                        return Err(Error::Closed);
                    }
                    frames.push(Frame {
                        pts: output.token as i64,
                        width: picture.crop.width as u32,
                        height: picture.crop.height as u32,
                        coded_width: picture.crop.width as u32,
                        coded_height: picture.crop.height as u32,
                        format: if picture.chroma == openuuyc_h264::picture::Chroma::Yuv444 {
                            PixelFormat::I444
                        } else {
                            PixelFormat::Nv12
                        },
                        data: self.pool.wrap(packed),
                    });
                }
                Ok(frames)
            }
        }
    }
}
fn h264_error(error: openuuyc_h264::Error) -> Error {
    use openuuyc_h264::Error as E;
    match error {
        E::Cancelled | E::Closed => Error::Closed,
        E::Unsupported(_) => Error::Unsupported,
        E::Allocation => Error::Allocation,
        E::NeedKeyframe | E::Truncated | E::Invalid(_) => Error::NeedKeyframe,
    }
}

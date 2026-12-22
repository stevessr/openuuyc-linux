//! The CUDA driver API, as far as capture and NVENC need it: one context on
//! the GPU driving the desktop, pitched device buffers, and 2D copies between
//! host and device memory. `libcuda.so.1` comes with the NVIDIA driver and is
//! loaded at run time, so machines without it simply have no CUDA path.

// External-memory import is declared for a zero-copy renderer path not yet wired.
#![allow(dead_code)]
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::{Arc, OnceLock};

pub(crate) mod vmm;

type CuResult = c_int;
pub(crate) type DevicePtr = u64;

const MEMORY_HOST: c_uint = 1;
const MEMORY_DEVICE: c_uint = 2;

#[repr(C)]
struct Memcpy2d {
    src_x_in_bytes: usize,
    src_y: usize,
    src_memory_type: c_uint,
    src_host: *const c_void,
    src_device: DevicePtr,
    src_array: *mut c_void,
    src_pitch: usize,
    dst_x_in_bytes: usize,
    dst_y: usize,
    dst_memory_type: c_uint,
    dst_host: *mut c_void,
    dst_device: DevicePtr,
    dst_array: *mut c_void,
    dst_pitch: usize,
    width_in_bytes: usize,
    height: usize,
}
impl Default for Memcpy2d {
    fn default() -> Self {
        // SAFETY: all-zero is the documented "unused" value of every field.
        unsafe { std::mem::zeroed() }
    }
}

/// `CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD`: a Linux dma-buf descriptor.
const EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD: i32 = 1;

/// The handle union of `CUDA_EXTERNAL_MEMORY_HANDLE_DESC`, as wide as the
/// largest member the driver defines on any platform (two pointers).
#[repr(C)]
union ExternalHandle {
    fd: c_int,
    _pad: [u8; 16],
}

#[repr(C)]
struct ExternalHandleDesc {
    kind: i32,
    handle: ExternalHandle,
    size: u64,
    flags: u32,
    reserved: [u32; 16],
}

#[repr(C)]
struct ExternalBufferDesc {
    offset: u64,
    size: u64,
    flags: u32,
    reserved: [u32; 16],
}

struct Api {
    _library: libloading::Library,
    device_get_count: unsafe extern "C" fn(*mut c_int) -> CuResult,
    device_get: unsafe extern "C" fn(*mut c_int, c_int) -> CuResult,
    device_get_pci_bus_id: unsafe extern "C" fn(*mut c_char, c_int, c_int) -> CuResult,
    primary_ctx_retain: unsafe extern "C" fn(*mut *mut c_void, c_int) -> CuResult,
    primary_ctx_release: unsafe extern "C" fn(c_int) -> CuResult,
    ctx_push: unsafe extern "C" fn(*mut c_void) -> CuResult,
    ctx_pop: unsafe extern "C" fn(*mut *mut c_void) -> CuResult,
    ctx_synchronize: unsafe extern "C" fn() -> CuResult,
    ctx_set_limit: unsafe extern "C" fn(c_uint, usize) -> CuResult,
    mem_alloc_pitch:
        unsafe extern "C" fn(*mut DevicePtr, *mut usize, usize, usize, c_uint) -> CuResult,
    mem_free: unsafe extern "C" fn(DevicePtr) -> CuResult,
    memcpy_2d: unsafe extern "C" fn(*const Memcpy2d) -> CuResult,
    memcpy_2d_async: unsafe extern "C" fn(*const Memcpy2d, *mut c_void) -> CuResult,
    stream_create: unsafe extern "C" fn(*mut *mut c_void, c_uint) -> CuResult,
    stream_destroy: unsafe extern "C" fn(*mut c_void) -> CuResult,
    stream_synchronize: unsafe extern "C" fn(*mut c_void) -> CuResult,
    stream_wait_event: unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint) -> CuResult,
    event_create: unsafe extern "C" fn(*mut *mut c_void, c_uint) -> CuResult,
    event_destroy: unsafe extern "C" fn(*mut c_void) -> CuResult,
    event_record: unsafe extern "C" fn(*mut c_void, *mut c_void) -> CuResult,
    event_synchronize: unsafe extern "C" fn(*mut c_void) -> CuResult,
    mem_host_alloc: unsafe extern "C" fn(*mut *mut c_void, usize, c_uint) -> CuResult,
    mem_free_host: unsafe extern "C" fn(*mut c_void) -> CuResult,
    import_external_memory:
        unsafe extern "C" fn(*mut *mut c_void, *const ExternalHandleDesc) -> CuResult,
    external_memory_mapped_buffer:
        unsafe extern "C" fn(*mut DevicePtr, *mut c_void, *const ExternalBufferDesc) -> CuResult,
    destroy_external_memory: unsafe extern "C" fn(*mut c_void) -> CuResult,
    get_error_string: unsafe extern "C" fn(CuResult, *mut *const c_char) -> CuResult,
}

/// Call before opening any VA-API display. nvidia-vaapi-driver calls `cuInit`
/// from its library constructor, inside `dlopen` and so under the dynamic
/// loader's lock, and a first `cuInit` dlopens libraries itself: if NvFBC or
/// NVENC runs that first `cuInit` on another thread at the same moment, the
/// two wait on each other forever. Finishing CUDA's initialization here,
/// once, before the VA driver loads leaves its constructor nothing to wait
/// for. A machine without an NVIDIA render node never loads that driver.
pub(crate) fn initialize_before_va() {
    let nvidia = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .any(|entry| {
            std::fs::read_to_string(entry.path().join("device/vendor"))
                .is_ok_and(|vendor| vendor.trim() == "0x10de")
        });
    if nvidia && let Err(error) = api() {
        tracing::debug!(%error, "CUDA unavailable before VA-API initialization");
    }
}

fn api() -> Result<&'static Api> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| load().map_err(|error| format!("{error:#}")))
        .as_ref()
        .map_err(|error| anyhow!("{error}"))
}

fn load() -> Result<Api> {
    // SAFETY: the NVIDIA driver's CUDA library, with the documented C
    // signatures of the driver API (the `_v2` entry points are the ABI the
    // unversioned names resolve to in `cuda.h`).
    unsafe {
        let library =
            libloading::Library::new("libcuda.so.1").context("未找到 NVIDIA CUDA 驱动")?;
        macro_rules! symbol {
            ($name:literal) => {
                *library
                    .get(concat!($name, "\0").as_bytes())
                    .with_context(|| format!("CUDA 驱动缺少 {}", $name))?
            };
        }
        let init: unsafe extern "C" fn(c_uint) -> CuResult = symbol!("cuInit");
        let api = Api {
            device_get_count: symbol!("cuDeviceGetCount"),
            device_get: symbol!("cuDeviceGet"),
            device_get_pci_bus_id: symbol!("cuDeviceGetPCIBusId"),
            primary_ctx_retain: symbol!("cuDevicePrimaryCtxRetain"),
            primary_ctx_release: symbol!("cuDevicePrimaryCtxRelease_v2"),
            ctx_push: symbol!("cuCtxPushCurrent_v2"),
            ctx_pop: symbol!("cuCtxPopCurrent_v2"),
            ctx_synchronize: symbol!("cuCtxSynchronize"),
            ctx_set_limit: symbol!("cuCtxSetLimit"),
            mem_alloc_pitch: symbol!("cuMemAllocPitch_v2"),
            mem_free: symbol!("cuMemFree_v2"),
            memcpy_2d: symbol!("cuMemcpy2D_v2"),
            memcpy_2d_async: symbol!("cuMemcpy2DAsync_v2"),
            stream_create: symbol!("cuStreamCreate"),
            stream_destroy: symbol!("cuStreamDestroy_v2"),
            stream_synchronize: symbol!("cuStreamSynchronize"),
            stream_wait_event: symbol!("cuStreamWaitEvent"),
            event_create: symbol!("cuEventCreate"),
            event_destroy: symbol!("cuEventDestroy_v2"),
            event_record: symbol!("cuEventRecord"),
            event_synchronize: symbol!("cuEventSynchronize"),
            mem_host_alloc: symbol!("cuMemHostAlloc"),
            mem_free_host: symbol!("cuMemFreeHost"),
            import_external_memory: symbol!("cuImportExternalMemory"),
            external_memory_mapped_buffer: symbol!("cuExternalMemoryGetMappedBuffer"),
            destroy_external_memory: symbol!("cuDestroyExternalMemory"),
            get_error_string: symbol!("cuGetErrorString"),
            _library: library,
        };
        check(&api, init(0), "cuInit")?;
        Ok(api)
    }
}

fn check(api: &Api, result: CuResult, operation: &str) -> Result<()> {
    if result == 0 {
        return Ok(());
    }
    let mut text = std::ptr::null();
    // SAFETY: cuGetErrorString only writes a static string pointer.
    let detail = unsafe {
        if (api.get_error_string)(result, &mut text) == 0 && !text.is_null() {
            CStr::from_ptr(text).to_string_lossy().into_owned()
        } else {
            String::new()
        }
    };
    bail!("CUDA {operation} 失败（{result}）：{detail}")
}

/// The primary context of one GPU, retained for as long as this is alive.
pub(crate) struct Context {
    api: &'static Api,
    device: c_int,
    raw: *mut c_void,
    pci_bus: String,
}
// A CUDA context may be made current on any thread; every use pushes it.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

impl Context {
    /// The GPUs CUDA can see, by ordinal.
    pub fn devices() -> Result<Vec<i32>> {
        let api = api()?;
        let mut count = 0;
        check(
            api,
            unsafe { (api.device_get_count)(&mut count) },
            "cuDeviceGetCount",
        )?;
        Ok((0..count).collect())
    }

    /// The (shared) primary context of CUDA device `ordinal`.
    pub fn shared(ordinal: i32) -> Result<Arc<Self>> {
        static CONTEXTS: std::sync::Mutex<Vec<std::sync::Weak<Context>>> =
            std::sync::Mutex::new(Vec::new());
        let mut contexts = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
        contexts.retain(|c| c.strong_count() > 0);
        if let Some(context) = contexts
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .find(|c| c.device == ordinal)
        {
            return Ok(context);
        }
        let context = Arc::new(Self::retain(ordinal)?);
        contexts.push(Arc::downgrade(&context));
        Ok(context)
    }

    fn retain(ordinal: i32) -> Result<Self> {
        let api = api()?;
        let mut device = 0;
        check(
            api,
            unsafe { (api.device_get)(&mut device, ordinal) },
            "cuDeviceGet",
        )?;
        let mut bus = [0 as c_char; 32];
        check(
            api,
            unsafe { (api.device_get_pci_bus_id)(bus.as_mut_ptr(), bus.len() as c_int, device) },
            "cuDeviceGetPCIBusId",
        )?;
        let pci_bus = unsafe { CStr::from_ptr(bus.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let mut raw = std::ptr::null_mut();
        check(
            api,
            unsafe { (api.primary_ctx_retain)(&mut raw, device) },
            "cuDevicePrimaryCtxRetain",
        )?;
        let context = Self {
            api,
            device,
            raw,
            pci_bus,
        };
        context.trim()?;
        match vmm::Allocation::dmabuf_supported(&context) {
            Ok(true) => tracing::debug!("CUDA device supports VMM DMA-BUF export"),
            Ok(false) => tracing::debug!(
                "CUDA DMA_BUF_SUPPORTED=0; compositor capture keeps shared-memory buffers"
            ),
            Err(error) => tracing::debug!(%error, "CUDA VMM DMA-BUF capability unavailable"),
        }
        Ok(context)
    }

    /// Give back the context's default reservations. This process launches
    /// no kernels of its own, and the ones inside NvFBC and NVENC need no
    /// device heap or printf buffer; the per-thread stack, reserved for every
    /// resident thread of the GPU, dominates a fresh context (about 90 MiB on
    /// an 84-SM GPU), and the driver grows it again for any launch that needs
    /// more. A fresh context drops from about 260 MiB to about 140 MiB.
    fn trim(&self) -> Result<()> {
        const STACK_SIZE: c_uint = 0;
        const PRINTF_FIFO_SIZE: c_uint = 1;
        const MALLOC_HEAP_SIZE: c_uint = 2;
        let _current = self.enter()?;
        for (limit, name) in [
            (STACK_SIZE, "stack"),
            (PRINTF_FIFO_SIZE, "printf"),
            (MALLOC_HEAP_SIZE, "heap"),
        ] {
            check(
                self.api,
                unsafe { (self.api.ctx_set_limit)(limit, 0) },
                &format!("cuCtxSetLimit({name})"),
            )?;
        }
        Ok(())
    }

    pub fn raw(&self) -> *mut c_void {
        self.raw
    }

    pub fn pci_bus(&self) -> &str {
        &self.pci_bus
    }

    /// Make this context current on the calling thread until the guard drops.
    pub fn enter(&self) -> Result<Current<'_>> {
        check(
            self.api,
            unsafe { (self.api.ctx_push)(self.raw) },
            "cuCtxPushCurrent",
        )?;
        Ok(Current(self))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            (self.api.primary_ctx_release)(self.device);
        }
    }
}

/// The context made current by [`Context::enter`].
pub(crate) struct Current<'a>(&'a Context);
impl Current<'_> {
    pub fn synchronize(&self) -> Result<()> {
        let api = self.0.api;
        check(api, unsafe { (api.ctx_synchronize)() }, "cuCtxSynchronize")
    }
}
impl Drop for Current<'_> {
    fn drop(&mut self) {
        let mut previous = std::ptr::null_mut();
        unsafe {
            (self.0.api.ctx_pop)(&mut previous);
        }
    }
}

/// Non-blocking CUDA stream for async host/device copies and NVENC interop.
pub(crate) struct Stream {
    context: Arc<Context>,
    raw: *mut c_void,
}
unsafe impl Send for Stream {}
impl Stream {
    const NON_BLOCKING: c_uint = 1;

    pub fn new(context: &Arc<Context>) -> Result<Self> {
        let api = context.api;
        let _current = context.enter()?;
        let mut raw = std::ptr::null_mut();
        check(
            api,
            unsafe { (api.stream_create)(&mut raw, Self::NON_BLOCKING) },
            "cuStreamCreate",
        )?;
        Ok(Self {
            context: context.clone(),
            raw,
        })
    }

    pub fn raw(&self) -> *mut c_void {
        self.raw
    }

    pub fn synchronize_in_context(&self, _current: &Current<'_>) -> Result<()> {
        let api = self.context.api;
        check(
            api,
            unsafe { (api.stream_synchronize)(self.raw) },
            "cuStreamSynchronize",
        )
    }

    pub fn wait_event_in_context(&self, _current: &Current<'_>, event: &Event) -> Result<()> {
        let api = self.context.api;
        check(
            api,
            unsafe { (api.stream_wait_event)(self.raw, event.raw, 0) },
            "cuStreamWaitEvent",
        )
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        if !self.raw.is_null()
            && let Ok(_current) = self.context.enter()
        {
            unsafe { (self.context.api.stream_destroy)(self.raw) };
        }
    }
}

/// Timing-disabled CUDA event synchronizing async producer/consumer streams.
pub(crate) struct Event {
    context: Arc<Context>,
    raw: *mut c_void,
}
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    const DISABLE_TIMING: c_uint = 2;

    pub fn new(context: &Arc<Context>) -> Result<Self> {
        let api = context.api;
        let _current = context.enter()?;
        let mut raw = std::ptr::null_mut();
        check(
            api,
            unsafe { (api.event_create)(&mut raw, Self::DISABLE_TIMING) },
            "cuEventCreate",
        )?;
        Ok(Self {
            context: context.clone(),
            raw,
        })
    }

    pub fn record_in_context(&self, _current: &Current<'_>, stream: &Stream) -> Result<()> {
        let api = self.context.api;
        check(
            api,
            unsafe { (api.event_record)(self.raw, stream.raw) },
            "cuEventRecord",
        )
    }

    pub fn synchronize_in_context(&self, _current: &Current<'_>) -> Result<()> {
        let api = self.context.api;
        check(
            api,
            unsafe { (api.event_synchronize)(self.raw) },
            "cuEventSynchronize",
        )
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        if !self.raw.is_null()
            && let Ok(_current) = self.context.enter()
        {
            unsafe { (self.context.api.event_destroy)(self.raw) };
        }
    }
}

/// Page-locked write-combined host staging buffer for fast PCIe DMA uploads.
pub(crate) struct PinnedHost {
    context: Arc<Context>,
    ptr: *mut u8,
    len: usize,
}
unsafe impl Send for PinnedHost {}
impl PinnedHost {
    const WRITECOMBINE: c_uint = 4;

    pub fn new(context: &Arc<Context>, len: usize) -> Result<Self> {
        let api = context.api;
        let _current = context.enter()?;
        let mut ptr = std::ptr::null_mut();
        check(
            api,
            unsafe { (api.mem_host_alloc)(&mut ptr, len, Self::WRITECOMBINE) },
            "cuMemHostAlloc",
        )?;
        Ok(Self {
            context: context.clone(),
            ptr: ptr.cast::<u8>(),
            len,
        })
    }

    pub fn as_ptr(&self) -> *const c_void {
        self.ptr.cast()
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}
impl Drop for PinnedHost {
    fn drop(&mut self) {
        if !self.ptr.is_null()
            && let Ok(_current) = self.context.enter()
        {
            unsafe { (self.context.api.mem_free_host)(self.ptr.cast()) };
        }
    }
}

/// A pitched 2D allocation of 32-bit pixels in device memory.
pub(crate) struct Buffer {
    context: Arc<Context>,
    pub ptr: DevicePtr,
    pub pitch: usize,
    pub width: u32,
    pub height: u32,
    /// Optional completion event recorded by async producers (NvFBC).
    ready: Option<Event>,
    /// The imported dma-buf, when the pointer belongs to one. Its mapping is
    /// released with the external memory object, not on its own.
    external: Option<usize>,
}

impl Buffer {
    pub fn new(context: &Arc<Context>, width: u32, height: u32) -> Result<Self> {
        Self::alloc(context, width, height, None)
    }

    pub fn new_with_event(context: &Arc<Context>, width: u32, height: u32) -> Result<Self> {
        let event = Event::new(context)?;
        Self::alloc(context, width, height, Some(event))
    }

    fn alloc(
        context: &Arc<Context>,
        width: u32,
        height: u32,
        ready: Option<Event>,
    ) -> Result<Self> {
        let api = context.api;
        let _current = context.enter()?;
        let (mut ptr, mut pitch) = (0, 0);
        check(
            api,
            unsafe {
                (api.mem_alloc_pitch)(
                    &mut ptr,
                    &mut pitch,
                    width as usize * 4,
                    height as usize,
                    16,
                )
            },
            "cuMemAllocPitch",
        )?;
        Ok(Self {
            context: context.clone(),
            ptr,
            pitch,
            width,
            height,
            ready,
            external: None,
        })
    }

    pub fn ready_event(&self) -> Option<&Event> {
        self.ready.as_ref()
    }

    /// Imports a Linux dma-buf as a pitched device buffer. Nothing is copied:
    /// the pointer addresses the memory the compositor draws into.
    pub fn import(
        context: &Arc<Context>,
        fd: i32,
        size: u64,
        width: u32,
        height: u32,
        pitch: usize,
    ) -> Result<Self> {
        anyhow::ensure!(fd >= 0 && size > 0, "DMA-BUF 描述无效");
        let api = context.api;
        let _current = context.enter()?;
        let handle = ExternalHandleDesc {
            kind: EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD,
            handle: ExternalHandle { fd },
            size,
            flags: 0,
            reserved: [0; 16],
        };
        let mut memory = std::ptr::null_mut();
        check(
            api,
            unsafe { (api.import_external_memory)(&mut memory, &handle) },
            "cuImportExternalMemory",
        )?;
        let buffer = ExternalBufferDesc {
            offset: 0,
            size,
            flags: 0,
            reserved: [0; 16],
        };
        let mut ptr = 0;
        let mapped = check(
            api,
            unsafe { (api.external_memory_mapped_buffer)(&mut ptr, memory, &buffer) },
            "cuExternalMemoryGetMappedBuffer",
        );
        if let Err(error) = mapped {
            // The import succeeded, so the object has to go even though the
            // mapping did not.
            unsafe { (api.destroy_external_memory)(memory) };
            return Err(error);
        }
        Ok(Self {
            context: context.clone(),
            ptr,
            pitch,
            width,
            height,
            ready: None,
            external: Some(memory as usize),
        })
    }

    fn copy(&self, copy: Memcpy2d) -> Result<()> {
        let api = self.context.api;
        let current = self.context.enter()?;
        check(api, unsafe { (api.memcpy_2d)(&copy) }, "cuMemcpy2D")?;
        current.synchronize()
    }

    /// Fill from tightly packed BGRA in host memory.
    pub fn upload(&self, pixels: &[u8]) -> Result<()> {
        let row = self.width as usize * 4;
        anyhow::ensure!(
            pixels.len() >= row * self.height as usize,
            "上传画面尺寸不符"
        );
        self.copy(Memcpy2d {
            src_memory_type: MEMORY_HOST,
            src_host: pixels.as_ptr().cast(),
            src_pitch: row,
            dst_memory_type: MEMORY_DEVICE,
            dst_device: self.ptr,
            dst_pitch: self.pitch,
            width_in_bytes: row,
            height: self.height as usize,
            ..Default::default()
        })
    }

    /// Fill from another device allocation of the same size.
    pub fn copy_from_device(&self, source: DevicePtr, pitch: usize) -> Result<()> {
        self.copy(Memcpy2d {
            src_memory_type: MEMORY_DEVICE,
            src_device: source,
            src_pitch: pitch,
            dst_memory_type: MEMORY_DEVICE,
            dst_device: self.ptr,
            dst_pitch: self.pitch,
            width_in_bytes: self.width as usize * 4,
            height: self.height as usize,
            ..Default::default()
        })
    }

    /// Async host-to-device copy on `stream` within an already-current context.
    pub fn upload_async_in_context(
        &self,
        _current: &Current<'_>,
        src: *const c_void,
        row: usize,
        stream: &Stream,
    ) -> Result<()> {
        let copy = Memcpy2d {
            src_memory_type: MEMORY_HOST,
            src_host: src,
            src_pitch: row,
            dst_memory_type: MEMORY_DEVICE,
            dst_device: self.ptr,
            dst_pitch: self.pitch,
            width_in_bytes: row,
            height: self.height as usize,
            ..Default::default()
        };
        check(
            self.context.api,
            unsafe { (self.context.api.memcpy_2d_async)(&copy, stream.raw()) },
            "cuMemcpy2DAsync",
        )
    }

    /// Async device-to-device copy on `stream` within an already-current context.
    /// Records `self.ready` when present so downstream consumers wait without a CPU stall.
    pub fn copy_from_device_async_in_context(
        &self,
        current: &Current<'_>,
        source: DevicePtr,
        pitch: usize,
        stream: &Stream,
    ) -> Result<()> {
        let copy = Memcpy2d {
            src_memory_type: MEMORY_DEVICE,
            src_device: source,
            src_pitch: pitch,
            dst_memory_type: MEMORY_DEVICE,
            dst_device: self.ptr,
            dst_pitch: self.pitch,
            width_in_bytes: self.width as usize * 4,
            height: self.height as usize,
            ..Default::default()
        };
        check(
            self.context.api,
            unsafe { (self.context.api.memcpy_2d_async)(&copy, stream.raw()) },
            "cuMemcpy2DAsync",
        )?;
        if let Some(event) = &self.ready {
            event.record_in_context(current, stream)?;
        }
        Ok(())
    }

    /// Read back as tightly packed BGRA.
    pub fn download(&self) -> Result<Vec<u8>> {
        if let Some(event) = &self.ready {
            let current = self.context.enter()?;
            event.synchronize_in_context(&current)?;
        }
        let row = self.width as usize * 4;
        let mut pixels = vec![0u8; row * self.height as usize];
        self.copy(Memcpy2d {
            src_memory_type: MEMORY_DEVICE,
            src_device: self.ptr,
            src_pitch: self.pitch,
            dst_memory_type: MEMORY_HOST,
            dst_host: pixels.as_mut_ptr().cast(),
            dst_pitch: row,
            width_in_bytes: row,
            height: self.height as usize,
            ..Default::default()
        })?;
        Ok(pixels)
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let api = self.context.api;
        if let Ok(_current) = self.context.enter() {
            unsafe {
                (api.mem_free)(self.ptr);
                if let Some(memory) = self.external {
                    (api.destroy_external_memory)(memory as *mut c_void);
                }
            }
        }
    }
}

/// The CUDA device that drives the X screen: NvFBC hands frames to a context
/// on that GPU. Matched through the PCI address of the DRM card with a
/// connected output; the first device when that cannot be told.
pub(crate) fn display_context() -> Result<Arc<Context>> {
    static ORDINAL: OnceLock<Result<c_int, String>> = OnceLock::new();
    let ordinal = ORDINAL
        .get_or_init(|| find_display_device().map_err(|e| format!("{e:#}")))
        .as_ref()
        .copied()
        .map_err(|e| anyhow!("{e}"))?;
    Context::shared(ordinal)
}

fn find_display_device() -> Result<c_int> {
    let connected = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("status"))
                .is_ok_and(|status| status.trim() == "connected")
        })
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let card = name.split('-').next()?.to_owned();
            let uevent =
                std::fs::read_to_string(format!("/sys/class/drm/{card}/device/uevent")).ok()?;
            uevent
                .lines()
                .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))
                .map(|slot| slot.to_ascii_lowercase())
        })
        .collect::<Vec<_>>();
    let devices = Context::devices()?;
    ensure!(!devices.is_empty(), "没有可用的 CUDA 设备");
    for &ordinal in &devices {
        let context = Context::shared(ordinal)?;
        if connected.iter().any(|slot| {
            context
                .pci_bus()
                .to_ascii_lowercase()
                .ends_with(slot.as_str())
        }) {
            return Ok(ordinal);
        }
    }
    Ok(devices[0])
}

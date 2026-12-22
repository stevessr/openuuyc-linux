//! The NVENC session shared by every platform: driver API loading, the preset
//! and rate-control configuration, reconfiguration, and encoding a registered
//! input. Platforms supply the device (D3D11 on Windows, a CUDA context on
//! Linux) and register their own input surface, so both encode with the same
//! parameters.
pub(crate) mod timing;

use super::{Codec, Color, Format, Rate};
use anyhow::{Context, Result, bail, ensure};
use openuuyc_nvenc_sys as nv;
use std::{
    ffi::{CStr, c_void},
    ptr,
    sync::{Arc, OnceLock},
};

pub(crate) use nv::{NV_ENC_BUFFER_FORMAT, NV_ENC_DEVICE_TYPE, NV_ENC_INPUT_RESOURCE_TYPE};

#[cfg(windows)]
type Library = libloading::os::windows::Library;
#[cfg(not(windows))]
type Library = libloading::Library;

pub(crate) struct Api {
    functions: nv::NV_ENCODE_API_FUNCTION_LIST,
    level: u32,
    version: u32,
    _library: Library,
}

// SAFETY: `Api` holds only the loaded driver library handle and immutable
// function pointers initialized before publication.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

impl Api {
    fn open_library() -> Result<(
        unsafe extern "C" fn(*mut u32) -> nv::NVENCSTATUS,
        unsafe extern "C" fn(*mut nv::NV_ENCODE_API_FUNCTION_LIST) -> nv::NVENCSTATUS,
        Library,
    )> {
        unsafe {
            // Driver installation is the only library source; never search the
            // working directory.
            #[cfg(windows)]
            let library =
                libloading::os::windows::Library::load_with_flags("nvEncodeAPI64.dll", 0x00000800)
                    .context("未找到 NVIDIA NVENC 驱动")?;
            #[cfg(not(windows))]
            let library = libloading::Library::new("libnvidia-encode.so.1")
                .context("未找到 NVIDIA NVENC 驱动")?;
            let maximum = *library.get::<unsafe extern "C" fn(*mut u32) -> nv::NVENCSTATUS>(
                b"NvEncodeAPIGetMaxSupportedVersion\0",
            )?;
            let create =
                *library.get::<unsafe extern "C" fn(
                    *mut nv::NV_ENCODE_API_FUNCTION_LIST,
                ) -> nv::NVENCSTATUS>(b"NvEncodeAPICreateInstance\0")?;
            Ok((maximum, create, library))
        }
    }
    #[cfg_attr(
        windows,
        allow(
            dead_code,
            reason = "Linux probes NVENC driver availability with Api::load()."
        )
    )]
    pub fn load() -> Result<Arc<Self>> {
        // One API instance per process, at the version the vendored bindings
        // were generated for (12.1). Calling NvEncodeAPICreateInstance a second
        // time with a different API version (the old AV1 probe used 12.1 while
        // H.264/H.265 used 13.0) switches the driver's active ABI: the cached
        // 13.0 function list then fails OpenEncodeSessionEx with
        // NV_ENC_ERR_INVALID_VERSION (15) for the rest of the process. That
        // disabled NVENC after the capability probe and dropped every stream to
        // the VA-API/QSV fallback.
        static API: OnceLock<Result<Arc<Api>, String>> = OnceLock::new();
        API.get_or_init(|| {
            Self::load_uncached()
                .map(Arc::new)
                .map_err(|e| format!("{e:#}"))
        })
        .clone()
        .map_err(|e| anyhow::anyhow!("{e}"))
    }
    fn load_uncached() -> Result<Self> {
        unsafe {
            let (maximum, create, library) = Self::open_library()?;
            let mut supported = 0;
            ensure!(
                maximum(&mut supported) == nv::NVENCSTATUS::NV_ENC_SUCCESS,
                "查询 NVENC API 失败"
            );
            ensure!(supported >= 0x80, "NVIDIA 驱动不支持NVENC API 8.0");
            // Stay on the 12.1 (0xc1) API the bindings in nvenc-sys were
            // generated for. Newer struct revisions (config 9, init 7, …)
            // expect fields the 12.1 structs do not have.
            let level = supported.min(0xc1);
            let version = (level >> 4) | ((level & 15) << 24);
            let mut functions = nv::NV_ENCODE_API_FUNCTION_LIST::default();
            functions.version = version | 0x70020000;
            ensure!(
                create(&mut functions) == nv::NVENCSTATUS::NV_ENC_SUCCESS,
                "创建 NVENC API 失败"
            );
            ensure!(
                functions.nvEncOpenEncodeSessionEx.is_some()
                    && (if level >= 0xa0 {
                        functions.nvEncGetEncodePresetConfigEx.is_some()
                    } else {
                        functions.nvEncGetEncodePresetConfig.is_some()
                    })
                    && functions.nvEncGetEncodeCaps.is_some()
                    && functions.nvEncInitializeEncoder.is_some()
                    && functions.nvEncCreateBitstreamBuffer.is_some()
                    && functions.nvEncDestroyBitstreamBuffer.is_some()
                    && functions.nvEncRegisterResource.is_some()
                    && functions.nvEncUnregisterResource.is_some()
                    && functions.nvEncMapInputResource.is_some()
                    && functions.nvEncUnmapInputResource.is_some()
                    && functions.nvEncEncodePicture.is_some()
                    && functions.nvEncLockBitstream.is_some()
                    && functions.nvEncUnlockBitstream.is_some()
                    && functions.nvEncReconfigureEncoder.is_some()
                    && functions.nvEncDestroyEncoder.is_some(),
                "NVENC 驱动接口不完整"
            );
            Ok(Self {
                functions,
                level,
                version,
                _library: library,
            })
        }
    }
    fn structure(&self, revision: u32, high: bool) -> u32 {
        self.version | 0x70000000 | (revision << 16) | if high { 1 << 31 } else { 0 }
    }
    fn preset_config_version(&self) -> u32 {
        if self.level >= 0xc2 {
            self.structure(5, true)
        } else {
            self.structure(4, true)
        }
    }
    fn config_version(&self) -> u32 {
        self.structure(
            if self.level == 0x80 {
                6
            } else if self.level < 0xc0 {
                7
            } else if self.level < 0xc2 {
                8
            } else {
                9
            },
            true,
        )
    }
    fn init_version(&self) -> u32 {
        self.structure(
            if self.level < 0xc1 {
                5
            } else if self.level < 0xc2 {
                6
            } else {
                7
            },
            true,
        )
    }
    fn reconfig_version(&self) -> u32 {
        self.structure(if self.level >= 0xc2 { 2 } else { 1 }, true)
    }
    fn register_resource_version(&self) -> u32 {
        self.structure(
            if self.level < 0xc0 {
                3
            } else if self.level < 0xc2 {
                4
            } else {
                5
            },
            false,
        )
    }
    fn pic_params_version(&self) -> u32 {
        self.structure(
            if self.level < 0xc0 {
                4
            } else if self.level < 0xc2 {
                6
            } else {
                7
            },
            true,
        )
    }
    fn lock_bitstream_version(&self) -> u32 {
        lock_bitstream_version_for(self.level, self.version)
    }
    fn preset_for(&self, codec: Codec, quality: i32) -> (nv::GUID, nv::NV_ENC_TUNING_INFO) {
        self.preset_for_mode(codec, quality, false)
    }
    fn preset_for_mode(
        &self,
        codec: Codec,
        quality: i32,
        vr_low_latency: bool,
    ) -> (nv::GUID, nv::NV_ENC_TUNING_INFO) {
        if self.level < 0xa0 {
            (
                nv::GUID {
                    Data1: 0xc5f733b9,
                    Data2: 0xea97,
                    Data3: 0x4cf9,
                    Data4: [0xbe, 0xc2, 0xbf, 0x78, 0xa7, 0x4f, 0xd1, 0x05],
                },
                nv::NV_ENC_TUNING_INFO(0),
            )
        } else if vr_low_latency {
            // Dual-eye VR requires ~3-4ms per stereo pair on 90 Hz headsets; P1 + ULL
            // avoids the ~9.7ms P4/AQ stall measured in pico-connect-linux.
            (
                nv::NV_ENC_PRESET_P1_GUID,
                nv::NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
            )
        } else if codec == Codec::Av1 {
            // AV1 benefits from P3 while keeping ultra-low-latency tuning.
            (
                nv::NV_ENC_PRESET_P3_GUID,
                nv::NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
            )
        } else if quality == 4 {
            // Official 4.51 policy (`0x180c247f0`): Original/Lossless tier (quality==4)
            // dynamically switches to P4 + HIGH_QUALITY for sharper detail.
            (
                nv::NV_ENC_PRESET_P4_GUID,
                nv::NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_HIGH_QUALITY,
            )
        } else {
            (
                if cfg!(target_os = "linux") { nv::NV_ENC_PRESET_P4_GUID } else { nv::NV_ENC_PRESET_P1_GUID },
                nv::NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
            )
        }
    }
    fn check(&self, session: *mut c_void, status: nv::NVENCSTATUS, operation: &str) -> Result<()> {
        if status == nv::NVENCSTATUS::NV_ENC_SUCCESS {
            return Ok(());
        }
        let detail = if session.is_null() {
            String::new()
        } else {
            self.functions
                .nvEncGetLastErrorString
                .and_then(|get| unsafe {
                    let p = get(session);
                    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
                })
                .unwrap_or_default()
        };
        bail!("NVENC {operation} 失败（{}）：{detail}", status.0)
    }
}

/// An input surface registered with a session, with its row pitch when the
/// input is a linear device buffer.
pub(crate) struct Registered(nv::NV_ENC_REGISTERED_PTR, u32);

/// An initialized NVENC session with its output bitstream buffer.
pub(crate) struct Session {
    diagnostics: timing::Diagnostics,
    rate_control: super::rate::Controller,
    api: Arc<Api>,
    session: *mut c_void,
    bitstream: nv::NV_ENC_OUTPUT_PTR,
    #[cfg(windows)]
    async_event: Option<windows::Win32::Foundation::HANDLE>,
    /// Pinned storage for `CUstream` handles registered with `nvEncSetIOCudaStreams`,
    /// which expects pointers *to* the stream handles (`NV_ENC_CUSTREAM_PTR`).
    io_streams: Option<Box<[*mut c_void; 2]>>,
    config: nv::NV_ENC_CONFIG,
    init: nv::NV_ENC_INITIALIZE_PARAMS,
    index: u32,
    quality: i32,
    force_next_idr: bool,
    maximum: (u32, u32),
    format: Format,
    color: Color,
    vr_low_latency: bool,
}

// The session is owned and driven by one capture thread at a time.
unsafe impl Send for Session {}

impl Session {
    /// Open and initialize a session on `device` of `device_type`.
    pub fn open(
        device_type: nv::NV_ENC_DEVICE_TYPE,
        device: *mut c_void,
        width: u32,
        height: u32,
        rate: Rate,
        format: Format,
        color: Color,
    ) -> Result<Self> {
        Self::open_inner(device_type, device, width, height, rate, format, color, false)
    }

    /// Open a low-latency VR stereo session tuned like `pico-connect-linux`
    /// (P1 + ULL, CBR, 4s GOP, zero B-frames, 2-frame VBV, repeat SPS/PPS).
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "Used by the Linux built-in PCVR encoder.")
    )]
    pub fn open_vr_low_latency(
        device_type: nv::NV_ENC_DEVICE_TYPE,
        device: *mut c_void,
        width: u32,
        height: u32,
        rate: Rate,
        format: Format,
        color: Color,
    ) -> Result<Self> {
        Self::open_inner(device_type, device, width, height, rate, format, color, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn open_inner(
        device_type: nv::NV_ENC_DEVICE_TYPE,
        device: *mut c_void,
        width: u32,
        height: u32,
        rate: Rate,
        format: Format,
        color: Color,
        vr_low_latency: bool,
    ) -> Result<Self> {
        let Rate {
            target: bitrate,
            fps,
            ..
        } = rate;
        ensure!(
            width > 0 && height > 0 && width % 2 == 0 && height % 2 == 0,
            "NVENC 尺寸必须为正偶数"
        );
        ensure!(
            (1..=165).contains(&fps) && bitrate > 0,
            "NVENC 编码参数无效"
        );
        let api = Api::load()?;
        ensure!(
            format.codec != Codec::Av1 || api.level >= 0xc0,
            "AV1需要NVENC API 12及支持的显卡驱动"
        );
        // Query the actual codec-specific preset; changing only its GUID on
        // reconfigure would leave the old preset configuration in place.
        let (preset_guid, tuning) = api.preset_for_mode(format.codec, rate.quality, vr_low_latency);
        let mut encoder = Self {
            diagnostics: timing::Diagnostics::default(),
            rate_control: super::rate::Controller::new(rate),
            api,
            session: ptr::null_mut(),
            bitstream: ptr::null_mut(),
            #[cfg(windows)]
            async_event: None,
            io_streams: None,
            config: nv::NV_ENC_CONFIG::default(),
            init: nv::NV_ENC_INITIALIZE_PARAMS::default(),
            index: 0,
            quality: rate.quality,
            force_next_idr: false,
            maximum: (0, 0),
            format,
            color,
            vr_low_latency,
        };
        unsafe {
            let mut open = nv::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS::default();
            open.version = encoder.api.structure(1, false);
            open.apiVersion = encoder.api.version;
            open.deviceType = device_type;
            open.device = device;
            let f = &encoder.api.functions;
            let status = f.nvEncOpenEncodeSessionEx.unwrap()(&mut open, &mut encoder.session);
            encoder
                .api
                .check(encoder.session, status, "OpenEncodeSessionEx")?;
            ensure!(!encoder.session.is_null(), "NVENC 未返回会话");
            let dimension = |cap| -> Result<u32> {
                let mut query = nv::NV_ENC_CAPS_PARAM::default();
                query.version = encoder.api.structure(1, false);
                query.capsToQuery = cap;
                let mut value = 0;
                encoder.api.check(
                    encoder.session,
                    f.nvEncGetEncodeCaps.unwrap()(
                        encoder.session,
                        codec_guid(format),
                        &mut query,
                        &mut value,
                    ),
                    "GetEncodeCaps",
                )?;
                ensure!(value > 0 && value <= 16384, "NVENC 返回无效尺寸能力");
                Ok(value as u32)
            };
            encoder.maximum = (
                dimension(nv::NV_ENC_CAPS::NV_ENC_CAPS_WIDTH_MAX)?,
                dimension(nv::NV_ENC_CAPS::NV_ENC_CAPS_HEIGHT_MAX)?,
            );
            ensure!(
                width <= encoder.maximum.0 && height <= encoder.maximum.1,
                "所选画面超出 NVENC 尺寸能力"
            );
            let engines = {
                let mut query = nv::NV_ENC_CAPS_PARAM::default();
                query.version = encoder.api.structure(1, false);
                query.capsToQuery = nv::NV_ENC_CAPS::NV_ENC_CAPS_NUM_ENCODER_ENGINES;
                let mut value = 0;
                (f.nvEncGetEncodeCaps.unwrap()(
                    encoder.session,
                    codec_guid(format),
                    &mut query,
                    &mut value,
                ) == nv::NVENCSTATUS::NV_ENC_SUCCESS)
                    .then_some(value)
            };
            encoder.config = build_codec_config(
                encoder.session,
                &encoder.api,
                format,
                encoder.color,
                preset_guid,
                tuning,
                rate,
                (width, height),
                vr_low_latency,
            )?;
            let mut init = nv::NV_ENC_INITIALIZE_PARAMS::default();
            init.version = encoder.api.init_version();
            init.encodeGUID = codec_guid(format);
            init.presetGUID = preset_guid;
            init.encodeWidth = width;
            init.encodeHeight = height;
            init.darWidth = width;
            init.darHeight = height;
            init.frameRateNum = fps;
            init.frameRateDen = 1;
            init.enablePTD = 1;
            #[cfg(windows)]
            let pending_event = {
                let mut query = nv::NV_ENC_CAPS_PARAM::default();
                query.version = encoder.api.structure(1, false);
                query.capsToQuery = nv::NV_ENC_CAPS::NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT;
                let mut value = 0;
                let supported = f.nvEncRegisterAsyncEvent.is_some()
                    && f.nvEncUnregisterAsyncEvent.is_some()
                    && f.nvEncGetEncodeCaps.unwrap()(
                        encoder.session,
                        codec_guid(format),
                        &mut query,
                        &mut value,
                    ) == nv::NVENCSTATUS::NV_ENC_SUCCESS
                    && value != 0;
                if supported {
                    windows::Win32::System::Threading::CreateEventW(None, false, false, None).ok()
                } else {
                    None
                }
            };
            #[cfg(not(windows))]
            let use_async = false;
            #[cfg(windows)]
            let use_async = pending_event.is_some();
            init.enableEncodeAsync = u32::from(use_async);
            init.set_enableOutputInVidmem(0);
            init.set_splitEncodeMode(0);
            init.maxEncodeWidth = width;
            init.maxEncodeHeight = height;
            init.tuningInfo = tuning;
            init.encodeConfig = &mut encoder.config;
            let init_status = f.nvEncInitializeEncoder.unwrap()(encoder.session, &mut init);
            if init_status != nv::NVENCSTATUS::NV_ENC_SUCCESS {
                #[cfg(windows)]
                if let Some(event) = pending_event {
                    let _ = windows::Win32::Foundation::CloseHandle(event);
                }
                encoder
                    .api
                    .check(encoder.session, init_status, "InitializeEncoder")?;
            }
            init.encodeConfig = ptr::null_mut();
            encoder.init = init;
            #[cfg(windows)]
            if let Some(event) = pending_event {
                let mut event_params = nv::NV_ENC_EVENT_PARAMS::default();
                event_params.version = encoder.api.structure(1, false);
                event_params.completionEvent = event.0;
                let status =
                    f.nvEncRegisterAsyncEvent.unwrap()(encoder.session, &mut event_params);
                if status != nv::NVENCSTATUS::NV_ENC_SUCCESS {
                    let _ = windows::Win32::Foundation::CloseHandle(event);
                    encoder
                        .api
                        .check(encoder.session, status, "RegisterAsyncEvent")?;
                }
                encoder.async_event = Some(event);
            }
            let mut buffer = nv::NV_ENC_CREATE_BITSTREAM_BUFFER::default();
            buffer.version = encoder.api.structure(1, false);
            encoder.api.check(
                encoder.session,
                f.nvEncCreateBitstreamBuffer.unwrap()(encoder.session, &mut buffer),
                "CreateBitstreamBuffer",
            )?;
            encoder.bitstream = buffer.bitstreamBuffer;
            ensure!(!encoder.bitstream.is_null(), "NVENC未返回码流缓冲");
            tracing::info!(
                width,
                height,
                fps,
                bitrate,
                quality = rate.quality,
                ?engines,
                backend = "NVENC",
                ?format,
                api = format_args!("{}.{}", encoder.api.level >> 4, encoder.api.level & 15),
                "host hardware encoder initialized"
            );
        }
        Ok(encoder)
    }

    /// Register an input surface of the session's size.
    pub fn register(
        &self,
        resource_type: nv::NV_ENC_INPUT_RESOURCE_TYPE,
        resource: *mut c_void,
        pitch: u32,
        buffer_format: nv::NV_ENC_BUFFER_FORMAT,
    ) -> Result<Registered> {
        unsafe {
            let mut registration = nv::NV_ENC_REGISTER_RESOURCE::default();
            registration.version = self.api.register_resource_version();
            registration.resourceType = resource_type;
            registration.width = self.init.encodeWidth;
            registration.height = self.init.encodeHeight;
            registration.pitch = pitch;
            registration.resourceToRegister = resource;
            registration.bufferFormat = buffer_format;
            registration.bufferUsage = nv::NV_ENC_BUFFER_USAGE::NV_ENC_INPUT_IMAGE;
            self.api.check(
                self.session,
                self.api.functions.nvEncRegisterResource.unwrap()(self.session, &mut registration),
                "RegisterResource",
            )?;
            ensure!(
                !registration.registeredResource.is_null(),
                "驱动未返回注册资源"
            );
            Ok(Registered(registration.registeredResource, pitch))
        }
    }

    pub fn unregister(&self, registered: Registered) {
        unsafe {
            self.api.functions.nvEncUnregisterResource.unwrap()(self.session, registered.0);
        }
    }

    /// Binds CUDA input/output streams to the session when supported (API >= 9.0).
    ///
    /// `nvEncSetIOCudaStreams` takes `NV_ENC_CUSTREAM_PTR`, which is a pointer
    /// *to* a `CUstream` variable rather than the stream handle value itself.
    pub fn set_io_cuda_streams(
        &mut self,
        input_stream: *mut c_void,
        output_stream: *mut c_void,
    ) -> Result<bool> {
        if self.api.level < 0x90 {
            return Ok(false);
        }
        let Some(bind) = self.api.functions.nvEncSetIOCudaStreams else {
            return Ok(false);
        };
        let mut streams = Box::new([input_stream, output_stream]);
        let in_ptr = if input_stream.is_null() {
            ptr::null_mut()
        } else {
            (&raw mut streams[0]).cast::<c_void>()
        };
        let out_ptr = if output_stream.is_null() {
            ptr::null_mut()
        } else {
            (&raw mut streams[1]).cast::<c_void>()
        };
        let status = unsafe { bind(self.session, in_ptr, out_ptr) };
        if status == nv::NVENCSTATUS::NV_ENC_SUCCESS {
            self.io_streams = Some(streams);
            Ok(true)
        } else {
            tracing::debug!(status = status.0, "nvEncSetIOCudaStreams unavailable; using stream sync");
            Ok(false)
        }
    }

    pub fn maximum_size(&self) -> (u32, u32) {
        self.maximum
    }

    /// Narrow the size capability to what the platform's input surface can
    /// hold, rejecting a session already larger than that.
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "Only the Windows planar 4:4:4 input is limited.")
    )]
    pub fn restrict_maximum(&mut self, limit: (u32, u32)) -> Result<()> {
        self.maximum = (self.maximum.0.min(limit.0), self.maximum.1.min(limit.1));
        ensure!(
            self.init.encodeWidth <= self.maximum.0 && self.init.encodeHeight <= self.maximum.1,
            "所选画面超出 NVENC 尺寸能力"
        );
        Ok(())
    }

    pub fn configure_rate(&mut self, rate: Rate) -> Result<bool> {
        ensure!(
            (1..=165).contains(&rate.fps) && rate.target > 0,
            "NVENC 重配参数无效"
        );
        let Some(update) = self.rate_control.decide(rate) else {
            return Ok(false);
        };
        let fps = update.rate.fps;
        let quality = update.rate.quality;
        let changed_quality = update.quality_changed || self.quality != quality;
        let (preset_guid, tuning) =
            self.api
                .preset_for_mode(self.format.codec, quality, self.vr_low_latency);
        let preset_changed = preset_guid != self.init.presetGUID || tuning != self.init.tuningInfo;
        let size = (self.init.encodeWidth, self.init.encodeHeight);
        let mut config = if preset_changed {
            unsafe {
                build_codec_config(
                    self.session,
                    &self.api,
                    self.format,
                    self.color,
                    preset_guid,
                    tuning,
                    update.rate,
                    size,
                    self.vr_low_latency,
                )?
            }
        } else {
            let mut config = self.config;
            set_rate(
                &mut config,
                self.format.codec,
                update.rate,
                size,
                self.vr_low_latency,
            );
            config
        };
        let mut params = nv::NV_ENC_RECONFIGURE_PARAMS::default();
        params.version = self.api.reconfig_version();
        params.reInitEncodeParams = self.init;
        params.reInitEncodeParams.presetGUID = preset_guid;
        params.reInitEncodeParams.tuningInfo = tuning;
        params.reInitEncodeParams.frameRateNum = fps;
        params.reInitEncodeParams.encodeConfig = &mut config;
        if preset_changed {
            params.set_resetEncoder(1);
            params.set_forceIDR(1);
        }
        let status = unsafe {
            self.api.functions.nvEncReconfigureEncoder.unwrap()(self.session, &mut params)
        };
        let result = self.api.check(self.session, status, "ReconfigureEncoder");
        if let Err(error) = result {
            let busy = matches!(
                status,
                nv::NVENCSTATUS::NV_ENC_ERR_ENCODER_BUSY | nv::NVENCSTATUS::NV_ENC_ERR_LOCK_BUSY
            );
            if busy && self.rate_control.retry_later() {
                tracing::warn!(%error, reason = update.reason(), "NVENC rate update busy; retry deferred");
                return Ok(false);
            }
            if preset_changed
                && matches!(
                    status,
                    nv::NVENCSTATUS::NV_ENC_ERR_INVALID_PARAM
                        | nv::NVENCSTATUS::NV_ENC_ERR_UNSUPPORTED_PARAM
                )
            {
                return Err(crate::platform::encoder::ReconfigureRequired(format!(
                    "NVENC 预设切换需要重建：{error:#}"
                ))
                .into());
            }
            if update.control_changed {
                return Err(error);
            }
            return Err(crate::platform::encoder::SwitchCandidate(format!(
                "NVENC调参失败：{error:#}"
            ))
            .into());
        }
        self.config = config;
        self.init = params.reInitEncodeParams;
        self.init.encodeConfig = ptr::null_mut();
        self.quality = quality;
        if changed_quality || preset_changed {
            self.force_next_idr = true;
        }
        self.rate_control.commit(update);
        tracing::debug!(
            reason = update.reason(),
            preset_changed,
            quality,
            requested_fps = rate.fps,
            configured_fps = self.init.frameRateNum,
            buffer_fps = update.rate.buffer_fps(),
            target_bps = self.config.rcParams.averageBitRate,
            peak_bps = self.config.rcParams.maxBitRate,
            vbv_bits = self.config.rcParams.vbvBufferSize,
            "NVENC rate parameters applied"
        );
        Ok(changed_quality || preset_changed)
    }

    /// Record a frame's stage times; slow frames are logged at most every 5 s.
    pub fn record(&mut self, timing: timing::Frame, success: bool) {
        self.diagnostics.record(timing, success);
    }

    /// Encode the picture currently in `input`.
    pub fn encode(
        &mut self,
        input: &Registered,
        timestamp_100ns: i64,
        keyframe: bool,
        timing: &mut timing::Frame,
    ) -> Result<Vec<super::Encoded>> {
        unsafe {
            let f = &self.api.functions;
            let mut map = nv::NV_ENC_MAP_INPUT_RESOURCE::default();
            map.version = self.api.structure(4, false);
            map.registeredResource = input.0;
            let mapped = f.nvEncMapInputResource.unwrap()(self.session, &mut map);
            timing.stage(2);
            self.api.check(self.session, mapped, "MapInputResource")?;
            let _mapped = Mapped {
                api: &self.api,
                session: self.session,
                input: map.mappedResource,
            };
            let mut picture = nv::NV_ENC_PIC_PARAMS::default();
            picture.version = self.api.pic_params_version();
            picture.inputWidth = self.init.encodeWidth;
            picture.inputHeight = self.init.encodeHeight;
            if input.1 != 0 {
                picture.inputPitch = input.1;
            }
            picture.inputBuffer = map.mappedResource;
            picture.bufferFmt = map.mappedBufferFmt;
            picture.outputBitstream = self.bitstream;
            picture.pictureStruct = nv::NV_ENC_PIC_STRUCT::NV_ENC_PIC_STRUCT_FRAME;
            picture.inputTimeStamp = timestamp_100ns.max(0) as u64;
            picture.inputDuration = 10_000_000 / u64::from(self.init.frameRateNum);
            picture.frameIdx = self.index;
            self.index = self.index.wrapping_add(1);
            let keyframe = keyframe || std::mem::take(&mut self.force_next_idr);
            if keyframe {
                picture.encodePicFlags = 6;
            }
            #[cfg(windows)]
            if let Some(event) = self.async_event {
                picture.completionEvent = event.0;
            }
            let status = f.nvEncEncodePicture.unwrap()(self.session, &mut picture);
            timing.stage(3);
            if status == nv::NVENCSTATUS::NV_ENC_ERR_NEED_MORE_INPUT {
                return Ok(Vec::new());
            }
            self.api.check(self.session, status, "EncodePicture")?;
            #[cfg(windows)]
            if let Some(event) = self.async_event {
                let wait = windows::Win32::System::Threading::WaitForSingleObject(event, 1000);
                ensure!(
                    wait == windows::Win32::Foundation::WAIT_OBJECT_0,
                    "NVENC 异步编码等待失败（{}）",
                    wait.0
                );
            }
            let mut bitstream = nv::NV_ENC_LOCK_BITSTREAM::default();
            bitstream.version = self.api.lock_bitstream_version();
            bitstream.outputBitstream = self.bitstream;
            let locked = f.nvEncLockBitstream.unwrap()(self.session, &mut bitstream);
            timing.stage(4);
            self.api.check(self.session, locked, "LockBitstream")?;
            let _locked = Locked {
                api: &self.api,
                session: self.session,
                output: self.bitstream,
            };
            ensure!(
                !bitstream.bitstreamBufferPtr.is_null()
                    && bitstream.bitstreamSizeInBytes > 0
                    && bitstream.bitstreamSizeInBytes <= 64 * 1024 * 1024,
                "NVENC 输出码流无效"
            );
            let bytes = std::slice::from_raw_parts(
                bitstream.bitstreamBufferPtr.cast::<u8>(),
                bitstream.bitstreamSizeInBytes as usize,
            )
            .to_vec();
            let is_idr = bitstream.pictureType == nv::NV_ENC_PIC_TYPE::NV_ENC_PIC_TYPE_IDR;
            if is_idr {
                tracing::debug!(
                    bytes = bytes.len(),
                    avg_qp = bitstream.frameAvgQP,
                    "NVENC IDR frame locked"
                );
            }
            Ok(vec![super::Encoded {
                format: self.format,
                color: self.color.space(None),
                data: bytes,
                keyframe: is_idr,
                is_new: true,
                timing: None,
                timestamp_100ns: bitstream
                    .outputTimeStamp
                    .try_into()
                    .context("NVENC 时间戳溢出")?,
            }])
        }
    }
}
fn codec_guid(format: Format) -> nv::GUID {
    match format.codec {
        Codec::H264 => nv::NV_ENC_CODEC_H264_GUID,
        Codec::H265 => nv::NV_ENC_CODEC_HEVC_GUID,
        Codec::Av1 => nv::NV_ENC_CODEC_AV1_GUID,
    }
}
#[allow(clippy::too_many_arguments)]
unsafe fn build_codec_config(
    session: *mut c_void,
    api: &Api,
    format: Format,
    color_mode: Color,
    preset_guid: nv::GUID,
    tuning: nv::NV_ENC_TUNING_INFO,
    rate: Rate,
    size: (u32, u32),
    vr_low_latency: bool,
) -> Result<nv::NV_ENC_CONFIG> {
    let f = &api.functions;
    let mut preset = nv::NV_ENC_PRESET_CONFIG::default();
    preset.version = api.preset_config_version();
    preset.presetCfg.version = api.config_version();
    let status = if api.level >= 0xa0 {
        unsafe {
            f.nvEncGetEncodePresetConfigEx.unwrap()(
                session,
                codec_guid(format),
                preset_guid,
                tuning,
                &mut preset,
            )
        }
    } else {
        unsafe {
            f.nvEncGetEncodePresetConfig.unwrap()(
                session,
                codec_guid(format),
                preset_guid,
                &mut preset,
            )
        }
    };
    api.check(session, status, "GetEncodePresetConfigEx")?;
    let mut config = preset.presetCfg;
    config.version = api.config_version();
    // Retain the queried driver preset's profile for ordinary H264.
    // Chroma/depth use explicit profiles only where the codec requires it.
    if format.chroma == 3 {
        config.profileGUID = if format.codec == Codec::H264 {
            nv::NV_ENC_H264_PROFILE_HIGH_444_GUID
        } else {
            nv::NV_ENC_HEVC_PROFILE_FREXT_GUID
        };
    } else if format.codec == Codec::H265 {
        config.profileGUID = if format.depth == 10 {
            nv::NV_ENC_HEVC_PROFILE_MAIN10_GUID
        } else {
            nv::NV_ENC_HEVC_PROFILE_MAIN_GUID
        };
    }
    let gop_period = if vr_low_latency {
        rate.fps.max(1).saturating_mul(4)
    } else {
        u32::MAX
    };
    config.gopLength = gop_period;
    config.frameIntervalP = 1;
    config.frameFieldMode =
        nv::NV_ENC_PARAMS_FRAME_FIELD_MODE::NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME;
    config.mvPrecision = nv::NV_ENC_MV_PRECISION::NV_ENC_MV_PRECISION_QUARTER_PEL;
    config.rcParams.rateControlMode = if vr_low_latency {
        nv::NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_CBR
    } else {
        nv::NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_VBR
    };
    config.rcParams.set_enableAQ(u32::from(!vr_low_latency));
    config.rcParams.set_enableTemporalAQ(0);
    config.rcParams.set_enableLookahead(0);
    config.rcParams.set_disableIadapt(1);
    config.rcParams.set_zeroReorderDelay(1);
    config.rcParams.lookaheadDepth = 0;
    config.rcParams.multiPass = nv::NV_ENC_MULTI_PASS::NV_ENC_MULTI_PASS_DISABLED;
    config.rcParams.lowDelayKeyFrameScale = if vr_low_latency {
        2
    } else {
        u8::from(api.level >= 0xa0)
    };
    set_rate(&mut config, format.codec, rate, size, vr_low_latency);
    let color = color_mode.space(None);
    if format.codec == Codec::Av1 {
        config.profileGUID = nv::NV_ENC_AV1_PROFILE_MAIN_GUID;
        let av1 = unsafe { &mut config.encodeCodecConfig.av1Config };
        av1.idrPeriod = gop_period;
        av1.maxNumRefFramesInDPB = 1;
        av1.numFwdRefs = nv::NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1;
        av1.numBwdRefs = nv::NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1;
        av1.set_chromaFormatIDC(1);
        av1.set_inputPixelBitDepthMinus8(u32::from(format.depth - 8));
        av1.set_pixelBitDepthMinus8(u32::from(format.depth - 8));
        av1.set_repeatSeqHdr(1);
        av1.set_outputAnnexBFormat(0);
        av1.set_enableBitstreamPadding(0);
        // Captured desktop pixels are coded directly; synthetic grain
        // is outside the low-delay stream contract, including presets.
        av1.set_enableFilmGrainParams(0);
        av1.filmGrainParams = ptr::null_mut();
        av1.maxTemporalLayersMinus1 = 0;
        av1.colorPrimaries = nv::NV_ENC_VUI_COLOR_PRIMARIES(color.primaries.into());
        av1.transferCharacteristics = nv::NV_ENC_VUI_TRANSFER_CHARACTERISTIC(color.transfer.into());
        av1.matrixCoefficients = nv::NV_ENC_VUI_MATRIX_COEFFS(color.matrix.into());
        av1.colorRange = u32::from(color.range == 2);
    } else {
        let vui = if format.codec == Codec::H264 {
            let h264 = unsafe { &mut config.encodeCodecConfig.h264Config };
            h264.level = 0;
            h264.idrPeriod = gop_period;
            h264.maxNumRefFrames = 1;
            h264.chromaFormatIDC = u32::from(format.chroma);
            h264.sliceMode = 3;
            h264.sliceModeData = 1;
            // Official 4.51 bit clear mask (`0xFFF5FC8F`): disable all redundant SEI/AUD/Filler.
            // VR streaming enables repeatSPSPPS so packet-loss recovery never drops headers.
            h264.set_repeatSPSPPS(u32::from(vr_low_latency));
            h264.set_outputBufferingPeriodSEI(0);
            h264.set_outputPictureTimingSEI(0);
            h264.set_outputAUD(0);
            h264.set_outputFramePackingSEI(0);
            h264.set_outputRecoveryPointSEI(0);
            h264.set_enableFillerDataInsertion(0);
            h264.set_enableScalabilityInfoSEI(0);
            // Without this, decoders may infer a full DPB of reorder
            // delay even though frameIntervalP=1 disables B frames.
            h264.h264VUIParameters.bitstreamRestrictionFlag = 1;
            &mut h264.h264VUIParameters
        } else {
            let hevc = unsafe { &mut config.encodeCodecConfig.hevcConfig };
            hevc.level = 0;
            hevc.idrPeriod = gop_period;
            hevc.maxNumRefFramesInDPB = 1;
            hevc.set_chromaFormatIDC(u32::from(format.chroma));
            // Official 4.51 (`nvenc_451_init.c:1442-1455`): API >= 12.2 replaces
            // pixelBitDepthMinus8 with inputBitDepth / outputBitDepth at offset 0xC8 (reserved1[2..=3]).
            if api.level >= 0xc2 {
                hevc.set_pixelBitDepthMinus8(0);
                hevc.reserved1[2] = u32::from(format.depth);
                hevc.reserved1[3] = u32::from(format.depth);
            } else {
                hevc.set_pixelBitDepthMinus8(u32::from(format.depth - 8));
                hevc.reserved1[2] = 0;
                hevc.reserved1[3] = 0;
            }
            hevc.sliceMode = 3;
            hevc.sliceModeData = 1;
            // Official 4.51 bit clear mask (`0xFFFEBFE3`): disable all redundant SEI/AUD/Filler.
            hevc.set_repeatSPSPPS(u32::from(vr_low_latency));
            hevc.set_outputBufferingPeriodSEI(0);
            hevc.set_outputPictureTimingSEI(0);
            hevc.set_outputAUD(0);
            hevc.set_enableFillerDataInsertion(0);
            &mut hevc.hevcVUIParameters
        };
        vui.videoSignalTypePresentFlag = 1;
        vui.videoFormat = nv::NV_ENC_VUI_VIDEO_FORMAT::NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
        vui.videoFullRangeFlag = u32::from(color.range == 2);
        vui.colourDescriptionPresentFlag = 1;
        vui.colourPrimaries = nv::NV_ENC_VUI_COLOR_PRIMARIES(color.primaries.into());
        vui.transferCharacteristics = nv::NV_ENC_VUI_TRANSFER_CHARACTERISTIC(color.transfer.into());
        vui.colourMatrix = nv::NV_ENC_VUI_MATRIX_COEFFS(color.matrix.into());
    }
    Ok(config)
}
fn set_rate(
    config: &mut nv::NV_ENC_CONFIG,
    codec: Codec,
    rate: Rate,
    size: (u32, u32),
    vr_low_latency: bool,
) {
    config.rcParams.averageBitRate = rate.target;
    config.rcParams.maxBitRate = rate.peak.max(rate.target);
    let buffer_fps = rate.buffer_fps();
    let vbv = if vr_low_latency {
        (u64::from(rate.target) * 2 / u64::from(buffer_fps.max(1)))
            .clamp(1, u64::from(u32::MAX)) as u32
    } else if codec == Codec::Av1 {
        (u64::from(rate.target) / u64::from(buffer_fps)).clamp(1, u64::from(u32::MAX)) as u32
    } else {
        Rate::vbv_bits(rate.target, buffer_fps)
    };
    config.rcParams.vbvBufferSize = vbv.max(1);
    config.rcParams.vbvInitialDelay = if vr_low_latency { vbv.max(1) } else { 0 };
    if codec == Codec::Av1 {
        let qp = av1_minimum_qp(rate.quality_target.bitrate, size, rate.quality_target.fps);
        config.rcParams.set_enableMinQP(u32::from(qp != 0));
        config.rcParams.minQP = nv::NV_ENC_QP {
            qpInterP: qp,
            qpInterB: qp,
            qpIntra: qp,
        };
    }
}
fn av1_minimum_qp(bitrate: u32, size: (u32, u32), fps: u32) -> u32 {
    // The selected ceiling/FPS stay stable through congestion and idle input.
    // One policy for every tier, custom rate and bit depth. Keep the measured
    // conservative floor at <=0.1 bits/pixel/frame, then smoothly release it
    // by 0.2 so a generous budget can still improve precision. This limits
    // refinement, never forces frames to spend the available bandwidth.
    let pixels_per_second =
        f64::from(size.0.max(1)) * f64::from(size.1.max(1)) * f64::from(fps.max(1));
    let density = f64::from(bitrate) / pixels_per_second;
    ((0.2 - density) * 400.0).round().clamp(0.0, 40.0) as u32
}
struct Mapped<'a> {
    api: &'a Api,
    session: *mut c_void,
    input: nv::NV_ENC_INPUT_PTR,
}
impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.functions.nvEncUnmapInputResource.unwrap())(self.session, self.input);
        }
    }
}
struct Locked<'a> {
    api: &'a Api,
    session: *mut c_void,
    output: nv::NV_ENC_OUTPUT_PTR,
}
impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.functions.nvEncUnlockBitstream.unwrap())(self.session, self.output);
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let f = &self.api.functions;
            #[cfg(windows)]
            if let Some(event) = self.async_event.take() {
                if let Some(unregister) = f.nvEncUnregisterAsyncEvent {
                    let mut event_params = nv::NV_ENC_EVENT_PARAMS::default();
                    event_params.version = self.api.structure(1, false);
                    event_params.completionEvent = event.0;
                    let _ = unregister(self.session, &mut event_params);
                }
                let _ = windows::Win32::Foundation::CloseHandle(event);
            }
            if !self.bitstream.is_null() {
                f.nvEncDestroyBitstreamBuffer.unwrap()(self.session, self.bitstream);
            }
            if !self.session.is_null() {
                f.nvEncDestroyEncoder.unwrap()(self.session);
            }
        }
    }
}

fn lock_bitstream_version_for(level: u32, version: u32) -> u32 {
    let (ver, high_bit) = if level >= 0xc2 {
        (2, true)
    } else if level == 0xc0 {
        (2, false)
    } else {
        (1, level >= 0xc1)
    };
    version | (ver << 16) | (0x7 << 28) | if high_bit { 1 << 31 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvenc_lock_bitstream_version_matches_api_table() {
        let api_ver = |level: u32| (level >> 4) | ((level & 15) << 24);
        // API 12.0 (0xc0): struct version 2, high bit = 0 (NV_ENC_LOCK_BITSTREAM_VER in n12.0.16.2.h).
        let v120 = lock_bitstream_version_for(0xc0, api_ver(0xc0));
        assert_eq!((v120 >> 16) & 0xFF, 2);
        assert_eq!(v120 & (1 << 31), 0);

        // API 12.1 (0xc1): struct version 1, high bit = 1.
        let v121 = lock_bitstream_version_for(0xc1, api_ver(0xc1));
        assert_eq!((v121 >> 16) & 0xFF, 1);
        assert_ne!(v121 & (1 << 31), 0);

        // API 12.2 / 13.0: struct version 2, high bit = 1.
        let v130 = lock_bitstream_version_for(0xd0, api_ver(0xd0));
        assert_eq!((v130 >> 16) & 0xFF, 2);
        assert_ne!(v130 & (1 << 31), 0);
    }
}

//! Built-in usbip bridge in pure Rust (no Python, no external commands).
//!
//! Port of the previously bundled `devtools/usb-bridge.py` (serve + relay
//! modes), verified against the Linux kernel usbip protocol documentation. The
//! local machine exports one real USB device over the usbip protocol through an
//! existing OpenUUYC TCP mapping; the controlled machine pairs tunnel bytes
//! with a usbip client entry point so `usbip attach` can import the device.
#![allow(unsafe_op_in_unsafe_fn)]
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub(crate) type StopFlag = Arc<AtomicBool>;

const USBIP_VERSION: u16 = 0x0111;
const OP_REQ_DEVLIST: u16 = 0x8005;
const OP_REP_DEVLIST: u16 = 0x0005;
const OP_REQ_IMPORT: u16 = 0x8003;
const OP_REP_IMPORT: u16 = 0x0003;
const OP_UNREQ_EXPORT: u16 = 0x8001;
const USBIP_CMD_SUBMIT: u32 = 1;
const USBIP_CMD_UNLINK: u32 = 2;
const USBIP_RET_SUBMIT: u32 = 3;
const USBIP_RET_UNLINK: u32 = 4;
const USBIP_DIR_OUT: u32 = 0;
const USBIP_DIR_IN: u32 = 1;
const USBIP_EOPNOTSUPP: i32 = -95;
const USBIP_ECONNRESET: i32 = -104;
const NON_ISO_PACKETS: u32 = u32::MAX;

const USBDEVFS_URB_TYPE_INTERRUPT: u8 = 1;
const USBDEVFS_URB_TYPE_CONTROL: u8 = 2;
const USBDEVFS_URB_TYPE_BULK: u8 = 3;

const DEFAULT_ATTACH_PORT: u16 = 3240;
/// /sys/.../speed carries Mbit/s; usbip wants USB_SPEED_* enum values.
const SPEED_MAP: [(&str, u32); 5] = [("1.5", 1), ("12", 2), ("480", 3), ("5000", 5), ("10000", 6)];

fn put16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_be_bytes());
}
fn put32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}
fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn encode_op(buffer: &mut Vec<u8>, code: u16, status: u32) {
    put16(buffer, USBIP_VERSION);
    put16(buffer, code);
    put32(buffer, status);
}

fn parse_op(data: &[u8]) -> Result<(u16, u16, u32)> {
    ensure!(data.len() >= 8, "usbip 操作头被截断");
    let version = be16(&data[0..2]);
    ensure!(
        version == USBIP_VERSION,
        "usbip 协议版本不受支持：0x{version:04x}"
    );
    Ok((version, be16(&data[2..4]), be32(&data[4..8])))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceBlock {
    pub path: String,
    pub busid: String,
    pub busnum: u32,
    pub devnum: u32,
    pub speed: u32,
    pub id_vendor: u16,
    pub id_product: u16,
    pub bcd_device: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub configuration: u8,
    pub num_configurations: u8,
    pub interfaces: Vec<(u8, u8, u8)>,
}

#[cfg(test)]
const DEVICE_BLOCK_FIXED: usize = 256 + 32 + 4 * 3 + 2 * 3 + 6;

fn encode_device_block(dev: &DeviceBlock) -> Result<Vec<u8>> {
    let path = dev.path.as_bytes();
    let busid = dev.busid.as_bytes();
    ensure!(
        path.len() <= 255 && busid.len() <= 31,
        "path 或 busid 过长，超出 usbip 设备块容量"
    );
    let mut block = vec![0u8; 256];
    block[..path.len()].copy_from_slice(path);
    let mut id = vec![0u8; 32];
    id[..busid.len()].copy_from_slice(busid);
    block.extend_from_slice(&id);
    put32(&mut block, dev.busnum);
    put32(&mut block, dev.devnum);
    put32(&mut block, dev.speed);
    put16(&mut block, dev.id_vendor);
    put16(&mut block, dev.id_product);
    put16(&mut block, dev.bcd_device);
    block.extend_from_slice(&[
        dev.class,
        dev.subclass,
        dev.protocol,
        dev.configuration,
        dev.num_configurations,
        dev.interfaces.len() as u8,
    ]);
    for (class, subclass, protocol) in &dev.interfaces {
        block.extend_from_slice(&[*class, *subclass, *protocol, 0]);
    }
    Ok(block)
}

#[cfg(test)]
fn parse_device_block(data: &[u8], offset: usize) -> Result<(DeviceBlock, usize)> {
    ensure!(data.len() >= offset + DEVICE_BLOCK_FIXED, "usbip 设备块被截断");
    let mut at = offset;
    let cstr = |field: &[u8]| -> String {
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        String::from_utf8_lossy(&field[..end]).into_owned()
    };
    let path = cstr(&data[at..at + 256]);
    at += 256;
    let busid = cstr(&data[at..at + 32]);
    at += 32;
    let busnum = be32(&data[at..at + 4]);
    let devnum = be32(&data[at + 4..at + 8]);
    let speed = be32(&data[at + 8..at + 12]);
    let id_vendor = be16(&data[at + 12..at + 14]);
    let id_product = be16(&data[at + 14..at + 16]);
    let bcd_device = be16(&data[at + 16..at + 18]);
    let (class, subclass, protocol, configuration, num_configurations, num_interfaces) = (
        data[at + 18],
        data[at + 19],
        data[at + 20],
        data[at + 21],
        data[at + 22],
        data[at + 23],
    );
    at += 24;
    let mut interfaces = Vec::new();
    for _ in 0..num_interfaces {
        ensure!(data.len() >= at + 4, "usbip 接口块被截断");
        interfaces.push((data[at], data[at + 1], data[at + 2]));
        at += 4;
    }
    Ok((
        DeviceBlock {
            path,
            busid,
            busnum,
            devnum,
            speed,
            id_vendor,
            id_product,
            bcd_device,
            class,
            subclass,
            protocol,
            configuration,
            num_configurations,
            interfaces,
        },
        at,
    ))
}

fn encode_rep_devlist(dev: &DeviceBlock) -> Result<Vec<u8>> {
    let mut reply = Vec::new();
    encode_op(&mut reply, OP_REP_DEVLIST, 0);
    put32(&mut reply, 1);
    reply.extend_from_slice(&encode_device_block(dev)?);
    Ok(reply)
}

fn encode_rep_import(dev: &DeviceBlock) -> Result<Vec<u8>> {
    let mut reply = Vec::new();
    encode_op(&mut reply, OP_REP_IMPORT, 0);
    reply.extend_from_slice(&encode_device_block(dev)?);
    Ok(reply)
}

fn encode_rep_import_error() -> Vec<u8> {
    let mut reply = Vec::new();
    encode_op(&mut reply, OP_REP_IMPORT, 1);
    reply
}

fn encode_header_basic(
    command: u32,
    seqnum: u32,
    devid: u32,
    direction: u32,
    endpoint: u32,
) -> Vec<u8> {
    let mut header = Vec::with_capacity(20);
    put32(&mut header, command);
    put32(&mut header, seqnum);
    put32(&mut header, devid);
    put32(&mut header, direction);
    put32(&mut header, endpoint);
    header
}

fn parse_header_basic(data: &[u8]) -> Result<(u32, u32, u32, u32, u32)> {
    ensure!(data.len() >= 20, "usbip basic 头被截断");
    Ok((
        be32(&data[0..4]),
        be32(&data[4..8]),
        be32(&data[8..12]),
        be32(&data[12..16]),
        be32(&data[16..20]),
    ))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn encode_cmd_submit(
    seqnum: u32,
    devid: u32,
    direction: u32,
    endpoint: u32,
    transfer_flags: u32,
    transfer_buffer_length: u32,
    start_frame: u32,
    number_of_packets: u32,
    interval: u32,
    setup: &[u8; 8],
) -> Vec<u8> {
    let mut frame = encode_header_basic(USBIP_CMD_SUBMIT, seqnum, devid, direction, endpoint);
    put32(&mut frame, transfer_flags);
    put32(&mut frame, transfer_buffer_length);
    put32(&mut frame, start_frame);
    put32(&mut frame, number_of_packets);
    put32(&mut frame, interval);
    frame.extend_from_slice(setup);
    frame
}

fn parse_cmd_submit(data: &[u8]) -> Result<(u32, u32, u32, u32, u32, [u8; 8])> {
    ensure!(data.len() >= 48, "usbip cmd_submit 头被截断");
    let mut setup = [0u8; 8];
    setup.copy_from_slice(&data[40..48]);
    Ok((
        be32(&data[20..24]),
        be32(&data[24..28]),
        be32(&data[28..32]),
        be32(&data[32..36]),
        be32(&data[36..40]),
        setup,
    ))
}

fn encode_ret_submit(
    seqnum: u32,
    status: i32,
    actual_length: u32,
    direction: u32,
    data: &[u8],
) -> Vec<u8> {
    let mut frame = encode_header_basic(USBIP_RET_SUBMIT, seqnum, 0, 0, 0);
    put32(&mut frame, status as u32);
    put32(&mut frame, actual_length);
    put32(&mut frame, 0);
    put32(&mut frame, NON_ISO_PACKETS);
    put32(&mut frame, 0);
    frame.extend_from_slice(&[0u8; 8]);
    if direction == USBIP_DIR_IN {
        frame.extend_from_slice(data);
    }
    frame
}

fn encode_ret_unlink(seqnum: u32, status: i32) -> Vec<u8> {
    let mut frame = encode_header_basic(USBIP_RET_UNLINK, seqnum, 0, 0, 0);
    put32(&mut frame, status as u32);
    frame.extend_from_slice(&[0u8; 24]);
    frame
}

/// busid must look like 1-2 or 1-2.3 and never contain path separators.
fn validate_busid(busid: &str) -> Result<String> {
    let trimmed = busid.trim();
    let numeric_parts = !trimmed.is_empty()
        && trimmed
            .split(['-', '.'])
            .all(|part| part.chars().all(|c| c.is_ascii_digit()));
    ensure!(
        numeric_parts
            && trimmed.starts_with(|c: char| c.is_ascii_digit())
            && trimmed.contains('-')
            && !trimmed.contains("..")
            && !trimmed.contains(['/', '\\', ':']),
        "busid 应形如 1-2 或 1-2.3，且不含路径分隔符"
    );
    Ok(trimmed.to_string())
}

fn read_attr(root: &str, busid: &str, attr: &str) -> Option<String> {
    std::fs::read_to_string(format!("{root}/{busid}/{attr}"))
        .ok()
        .map(|text| text.trim().to_string())
}

fn parse_hex(text: Option<String>) -> u32 {
    text.and_then(|value| u32::from_str_radix(&value, 16).ok())
        .unwrap_or(0)
}

fn parse_speed(text: Option<String>) -> u32 {
    text.and_then(|value| {
        SPEED_MAP
            .iter()
            .find(|(raw, _)| *raw == value)
            .map(|(_, speed)| *speed)
    })
    .unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceInfo {
    pub busid: String,
    pub path: String,
    pub busnum: u32,
    pub devnum: u32,
    pub speed: u32,
    pub id_vendor: u16,
    pub id_product: u16,
    pub bcd_device: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub configuration: u8,
    pub num_interfaces: u32,
}

fn parse_u32(text: Option<String>) -> Option<u32> {
    text.and_then(|value| value.parse().ok())
}

/// Read one device's attributes from a sysfs-like root (testable).
fn parse_device(root: &str, busid: &str) -> Result<DeviceInfo> {
    let busnum = parse_u32(read_attr(root, busid, "busnum"));
    let devnum = parse_u32(read_attr(root, busid, "devnum"));
    let (Some(busnum), Some(devnum)) = (busnum, devnum) else {
        bail!("busid {busid} 不存在于 {root}");
    };
    let path = std::fs::canonicalize(format!("{root}/{busid}"))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| format!("{root}/{busid}"));
    Ok(DeviceInfo {
        busid: busid.to_string(),
        path,
        busnum,
        devnum,
        speed: parse_speed(read_attr(root, busid, "speed")),
        id_vendor: parse_hex(read_attr(root, busid, "idVendor")) as u16,
        id_product: parse_hex(read_attr(root, busid, "idProduct")) as u16,
        bcd_device: parse_hex(read_attr(root, busid, "bcdDevice")) as u16,
        class: parse_hex(read_attr(root, busid, "bDeviceClass")) as u8,
        subclass: parse_hex(read_attr(root, busid, "bDeviceSubClass")) as u8,
        protocol: parse_hex(read_attr(root, busid, "bDeviceProtocol")) as u8,
        configuration: read_attr(root, busid, "bConfigurationValue")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1),
        num_interfaces: parse_u32(read_attr(root, busid, "bNumInterfaces")).unwrap_or(0),
    })
}

fn into_block(dev: &DeviceInfo, interfaces: &[(u8, u8, u8)]) -> DeviceBlock {
    DeviceBlock {
        path: dev.path.clone(),
        busid: dev.busid.clone(),
        busnum: dev.busnum,
        devnum: dev.devnum,
        speed: dev.speed,
        id_vendor: dev.id_vendor,
        id_product: dev.id_product,
        bcd_device: dev.bcd_device,
        class: dev.class,
        subclass: dev.subclass,
        protocol: dev.protocol,
        configuration: dev.configuration,
        num_configurations: 1,
        interfaces: interfaces.to_vec(),
    }
}

fn read_interfaces(root: &str, dev: &DeviceInfo) -> Vec<(u8, u8, u8)> {
    (0..dev.num_interfaces)
        .map(|index| {
            let node = format!("{}:{}.{}", dev.busid, dev.configuration, index);
            (
                parse_hex(read_attr(root, &node, "bInterfaceClass")) as u8,
                parse_hex(read_attr(root, &node, "bInterfaceSubClass")) as u8,
                parse_hex(read_attr(root, &node, "bInterfaceProtocol")) as u8,
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// usbfs URB engine
// ---------------------------------------------------------------------------

const fn ioc(direction: u32, kind: u8, nr: u8, size: usize) -> u32 {
    (direction << 30) | ((size as u32) << 16) | ((kind as u32) << 8) | nr as u32
}

// Values follow /usr/include/linux/usbdevice_fs.h; sizeof(struct usbdevfs_urb)
// is 56 bytes on 64-bit (two trailing pointer-sized members, no iso array).
const USBDEVFS_SUBMITURB: u32 = ioc(1, b'U', 10, 56);
const USBDEVFS_DISCARDURB: u32 = ioc(0, b'U', 11, 0);
const USBDEVFS_REAPURBNDELAY: u32 = ioc(1, b'U', 13, 8);
const USBDEVFS_GETDRIVER: u32 = ioc(1, b'U', 8, 260);
const USBDEVFS_DISCONNECT: u32 = ioc(0, b'U', 22, 0);
/// _IOWR('U', 18, struct usbdevfs_ioctl): per-interface ioctl dispatcher,
/// the only path the kernel implements for releasing a bound driver.
const USBDEVFS_IOCTL: u32 = ioc(3, b'U', 18, 16);
/// _IOR('U', 15, unsigned int)
const USBDEVFS_CLAIMINTERFACE: u32 = ioc(2, b'U', 15, 4);
/// _IOR('U', 27, struct usbdevfs_disconnect_claim): atomically detaches
/// whatever driver is bound and claims the interface for usbfs.
const USBDEVFS_DISCONNECT_CLAIM: u32 = ioc(2, b'U', 27, 264);
/// Kernel sysfs root holding driver bind files, e.g. .../drivers/usbhid/bind.
const DEFAULT_DRIVERS_ROOT: &str = "/sys/bus/usb/drivers";

/// Mirrors `struct usbdevfs_urb` (56 bytes on 64-bit). Field order and
/// alignment must match the kernel layout.
#[repr(C, align(8))]
struct UsbdevfsUrb {
    urb_type: u8,
    endpoint: u8,
    status: i32,
    flags: u32,
    buffer: *mut libc::c_void,
    buffer_length: i32,
    actual_length: i32,
    start_frame: i32,
    number_of_packets: i32,
    error_count: i32,
    signr: u32,
    usercontext: *mut libc::c_void,
}

#[repr(C)]
struct UsbdevfsGetDriver {
    interface: libc::c_uint,
    driver: [libc::c_char; 256],
}

/// Mirrors struct usbdevfs_ioctl: per-interface ioctl dispatcher. ioctl_code
/// carries the code-only USBDEVFS_DISCONNECT constant; data stays null.
#[repr(C)]
struct UsbdevfsIoctl {
    ifno: i32,
    ioctl_code: i32,
    data: *mut libc::c_void,
}

/// Mirrors struct usbdevfs_disconnect_claim: flags=0 with an empty driver
/// name means "detach whatever is bound, then claim for usbfs", atomically.
#[repr(C)]
struct UsbdevfsDisconnectClaim {
    interface: libc::c_uint,
    flags: libc::c_uint,
    driver: [libc::c_char; 256],
}

const _: () = assert!(std::mem::size_of::<UsbdevfsUrb>() == 56);
const _: () = assert!(std::mem::size_of::<UsbdevfsGetDriver>() == 260);
const _: () = assert!(std::mem::size_of::<UsbdevfsIoctl>() == 16);
const _: () = assert!(std::mem::size_of::<UsbdevfsDisconnectClaim>() == 264);

/// usbip transfer_flags -> usbfs flags bit translation (SHORT_NOT_OK |
/// ZERO_PACKET | BULK_CONTINUATION | NO_INTERRUPT).
fn translate_urb_flags(transfer_flags: u32) -> u32 {
    transfer_flags & 0xC5
}

/// Mirrors glibc fd_set layout: 1024 bits in 64-bit words. The libc crate
/// keeps its fd_set fields private, so select() is called via a raw cast.
#[repr(C)]
struct FdSet {
    bits: [u64; 16],
}

impl FdSet {
    fn new() -> Self {
        Self { bits: [0; 16] }
    }
    fn set(&mut self, fd: i32) {
        let (index, bit) = ((fd / 64) as usize, (fd % 64) as u32);
        if index < self.bits.len() {
            self.bits[index] |= 1u64 << bit;
        }
    }
    fn is_set(&self, fd: i32) -> bool {
        let (index, bit) = ((fd / 64) as usize, (fd % 64) as u32);
        index < self.bits.len() && (self.bits[index] >> bit) & 1 != 0
    }
}

/// SAFETY: caller passes valid fds; `fds` entries must be open descriptors.
unsafe fn wait_readable(fds: &[i32], timeout_ms: u64) -> Vec<i32> {
    let mut set = FdSet::new();
    let mut max = -1;
    for &fd in fds {
        set.set(fd);
        max = max.max(fd);
    }
    let mut timeout = libc::timeval {
        tv_sec: (timeout_ms / 1000) as libc::time_t,
        tv_usec: ((timeout_ms % 1000) * 1000) as libc::suseconds_t,
    };
    let ready = libc::select(
        max + 1,
        &mut set as *mut FdSet as *mut libc::fd_set,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        &mut timeout,
    );
    if ready <= 0 {
        return Vec::new();
    }
    fds.iter().copied().filter(|&fd| set.is_set(fd)).collect()
}

enum ReadOutcome {
    Frame,
    Closed,
}

pub(crate) fn is_stop_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::Interrupted)
}

/// Reads exactly dest.len() bytes into the caller's buffer, polling the stop
/// flag while waiting and tolerating read timeouts without losing partial
/// data. Returns Closed only when the peer disconnects before the first
/// byte; data lands in dest on Frame.
fn read_exact_into(sock: &TcpStream, dest: &mut [u8], stop: &StopFlag) -> Result<ReadOutcome> {
    let want = dest.len();
    let mut filled = 0;
    while filled < want {
        match (&*sock).read(&mut dest[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(ReadOutcome::Closed);
                }
                bail!("隧道连接在协议帧中途关闭");
            }
            Ok(count) => filled += count,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                if stop.load(Ordering::Acquire) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "usbip serve 已停止",
                    )
                    .into());
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(ReadOutcome::Frame)
}

/// Reads exactly want bytes into a fresh buffer; None means the peer closed
/// the connection before any byte of this frame arrived.
fn read_exact_frame(sock: &TcpStream, want: usize, stop: &StopFlag) -> Result<Option<Vec<u8>>> {
    let mut data = vec![0u8; want];
    match read_exact_into(sock, &mut data, stop)? {
        ReadOutcome::Closed => Ok(None),
        ReadOutcome::Frame => Ok(Some(data)),
    }
}

/// A kernel driver that was detached (and whose interface usbfs claimed) so
/// the device could be exported. Kept so forwarding can restore it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DetachedDriver {
    interface: u32,
    driver: String,
}

/// SAFETY: fd is an open usbfs node. Returns the name of the kernel driver
/// bound to an interface, or empty when none is bound (or GETDRIVER failed).
unsafe fn bound_driver(fd: i32, interface: u32) -> String {
    let mut getdriver = UsbdevfsGetDriver {
        interface,
        driver: [0; 256],
    };
    if libc::ioctl(
        fd,
        USBDEVFS_GETDRIVER as libc::c_ulong,
        &mut getdriver as *mut _ as *mut libc::c_void,
    ) < 0
    {
        return String::new();
    }
    let name: Vec<u8> = getdriver
        .driver
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    cstr(&name)
}

/// SAFETY: fd is an open usbfs node. Claims one interface for usbfs so the
/// kernel cannot race a driver (re)bind against our URB submissions.
unsafe fn claim_interface(fd: i32, interface: u32) {
    let number = interface as libc::c_uint;
    let _ = libc::ioctl(
        fd,
        USBDEVFS_CLAIMINTERFACE as libc::c_ulong,
        &number as *const _ as *const libc::c_void,
    );
}

/// Detaches every kernel driver bound to the device and claims the
/// interfaces for usbfs. HID devices (keyboards, passkeys, fingerprint
/// readers) always have usbhid bound; without this their endpoints reject
/// foreign URBs. Each entry of the result must be restored by
/// rebind_drivers when forwarding stops.
/// SAFETY: fd is a valid open usbfs node.
unsafe fn takeover_interfaces(fd: i32, num_interfaces: u32) -> Vec<DetachedDriver> {
    let mut detached = Vec::new();
    for interface in 0..num_interfaces {
        let driver = bound_driver(fd, interface);
        if driver.is_empty() || driver == "usbfs" {
            // Nothing bound (or another usbfs process): just make sure the
            // interface is ours so a later bind cannot steal the endpoints.
            claim_interface(fd, interface);
            continue;
        }
        // Preferred: one atomic disconnect-and-claim ioctl. Falls back to
        // the USBDEVFS_IOCTL dispatcher on kernels lacking USBDEVFS_DISCONNECT_CLAIM.
        let claim = UsbdevfsDisconnectClaim {
            interface,
            flags: 0,
            driver: [0; 256],
        };
        let claimed = libc::ioctl(
            fd,
            USBDEVFS_DISCONNECT_CLAIM as libc::c_ulong,
            &claim as *const _ as *const libc::c_void,
        ) == 0;
        if !claimed {
            let mut ctl = UsbdevfsIoctl {
                ifno: interface as i32,
                ioctl_code: USBDEVFS_DISCONNECT as i32,
                data: std::ptr::null_mut(),
            };
            let released = libc::ioctl(
                fd,
                USBDEVFS_IOCTL as libc::c_ulong,
                &mut ctl as *mut _ as *mut libc::c_void,
            );
            if released < 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ENODATA) {
                    tracing::warn!(
                        interface,
                        driver = %driver,
                        error = %error,
                        "解绑 USB 接口内核驱动失败，该设备可能无法转发"
                    );
                    continue;
                }
            }
            claim_interface(fd, interface);
        }
        detached.push(DetachedDriver { interface, driver });
    }
    detached
}

/// Driver names are plain kernel identifiers; anything else must never reach
/// a sysfs bind file.
fn valid_driver_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Restores the drivers detached for forwarding by writing the interface
/// node name to each driver's sysfs bind file. Best effort: failures are
/// logged and the interface stays driverless until reprobe/reboot.
fn rebind_drivers(
    drivers_root: &str,
    busid: &str,
    configuration: u8,
    detached: &[DetachedDriver],
) -> Vec<String> {
    let mut restored = Vec::new();
    for item in detached {
        if !valid_driver_name(&item.driver) {
            continue;
        }
        let node = format!("{busid}:{configuration}.{}", item.interface);
        let bind_path = format!("{drivers_root}/{}/bind", item.driver);
        match std::fs::write(&bind_path, format!("{node}\n")) {
            Ok(()) => restored.push(format!("{node} -> {}", item.driver)),
            Err(error) => {
                tracing::warn!(%bind_path, %error, "恢复 USB 接口内核驱动失败，可在设备管理器重新插拔设备");
            }
        }
    }
    restored
}

struct PendingUrb {
    urb: *mut UsbdevfsUrb,
    buffer: *mut u8,
    /// Allocated size of buffer (setup + data for control URBs); also the
    /// size handed back to the allocator when the URB is reaped.
    buffer_length: usize,
    /// Bytes at the front of buffer that hold the setup packet, not data.
    data_offset: usize,
    direction: u32,
    discarded: bool,
}

/// SAFETY: `urb` was returned by SUBMITURB and not yet reaped.
unsafe fn discard_urb(fd: i32, urb: *mut UsbdevfsUrb) -> bool {
    libc::ioctl(
        fd,
        USBDEVFS_DISCARDURB as libc::c_ulong,
        urb as *const _ as *const libc::c_void,
    ) == 0
}

/// Serves the URB channel of one imported device until EOF, stop or error.
/// URB memory stays valid until the kernel reaps it: after shutdown every
/// pending URB is discarded and reaped, and anything unreapable is leaked
/// deliberately rather than freed while the kernel may still own it.
/// SAFETY: `fd` is an open usbfs node; `sock` is the tunnel connection.
unsafe fn urb_loop(sock: &mut TcpStream, fd: i32, stop: &StopFlag) -> Result<()> {
    let mut pending: HashMap<u32, PendingUrb> = HashMap::new();
    let mut completed: VecDeque<u32> = VecDeque::new();
    let result = urb_loop_inner(sock, fd, stop, &mut pending, &mut completed);
    // Best-effort shutdown: discard everything still in flight, then reap.
    for record in pending.values() {
        discard_urb(fd, record.urb);
    }
    for _ in 0..100 {
        if pending.is_empty() {
            break;
        }
        if wait_readable(&[fd], 50).is_empty() {
            continue;
        }
        let mut reaped: *mut UsbdevfsUrb = std::ptr::null_mut();
        if libc::ioctl(
            fd,
            USBDEVFS_REAPURBNDELAY as libc::c_ulong,
            &mut reaped as *mut _ as *mut libc::c_void,
        ) < 0
        {
            continue;
        }
        if reaped.is_null() {
            continue;
        }
        let urb = Box::from_raw(reaped);
        let seqnum = urb.usercontext as usize as u32;
        let (buffer, buffer_length) = match pending.remove(&seqnum) {
            Some(record) => (record.buffer, record.buffer_length),
            None => (urb.buffer as *mut u8, urb.buffer_length.max(1) as usize),
        };
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            buffer,
            buffer_length,
        )));
    }
    if !pending.is_empty() {
        // The kernel may still write into these; never hand them back to the
        // allocator. Leaking a few buffer-sized blocks on an aborted session is
        // safe and bounded by the pending map size.
        for (_, record) in pending.drain() {
            std::mem::forget(Box::from_raw(record.urb));
        }
    }
    result
}

/// SAFETY: `fd` is an open usbfs node; `sock` is the tunnel connection.
unsafe fn urb_loop_inner(
    sock: &mut TcpStream,
    fd: i32,
    stop: &StopFlag,
    pending: &mut HashMap<u32, PendingUrb>,
    completed: &mut VecDeque<u32>,
) -> Result<()> {
    let sock_fd = sock.as_raw_fd();
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let ready = wait_readable(&[sock_fd, fd], 250);
        if ready.contains(&sock_fd) {
            let mut header = [0u8; 48];
            if matches!(read_exact_into(sock, &mut header, stop)?, ReadOutcome::Closed) {
                return Ok(());
            }
            let (command, seqnum, _devid, direction, endpoint) = parse_header_basic(&header)?;
            if command == USBIP_CMD_UNLINK {
                let unlink_seqnum = be32(&header[20..24]);
                let status = discard(pending, completed, fd, unlink_seqnum);
                sock.write_all(&encode_ret_unlink(seqnum, status))?;
                continue;
            }
            ensure!(
                command == USBIP_CMD_SUBMIT,
                "协议错误：期望 SUBMIT 或 UNLINK 命令"
            );
            let (flags, transfer_length, _start_frame, number_of_packets, interval, setup) =
                parse_cmd_submit(&header)?;
            if number_of_packets != NON_ISO_PACKETS && number_of_packets > 0 {
                // Isochronous transfers are not supported (-EOPNOTSUPP).
                if direction == USBIP_DIR_OUT
                    && transfer_length > 0
                    && read_exact_frame(sock, transfer_length as usize, stop)?.is_none()
                {
                    return Ok(());
                }
                sock.write_all(&encode_ret_submit(
                    seqnum,
                    USBIP_EOPNOTSUPP,
                    0,
                    direction,
                    &[],
                ))?;
                continue;
            }
            // usbfs control URBs carry the 8-byte setup packet followed by
            // the optional data stage inside one buffer; usbip counts only
            // the data stage in transfer_buffer_length. Wire OUT payloads are
            // read straight into the data stage instead of being dropped.
            let data_offset: usize = if endpoint == 0 { 8 } else { 0 };
            let mut buffer =
                vec![0u8; (data_offset + transfer_length as usize).max(1)].into_boxed_slice();
            if endpoint == 0 {
                buffer[..8].copy_from_slice(&setup);
            }
            if direction == USBIP_DIR_OUT && transfer_length > 0 {
                match read_exact_into(sock, &mut buffer[data_offset..], stop)? {
                    ReadOutcome::Closed => return Ok(()),
                    ReadOutcome::Frame => {}
                }
            }
            let buffer = Box::into_raw(buffer) as *mut u8;
            let buffer_length = data_offset + transfer_length as usize;
            let urb = Box::into_raw(Box::new(UsbdevfsUrb {
                urb_type: if endpoint == 0 {
                    USBDEVFS_URB_TYPE_CONTROL
                } else if interval > 0 {
                    USBDEVFS_URB_TYPE_INTERRUPT
                } else {
                    USBDEVFS_URB_TYPE_BULK
                },
                endpoint: if direction == USBIP_DIR_IN {
                    endpoint as u8 | 0x80
                } else {
                    endpoint as u8
                },
                status: 0,
                flags: translate_urb_flags(flags),
                buffer: buffer as *mut libc::c_void,
                buffer_length: buffer_length as i32,
                actual_length: 0,
                start_frame: 0,
                number_of_packets: 0,
                error_count: 0,
                signr: 0,
                usercontext: seqnum as usize as *mut libc::c_void,
            }));
            if libc::ioctl(
                fd,
                USBDEVFS_SUBMITURB as libc::c_ulong,
                urb as *const _ as *const libc::c_void,
            ) < 0
            {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(5);
                drop(Box::from_raw(urb));
                drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    buffer,
                    buffer_length,
                )));
                sock.write_all(&encode_ret_submit(
                    seqnum,
                    -(errno as i32),
                    0,
                    direction,
                    &[],
                ))?;
                continue;
            }
            pending.insert(
                seqnum,
                PendingUrb {
                    urb,
                    buffer,
                    buffer_length,
                    data_offset,
                    direction,
                    discarded: false,
                },
            );
        }
        if ready.contains(&fd) {
            let mut reaped: *mut UsbdevfsUrb = std::ptr::null_mut();
            if libc::ioctl(
                fd,
                USBDEVFS_REAPURBNDELAY as libc::c_ulong,
                &mut reaped as *mut _ as *mut libc::c_void,
            ) < 0
            {
                let error = std::io::Error::last_os_error();
                if matches!(error.raw_os_error(), Some(11) | Some(2)) {
                    continue;
                }
                bail!("USBDEVFS_REAPURBNDELAY 失败：{error}");
            }
            if reaped.is_null() {
                continue;
            }
            let urb = Box::from_raw(reaped);
            let seqnum = urb.usercontext as usize as u32;
            let status = urb.status;
            let actual_length = urb.actual_length;
            let record = pending.remove(&seqnum);
            let (buffer, buffer_length) = match &record {
                Some(record) => (record.buffer, record.buffer_length),
                None => (urb.buffer as *mut u8, urb.buffer_length.max(1) as usize),
            };
            let mut payload: Vec<u8> = Vec::new();
            if let Some(record) = &record
                && record.direction == USBIP_DIR_IN
                && actual_length > 0
            {
                // Control URBs report a data-only actual_length; the data
                // sits behind the 8-byte setup packet in the shared buffer.
                let capacity = buffer_length.saturating_sub(record.data_offset);
                let count = (actual_length as usize).min(capacity);
                payload = std::slice::from_raw_parts(buffer.add(record.data_offset), count).to_vec();
            }
            drop(urb);
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                buffer,
                buffer_length,
            )));
            let Some(record) = record else {
                continue;
            };
            completed.push_back(seqnum);
            while completed.len() > 64 {
                completed.pop_front();
            }
            if record.discarded {
                continue; // unlinked URBs get no RET_SUBMIT
            }
            sock.write_all(&encode_ret_submit(
                seqnum,
                status,
                actual_length as u32,
                record.direction,
                &payload,
            ))?;
            if status == -104 {
                return Ok(()); // ENODEV: device gone
            }
        }
    }
}

/// SAFETY: `fd` is an open usbfs node.
unsafe fn discard(
    pending: &mut HashMap<u32, PendingUrb>,
    completed: &mut VecDeque<u32>,
    fd: i32,
    seqnum: u32,
) -> i32 {
    let Some(record) = pending.get_mut(&seqnum) else {
        return if completed.contains(&seqnum) {
            0
        } else {
            USBIP_ECONNRESET
        };
    };
    if !discard_urb(fd, record.urb) {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(2) {
            return 0; // ENOENT: already completed
        }
        return USBIP_ECONNRESET;
    }
    record.discarded = true;
    0
}

fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn handle_serve(
    mut sock: TcpStream,
    dev: &DeviceInfo,
    root: &str,
    drivers_root: &str,
    stop: &StopFlag,
) -> Result<()> {
    loop {
        let mut header = [0u8; 8];
        if matches!(read_exact_into(&sock, &mut header, stop)?, ReadOutcome::Closed) {
            return Ok(());
        }
        let (_version, code, _status) = parse_op(&header)?;
        if code == OP_REQ_DEVLIST {
            let interfaces = read_interfaces(root, dev);
            sock.write_all(&encode_rep_devlist(&into_block(dev, &interfaces))?)?;
        } else if code == OP_REQ_IMPORT {
            let busid = match read_exact_frame(&sock, 32, stop)? {
                None => return Ok(()),
                Some(busid) => cstr(&busid),
            };
            if busid != dev.busid {
                sock.write_all(&encode_rep_import_error())?;
                continue;
            }
            let interfaces = read_interfaces(root, dev);
            let node = format!("/dev/bus/usb/{:03}/{:03}", dev.busnum, dev.devnum);
            let device = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&node)
                .with_context(|| format!("无法打开 {node}（需要设备节点读写权限）"))?;
            let fd = device.as_raw_fd();
            let mut detached: Vec<DetachedDriver> = Vec::new();
            let result = (|| {
                sock.write_all(&encode_rep_import(&into_block(dev, &interfaces))?)?;
                // SAFETY: fd is a valid open usbfs node for the loop duration.
                unsafe {
                    detached = takeover_interfaces(fd, dev.num_interfaces);
                    if !detached.is_empty() {
                        tracing::info!(
                            busid = %dev.busid,
                            drivers = ?detached.iter().map(|d| d.driver.as_str()).collect::<Vec<_>>(),
                            "已解绑内核驱动用于 USB 转发，停止后自动恢复"
                        );
                    }
                    urb_loop(&mut sock, fd, stop)
                }
            })();
            // 关闭节点即释放 usbfs 的接口占用，之后才能重新绑定内核驱动。
            drop(device);
            let restored = rebind_drivers(drivers_root, &dev.busid, dev.configuration, &detached);
            if !restored.is_empty() {
                tracing::info!(busid = %dev.busid, restored = ?restored, "已恢复 USB 接口内核驱动");
            }
            return result;
        } else if code == OP_UNREQ_EXPORT {
            return Ok(());
        } else {
            bail!("未知 usbip 操作码 0x{code:04x}");
        }
    }
}

/// Exports one local USB device over the usbip protocol to 127.0.0.1:port.
/// Returns when the peer disconnects, the protocol fails, or `stop` fires.
pub(crate) fn serve(busid: &str, port: u16, stop: &StopFlag) -> Result<()> {
    serve_at("/sys/bus/usb/devices", busid, port, stop)
}

fn serve_at(root: &str, busid: &str, port: u16, stop: &StopFlag) -> Result<()> {
    let busid = validate_busid(busid)?;
    let dev = parse_device(root, &busid)
        .with_context(|| format!("无法读取设备 {busid} 的 sysfs 属性"))?;
    let sock = TcpStream::connect(("127.0.0.1", port))
        .with_context(|| format!("无法连接本机规则端口 127.0.0.1:{port}"))?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
    handle_serve(sock, &dev, root, DEFAULT_DRIVERS_ROOT, stop)
}

// ---------------------------------------------------------------------------
// Relay pairing engine (controlled side)
// ---------------------------------------------------------------------------

struct TunnelEntry {
    stream: TcpStream,
    done: Arc<AtomicBool>,
}

struct RelayInner {
    tunnel: VecDeque<TunnelEntry>,
    attach: VecDeque<TcpStream>,
    listeners: Vec<(TcpListener, bool)>, // bool: is the attach entry point
    open: Vec<TcpStream>,
}

struct RelayState {
    stopped: AtomicBool,
    inner: Mutex<RelayInner>,
    pairing_wake: Condvar,
}

pub(crate) struct RelayHandle {
    state: Arc<RelayState>,
}

impl RelayHandle {
    /// Offers an already-established tunnel byte stream for pairing with one
    /// usbip attach/list connection. The returned flag is set once the pair
    /// has finished (either side disconnected or the relay stopped).
    pub(crate) fn offer_tunnel(&self, stream: TcpStream) -> Result<Arc<AtomicBool>> {
        let done = Arc::new(AtomicBool::new(false));
        {
            let mut inner = super::lock(&self.state.inner);
            if self.state.stopped.load(Ordering::Acquire) {
                bail!("USB relay 已停止");
            }
            if let Ok(clone) = stream.try_clone() {
                inner.open.push(clone);
            }
            inner.tunnel.push_back(TunnelEntry {
                stream,
                done: Arc::clone(&done),
            });
        }
        self.state.pairing_wake.notify_all();
        Ok(done)
    }

    /// Standalone entry points keep the relay stoppable from outside; the
    /// built-in host integration releases the relay by refcount instead.
    #[allow(dead_code)]
    pub(crate) fn stop(&self) {
        self.state.stop();
    }
}

impl RelayState {
    fn stop(&self) {
        {
            let mut inner = super::lock(&self.inner);
            if self.stopped.swap(true, Ordering::AcqRel) {
                return;
            }
            // Listener clones are held by accept workers; nonblocking accept
            // observes stopped within its short poll interval.
            inner.listeners.clear();
            for stream in inner.open.drain(..) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
        self.pairing_wake.notify_all();
    }
}

fn socket_is_idle(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn pump(
    state: Arc<RelayState>,
    source: TcpStream,
    sink: TcpStream,
    dones: Vec<Arc<AtomicBool>>,
) {
    let _ = source.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = sink.set_nodelay(true);
    let mut buffer = vec![0u8; 65_536];
    loop {
        if state.stopped.load(Ordering::Acquire) {
            break;
        }
        match (&source).read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if (&sink).write_all(&buffer[..count]).is_err() {
                    break;
                }
            }
            Err(error) if socket_is_idle(&error) => continue,
            Err(_) => break,
        }
    }
    let _ = source.shutdown(std::net::Shutdown::Both);
    let _ = sink.shutdown(std::net::Shutdown::Both);
    for done in dones {
        done.store(true, Ordering::Release);
    }
}

fn accept_loop(state: Arc<RelayState>, attach: bool) {
    loop {
        if state.stopped.load(Ordering::Acquire) {
            return;
        }
        let accepted = {
            let listener = {
                let inner = super::lock(&state.inner);
                let Some((listener, _)) = inner.listeners.iter().find(|(_, role)| *role == attach)
                else {
                    return;
                };
                match listener.try_clone() {
                    Ok(listener) => listener,
                    Err(_) => return,
                }
            };
            listener.accept().map(|(stream, _)| stream).ok()
        };
        match accepted {
            Some(stream) => {
                {
                    let mut inner = super::lock(&state.inner);
                    if state.stopped.load(Ordering::Acquire) {
                        return;
                    }
                    if let Ok(clone) = stream.try_clone() {
                        inner.open.push(clone);
                    }
                    if attach {
                        inner.attach.push_back(stream);
                    } else {
                        inner.tunnel.push_back(TunnelEntry {
                            stream,
                            done: Arc::new(AtomicBool::new(false)),
                        });
                    }
                }
                state.pairing_wake.notify_all();
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn pairing_loop(state: Arc<RelayState>) {
    let mut inner = super::lock(&state.inner);
    loop {
        let (guard, _) = state
            .pairing_wake
            .wait_timeout(inner, Duration::from_millis(200))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner = guard;
        if state.stopped.load(Ordering::Acquire) {
            break;
        }
        while !inner.tunnel.is_empty() && !inner.attach.is_empty() {
            let tunnel = inner.tunnel.pop_front().expect("queue is non-empty");
            let attach = inner.attach.pop_front().expect("queue is non-empty");
            let tunnel_fd = tunnel.stream.as_raw_fd();
            let attach_fd = attach.as_raw_fd();
            inner
                .open
                .retain(|stream| stream.as_raw_fd() != tunnel_fd && stream.as_raw_fd() != attach_fd);
            let attach_copy = attach
                .try_clone()
                .expect("tunnel and attach sockets are live at pairing time");
            let tunnel_copy = tunnel
                .stream
                .try_clone()
                .expect("tunnel and attach sockets are live at pairing time");
            let attach_done = Arc::new(AtomicBool::new(false));
            let attach_done_t = Arc::clone(&attach_done);
            let tunnel_done = Arc::clone(&tunnel.done);
            let tunnel_done_t = Arc::clone(&tunnel_done);
            let state_for_tunnel = Arc::clone(&state);
            let state_for_attach = Arc::clone(&state);
            let tunnel_stream = tunnel.stream;
            std::thread::spawn(move || {
                pump(
                    state_for_tunnel,
                    tunnel_stream,
                    attach_copy,
                    vec![tunnel_done_t, attach_done_t],
                )
            });
            std::thread::spawn(move || {
                pump(state_for_attach, attach, tunnel_copy, vec![tunnel_done, attach_done])
            });
        }
    }
    // Stopped: release everything still queued so nobody waits forever.
    for entry in inner.tunnel.drain(..) {
        entry.done.store(true, Ordering::Release);
        let _ = entry.stream.shutdown(std::net::Shutdown::Both);
    }
    inner.attach.clear();
}

fn relay_start(tunnel_port: Option<u16>, attach_port: u16) -> Result<RelayHandle> {
    let mut listeners = Vec::new();
    for (port, attach) in tunnel_port
        .map(|port| (port, false))
        .into_iter()
        .chain([(attach_port, true)])
    {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .with_context(|| format!("无法监听 127.0.0.1:{port}"))?;
        let _ = listener.set_nonblocking(true);
        listeners.push((listener, attach));
    }
    let state = Arc::new(RelayState {
        stopped: AtomicBool::new(false),
        inner: Mutex::new(RelayInner {
            tunnel: VecDeque::new(),
            attach: VecDeque::new(),
            listeners,
            open: Vec::new(),
        }),
        pairing_wake: Condvar::new(),
    });
    std::thread::spawn({
        let state = Arc::clone(&state);
        move || pairing_loop(state)
    });
    std::thread::spawn({
        let state = Arc::clone(&state);
        move || accept_loop(state, false)
    });
    std::thread::spawn({
        let state = Arc::clone(&state);
        move || accept_loop(state, true)
    });
    Ok(RelayHandle { state })
}

/// Standalone relay entry point: listen 127.0.0.1:tunnel_port and
/// 127.0.0.1:attach_port, pairing the first arrival of each side, then keep
/// pairing until stopped.
/// Standalone entry point kept for parity with the previous Python tool and
/// exercised by tests; the built-in integration pairs tunnels directly.
#[allow(dead_code)]
pub(crate) fn relay_listen(tunnel_port: u16, attach_port: u16) -> Result<RelayHandle> {
    relay_start(Some(tunnel_port), attach_port)
}

struct SharedRelay {
    state: Arc<RelayState>,
    refs: u64,
}

fn shared_relay() -> &'static Mutex<Option<SharedRelay>> {
    static RELAY: std::sync::OnceLock<Mutex<Option<SharedRelay>>> = std::sync::OnceLock::new();
    RELAY.get_or_init(Mutex::default)
}

/// Lazily starts (or reuses) the built-in relay listening on 127.0.0.1:3240.
/// Tunnels arrive via `offer_tunnel`; no tunnel port is bound here. Returns
/// None when the attach entry point cannot be bound (e.g. port in use).
pub(crate) fn acquire_relay() -> Option<RelayHandle> {
    let mut slot = super::lock(&shared_relay());
    if let Some(shared) = slot.as_mut()
        && !shared.state.stopped.load(Ordering::Acquire)
    {
        shared.refs += 1;
        return Some(RelayHandle {
            state: Arc::clone(&shared.state),
        });
    }
    match relay_start(None, DEFAULT_ATTACH_PORT) {
        Ok(handle) => {
            *slot = Some(SharedRelay {
                state: Arc::clone(&handle.state),
                refs: 1,
            });
            Some(handle)
        }
        Err(error) => {
            tracing::warn!(error = %error, "USB relay 监听 127.0.0.1:{DEFAULT_ATTACH_PORT} 失败");
            None
        }
    }
}

pub(crate) fn release_relay() {
    let mut slot = super::lock(&shared_relay());
    if let Some(shared) = slot.as_mut() {
        shared.refs = shared.refs.saturating_sub(1);
        if shared.refs == 0 {
            shared.state.stop();
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn sample_device() -> DeviceBlock {
        DeviceBlock {
            path: "/sys/devices/platform/usb/1-2".into(),
            busid: "1-2".into(),
            busnum: 1,
            devnum: 7,
            speed: 3,
            id_vendor: 0x1234,
            id_product: 0x5678,
            bcd_device: 0x0100,
            class: 0,
            subclass: 0,
            protocol: 0,
            configuration: 1,
            num_configurations: 1,
            interfaces: vec![(0x08, 0x06, 0x50), (0x03, 0x01, 0x01)],
        }
    }

    #[test]
    fn device_block_roundtrip() {
        let device = sample_device();
        let encoded = encode_device_block(&device).unwrap();
        assert_eq!(encoded.len(), DEVICE_BLOCK_FIXED + 8);
        let (parsed, consumed) = parse_device_block(&encoded, 0).unwrap();
        assert_eq!(consumed, encoded.len());
        assert_eq!(parsed, device);
    }

    #[test]
    fn op_header_roundtrip_rejects_unknown_versions() {
        let mut header = Vec::new();
        encode_op(&mut header, OP_REQ_DEVLIST, 0);
        assert_eq!(header, vec![0x01, 0x11, 0x80, 0x05, 0, 0, 0, 0]);
        assert_eq!(parse_op(&header).unwrap().1, OP_REQ_DEVLIST);
        header[1] = 0x10;
        assert!(parse_op(&header).is_err());
    }

    #[test]
    fn devlist_and_import_replies_are_wellformed() {
        let device = sample_device();
        let devlist = encode_rep_devlist(&device).unwrap();
        assert_eq!(devlist.len(), 8 + 4 + DEVICE_BLOCK_FIXED + 8);
        assert_eq!(be16(&devlist[2..4]), OP_REP_DEVLIST);
        assert_eq!(be32(&devlist[8..12]), 1);
        let (parsed, _) = parse_device_block(&devlist[12..], 0).unwrap();
        assert_eq!(parsed.busid, "1-2");

        let import = encode_rep_import(&device).unwrap();
        assert_eq!(be16(&import[2..4]), OP_REP_IMPORT);
        assert_eq!(be32(&import[4..8]), 0);
        assert_eq!(import.len(), 8 + DEVICE_BLOCK_FIXED + 8);

        let failure = encode_rep_import_error();
        assert_eq!(be32(&failure[4..8]), 1);
    }

    #[test]
    fn urb_frames_roundtrip() {
        let frame = encode_cmd_submit(
            7,
            0,
            USBIP_DIR_IN,
            0x81,
            0x04,
            512,
            0,
            NON_ISO_PACKETS,
            10,
            &[0u8; 8],
        );
        assert_eq!(frame.len(), 48);
        let (command, seqnum, devid, direction, endpoint) = parse_header_basic(&frame).unwrap();
        assert_eq!((command, seqnum, devid, direction, endpoint), (1, 7, 0, 1, 0x81));
        let (flags, length, _frame, packets, interval, _setup) = parse_cmd_submit(&frame).unwrap();
        assert_eq!((flags, length, packets, interval), (0x04, 512, NON_ISO_PACKETS, 10));

        let reply = encode_ret_submit(7, -5, 3, USBIP_DIR_IN, b"abc");
        assert_eq!(reply.len(), 48 + 3);
        assert_eq!(be32(&reply[0..4]), USBIP_RET_SUBMIT);
        assert_eq!(be32(&reply[4..8]), 7);
        assert_eq!(be32(&reply[20..24]), (-5i32) as u32);
        assert_eq!(be32(&reply[24..28]), 3);
        assert_eq!(be32(&reply[32..36]), NON_ISO_PACKETS);
        assert_eq!(&reply[48..], b"abc");

        let unlink = encode_ret_unlink(9, 0);
        assert_eq!(unlink.len(), 48);
        assert_eq!(be32(&unlink[0..4]), USBIP_RET_UNLINK);
        assert_eq!(be32(&unlink[4..8]), 9);
        assert_eq!(be32(&unlink[20..24]), 0);
    }

    #[test]
    fn urb_flags_translate_like_the_kernel_subset() {
        assert_eq!(translate_urb_flags(0xFFFF_FFFF), 0xC5);
        assert_eq!(translate_urb_flags(0x0000_0004), 0x04);
        assert_eq!(translate_urb_flags(0x0000_0041), 0x41);
        assert_eq!(translate_urb_flags(0x0000_003A), 0x00);
    }

    /// The ioctl numbers are pinned against the values the kernel macros
    /// produce, so a struct size regression cannot silently corrupt requests.
    #[test]
    fn usbfs_ioctl_numbers_match_the_kernel_macros() {
        // _IOWR('U', 18, struct usbdevfs_ioctl) with sizeof == 16
        assert_eq!(USBDEVFS_IOCTL, 0xC010_5512);
        // _IOR('U', 15, unsigned int)
        assert_eq!(USBDEVFS_CLAIMINTERFACE, 0x8004_550F);
        // _IOR('U', 27, struct usbdevfs_disconnect_claim) with sizeof == 264
        assert_eq!(USBDEVFS_DISCONNECT_CLAIM, 0x8108_551B);
        // _IOW('U', 8, struct usbdevfs_getdriver) with sizeof == 260
        assert_eq!(USBDEVFS_GETDRIVER, 0x4104_5508);
        // _IO('U', 22)
        assert_eq!(USBDEVFS_DISCONNECT, 0x0000_5516);
    }

    /// Control URBs must present usbfs one buffer of setup(8)+data; bulk and
    /// interrupt URBs carry data only.
    #[test]
    fn control_urb_buffers_reserve_the_setup_packet() {
        let layout = |endpoint: u32, transfer_length: u32| {
            let data_offset: usize = if endpoint == 0 { 8 } else { 0 };
            (
                data_offset,
                data_offset + transfer_length as usize,
                (data_offset + transfer_length as usize).max(1),
            )
        };
        // HID GET_REPORT: setup + 64-byte IN data stage.
        let (offset, urb_len, alloc) = layout(0, 64);
        assert_eq!((offset, urb_len, alloc), (8, 72, 72));
        // Zero-length control (SET_REPORT with no data stage) still gets a
        // full setup packet; the kernel rejects buffers shorter than 8.
        assert_eq!(layout(0, 0), (8, 8, 8));
        // Bulk OUT keeps the plain data-only layout.
        assert_eq!(layout(0x01, 512), (0, 512, 512));
        assert_eq!(layout(0x81, 0), (0, 0, 1));
    }

    /// IN payloads start after the setup packet; oversized actual_length is
    /// clamped to the data-stage capacity.
    #[test]
    fn in_payload_extracts_behind_the_setup_packet() {
        let extract = |buffer: &[u8], data_offset: usize, actual_length: i32| -> Vec<u8> {
            let capacity = buffer.len().saturating_sub(data_offset);
            let count = (actual_length as usize).min(capacity);
            buffer[data_offset..data_offset + count].to_vec()
        };
        let mut control = vec![0xEEu8; 8];
        control.extend_from_slice(b"abc");
        assert_eq!(extract(&control, 8, 3), b"abc");
        assert_eq!(extract(&control, 8, 100), vec![b'a', b'b', b'c']);
        assert_eq!(extract(&control, 8, 0), Vec::<u8>::new());
        let bulk = vec![0x5Au8; 16];
        assert_eq!(extract(&bulk, 0, 16), vec![0x5A; 16]);
    }

    #[test]
    fn rebind_writes_interface_names_and_rejects_bad_names() {
        let root = std::env::temp_dir().join(format!("openuuyc-rebind-{}", std::process::id()));
        let drivers_root = root.join("drivers");
        std::fs::create_dir_all(drivers_root.join("usbhid")).unwrap();
        std::fs::create_dir_all(drivers_root.join("uvcvideo")).unwrap();
        let detached = vec![
            DetachedDriver { interface: 0, driver: "usbhid".into() },
            DetachedDriver { interface: 1, driver: "uvcvideo".into() },
            DetachedDriver { interface: 2, driver: "../evil".into() },
            DetachedDriver { interface: 3, driver: String::new() },
        ];
        let restored = rebind_drivers(
            drivers_root.to_string_lossy().as_ref(),
            "1-2",
            1,
            &detached,
        );
        assert_eq!(
            restored,
            vec!["1-2:1.0 -> usbhid".to_string(), "1-2:1.1 -> uvcvideo".to_string()]
        );
        let bind = std::fs::read_to_string(drivers_root.join("usbhid").join("bind")).unwrap();
        assert_eq!(bind, "1-2:1.0\n");
        let bind = std::fs::read_to_string(drivers_root.join("uvcvideo").join("bind")).unwrap();
        assert_eq!(bind, "1-2:1.1\n");
        // The malicious name must never become a path outside the driver dir.
        assert!(!drivers_root.parent().unwrap().join("evil").exists());
        assert!(std::fs::read_dir(&drivers_root).unwrap().count() <= 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn driver_names_validate_like_kernel_identifiers() {
        for good in ["usbhid", "fingerprint", "uvcvideo", "rts51x_usb", "cdc-acm"] {
            assert!(valid_driver_name(good), "{good} should be accepted");
        }
        for bad in ["", "../evil", "usb hid", "hid\n", "a".repeat(65).as_str(), "hid/"] {
            assert!(!valid_driver_name(bad), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn busid_validation_rejects_paths_and_garbage() {
        assert_eq!(validate_busid("1-2").unwrap(), "1-2");
        assert_eq!(validate_busid("2-1.3").unwrap(), "2-1.3");
        for bad in ["", "1", "1-2/3", "../1-2", "1:2", "a-b", "1-2..3", "-2"] {
            assert!(validate_busid(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn devlist_serving_over_a_real_loopback_pair() {
        let root = std::env::temp_dir().join(format!("openuuyc-usbip-{}", std::process::id()));
        let node = root.join("1-2");
        std::fs::create_dir_all(&node).unwrap();
        std::fs::write(node.join("busnum"), b"1\n").unwrap();
        std::fs::write(node.join("devnum"), b"7\n").unwrap();
        std::fs::write(node.join("speed"), b"480\n").unwrap();
        std::fs::write(node.join("idVendor"), b"1234\n").unwrap();
        std::fs::write(node.join("idProduct"), b"5678\n").unwrap();
        std::fs::write(node.join("bDeviceClass"), b"00\n").unwrap();
        std::fs::write(node.join("bDeviceSubClass"), b"00\n").unwrap();
        std::fs::write(node.join("bDeviceProtocol"), b"00\n").unwrap();
        std::fs::write(node.join("bConfigurationValue"), b"1\n").unwrap();
        std::fs::write(node.join("bNumInterfaces"), b"1\n").unwrap();
        let iface = root.join("1-2:1.0");
        std::fs::create_dir_all(&iface).unwrap();
        std::fs::write(iface.join("bInterfaceClass"), b"08\n").unwrap();
        std::fs::write(iface.join("bInterfaceSubClass"), b"06\n").unwrap();
        std::fs::write(iface.join("bInterfaceProtocol"), b"50\n").unwrap();

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop: StopFlag = Arc::default();
        let root_string = root.to_string_lossy().into_owned();
        let drivers_root = root.join("drivers");
        std::fs::create_dir_all(&drivers_root).unwrap();
        let drivers_string = drivers_root.to_string_lossy().into_owned();
        let server = std::thread::spawn(move || {
            let dev = parse_device(&root_string, "1-2").unwrap();
            let (stream, _) = listener.accept().unwrap();
            handle_serve(stream, &dev, &root_string, &drivers_string, &stop)
        });
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();

        let mut request = Vec::new();
        encode_op(&mut request, OP_REQ_DEVLIST, 0);
        client.write_all(&request).unwrap();
        let mut reply = vec![0u8; 8 + 4 + DEVICE_BLOCK_FIXED + 4];
        std::io::Read::read_exact(&mut client, &mut reply).unwrap();
        assert_eq!(be16(&reply[2..4]), OP_REP_DEVLIST);
        let (block, _) = parse_device_block(&reply[12..], 0).unwrap();
        assert_eq!(block.busid, "1-2");
        assert_eq!(block.devnum, 7);
        assert_eq!(block.speed, 3);
        assert_eq!(block.id_vendor, 0x1234);
        assert_eq!(block.interfaces, vec![(0x08, 0x06, 0x50)]);

        // Wrong busid import must yield a status=1 failure reply.
        let mut request = Vec::new();
        encode_op(&mut request, OP_REQ_IMPORT, 0);
        client.write_all(&request).unwrap();
        client.write_all(&[0u8; 32]).unwrap();
        let mut reply = [0u8; 8];
        std::io::Read::read_exact(&mut client, &mut reply).unwrap();
        assert_eq!(be16(&reply[2..4]), OP_REP_IMPORT);
        assert_eq!(be32(&reply[4..8]), 1);

        // UNREQ_EXPORT ends the session cleanly.
        let mut request = Vec::new();
        encode_op(&mut request, OP_UNREQ_EXPORT, 0);
        client.write_all(&request).unwrap();
        drop(client);
        assert!(server.join().unwrap().is_ok());
    }

    #[test]
    fn relay_pairs_two_loopback_clients_bidirectionally() {
        let reserve = || {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            port
        };
        let (tunnel_port, attach_port) = loop {
            let tunnel = reserve();
            let attach = reserve();
            if tunnel != attach {
                break (tunnel, attach);
            }
        };
        let relay = relay_listen(tunnel_port, attach_port).unwrap();

        let mut tunnel_client = loop {
            match TcpStream::connect(("127.0.0.1", tunnel_port)) {
                Ok(stream) => break stream,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let mut attach_client = loop {
            match TcpStream::connect(("127.0.0.1", attach_port)) {
                Ok(stream) => break stream,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        std::thread::sleep(Duration::from_millis(200));

        tunnel_client.write_all(b"ping").unwrap();
        let mut buffer = [0u8; 4];
        std::io::Read::read_exact(&mut attach_client, &mut buffer).unwrap();
        assert_eq!(&buffer, b"ping");
        attach_client.write_all(b"pong").unwrap();
        std::io::Read::read_exact(&mut tunnel_client, &mut buffer).unwrap();
        assert_eq!(&buffer, b"pong");

        // Closing one side must close the other.
        drop(tunnel_client);
        std::thread::sleep(Duration::from_millis(500));
        let mut leftover = [0u8; 4];
        let drained = match attach_client.read(&mut leftover) {
            Ok(0) => true,
            Ok(_) => false,
            Err(_) => true,
        };
        assert!(drained, "closing one side must close the other");

        relay.stop();
        // offer_tunnel after stop must fail instead of pairing silently.
        let holder = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stream = TcpStream::connect(holder.local_addr().unwrap()).unwrap();
        assert!(relay.offer_tunnel(stream).is_err());
        drop(holder);
    }
}

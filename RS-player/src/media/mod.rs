//! Media backend: demuxing, decoding, hardware acceleration and the playback
//! engine thread.
//!
//! # Why the `sys` crate instead of a high-level wrapper
//!
//! Hardware decoding needs three things that high-level safe wrappers do not
//! expose: setting `AVCodecContext.hw_device_ctx` *before* the codec opens,
//! installing a `get_format` callback, and transferring hardware frames back to
//! system memory. Doing that on top of `ffmpeg-sys-next` (the official bindings
//! used by `ffmpeg-next`) keeps one code path and makes the unsafe surface
//! small and local: every `unsafe` block in this module is a thin call into
//! libav*, with pointers owned by the structs below and released in `Drop`.
//!
//! Threading: exactly one decoding thread owns the demuxer and both decoders.
//! The UI thread only sends commands and receives frames through channels.

mod backend;
mod dav1d;
mod decoder;
mod demuxer;
mod engine;
mod hwaccel;

pub use backend::{
    BackendId, BackendKind, DecodedFrame, EncodedPacket, FrameData, VideoDecodeBackend, VideoPath,
};
pub use decoder::{AudioDecoder, DecoderChoice};
pub use demuxer::Demuxer;
pub use engine::{
    set_hw_preference, spawn, Command, EngineConfig, Event, PlayerHandle, PlayerState, Shared,
};

/// Hardware backends compiled into the linked FFmpeg (driver availability is a
/// runtime question answered by the decoder itself).
#[expect(dead_code, reason = "hardware backend listing kept for diagnostics UI")]
pub fn hardware_backends() -> Vec<String> {
    hwaccel::available_types()
        .into_iter()
        .filter_map(|(ty, name)| match ty {
            sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI => Some(name),
            // libav calls the device type CUDA; decoding is done by NVDEC.
            sys::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA => Some("nvdec".to_string()),
            sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN => Some(name),
            _ => None,
        })
        .collect()
}

use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use ffmpeg_sys_next as sys;

/// Everything the UI shows about a freshly opened file.
#[derive(Debug, Clone, Default)]
pub struct MediaInfo {
    pub path: String,
    pub title: String,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_channels: u32,
    pub audio_rate: u32,
    /// True when the container had a usable video stream.
    pub has_video: bool,
    pub has_audio: bool,
}

/// Version string of the FFmpeg build we are linked against.
pub fn ffmpeg_version_string() -> String {
    // SAFETY: `av_version_info` returns a pointer to a NUL-terminated static
    // string owned by libav for the process lifetime; it is never freed here.
    unsafe {
        let p = sys::av_version_info();
        if p.is_null() {
            return "unknown".to_string();
        }
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Turn a negative libav return code into a readable message.
pub fn av_error(code: i32) -> String {
    let mut buf = [0i8; 512];
    // SAFETY: `buf` is a 512-byte stack array valid for writes; `av_strerror`
    // writes at most `buf.len()` bytes and always NUL-terminates.
    unsafe {
        sys::av_strerror(code, buf.as_mut_ptr(), buf.len());
    }
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).to_string()
}

/// Result alias used by the media layer.
pub type MediaResult<T> = Result<T, String>;

/// Constants that are C macros in FFmpeg headers.
///
/// `bindgen` does not always emit macros such as `AVERROR_EOF` or
/// `FF_THREAD_FRAME`, so they are defined here with their documented values.
/// Keeping them in one place makes version differences easy to audit.
pub(crate) mod consts {
    /// `AVERROR_EOF` = `FFERRTAG('E','O','F',0)`.
    pub const AVERROR_EOF: i32 = -541_478_725;
    /// `AV_NOPTS_VALUE` = `0x8000000000000000` as i64.
    pub const AV_NOPTS_VALUE: i64 = i64::MIN;
    pub const FF_THREAD_FRAME: i32 = 1;
    pub const FF_THREAD_SLICE: i32 = 2;
    pub const SWS_BILINEAR: i32 = 2;
    pub const AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX: i32 = 0x01;
    /// `AV_PKT_FLAG_KEY` from libavcodec/packet.h.
    pub const AV_PKT_FLAG_KEY: i32 = 0x0001;
}

#[inline]
pub(crate) fn check(code: i32) -> MediaResult<()> {
    if code < 0 {
        Err(av_error(code))
    } else {
        Ok(())
    }
}

/// Convert a raw `int` taken from an `AVFrame`/`AVCodecParameters` field into the
/// typed enum the bindings expect.
///
/// `bindgen` emits real Rust enums for `AVPixelFormat`/`AVSampleFormat` in
/// recent FFmpeg headers, while the struct fields are still plain `int`. The
/// values always originate from libav itself, so they are valid discriminants —
/// the conversion exists only to satisfy the type system.
#[inline]
pub(crate) fn pix_fmt(v: i32) -> sys::AVPixelFormat {
    // SAFETY: libav only ever puts valid AVPixelFormat values in these fields.
    unsafe { std::mem::transmute::<i32, sys::AVPixelFormat>(v) }
}

#[inline]
pub(crate) fn sample_fmt(v: i32) -> sys::AVSampleFormat {
    // SAFETY: as above, for AVSampleFormat.
    unsafe { std::mem::transmute::<i32, sys::AVSampleFormat>(v) }
}

/// `1/den`-style rational to f64.
/// Display rotation encoded in a stream's display matrix, snapped to
/// 0/90/180/270 degrees clockwise. Returns 0 when there is no matrix.
pub(crate) fn display_rotation_degrees(par: *const sys::AVCodecParameters) -> i32 {
    if par.is_null() {
        return 0;
    }
    // SAFETY: `par` is a live codec-parameters pointer; `coded_side_data`
    // points to `nb_coded_side_data` entries owned by it, and a display matrix
    // entry is 9 `i32`s as `av_display_rotation_get` requires.
    let angle = unsafe {
        let n = (*par).nb_coded_side_data.max(0) as usize;
        let data = (*par).coded_side_data;
        let mut angle = None;
        if !data.is_null() {
            for i in 0..n {
                let entry = &*data.add(i);
                if entry.type_ == sys::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX
                    && entry.size >= 9 * std::mem::size_of::<i32>()
                {
                    angle = Some(sys::av_display_rotation_get(entry.data as *const i32));
                    break;
                }
            }
        }
        angle
    };
    let Some(angle) = angle.filter(|a| a.is_finite()) else {
        return 0;
    };
    // FFmpeg's autorotate uses theta = -angle, normalised to [0, 360).
    let mut theta = -angle.round();
    theta -= 360.0 * (theta / 360.0 + 0.9 / 360.0).floor();
    match (theta / 90.0).round() as i64 & 3 {
        1 => 90,
        2 => 180,
        3 => 270,
        _ => 0,
    }
}

#[inline]
pub(crate) fn rational_to_f64(r: sys::AVRational) -> f64 {
    if r.den == 0 {
        0.0
    } else {
        r.num as f64 / r.den as f64
    }
}

/// A small lock-free recycling pool for RGBA frame buffers.
///
/// Each decoded frame needs `w*h*4` bytes. Allocating ~8 MB per 1080p frame at
/// 30 fps would churn the allocator and cause visible jitter on weak machines,
/// so buffers travel decoder -> UI -> back here through an atomic stack
/// (single consumer on the decode thread, releases from the UI/decode
/// threads), with no mutex on the per-frame path.
struct FrameNode {
    buf: Vec<u8>,
    next: *mut FrameNode,
}

// SAFETY: a FrameNode is only reachable through the pool's atomic stack and
// is exclusively owned by whichever thread popped it; Vec<u8> is Send + Sync.
unsafe impl Send for FrameNode {}
// SAFETY: sharing &FrameNode only exposes the immutable Vec and raw link;
// mutation goes through the atomic head swap with exclusive ownership.
unsafe impl Sync for FrameNode {}

pub struct FramePool {
    head: AtomicPtr<FrameNode>,
    /// Approximate number of buffers in the pool (bounded by `cap`).
    count: AtomicUsize,
    /// Upper bound so a stalled consumer cannot balloon memory usage.
    cap: usize,
}

impl Default for FramePool {
    fn default() -> Self {
        Self::new(8)
    }
}

impl FramePool {
    pub fn new(cap: usize) -> Self {
        Self {
            head: AtomicPtr::new(std::ptr::null_mut()),
            count: AtomicUsize::new(0),
            cap,
        }
    }

    /// Get a buffer of exactly `len` bytes (contents undefined).
    ///
    /// Buffers that are too small for `len` are returned to the pool instead
    /// of being dropped, so switching resolution does not leak capacity.
    pub fn acquire(&self, len: usize) -> Vec<u8> {
        let mut rejected: Vec<Vec<u8>> = Vec::new();
        let attempts = self.cap.max(1) * 2;
        for _ in 0..attempts {
            let head = self.head.load(Ordering::Acquire);
            if head.is_null() {
                break;
            }
            // SAFETY: `head` was published by `release` and has not been popped;
            // reading its `next` field only reads a live node.
            let next = unsafe { (*head).next };
            // SAFETY: head is a node currently owned by the pool; a successful
            // CAS transfers exclusive ownership of that node to this thread.
            if self
                .head
                .compare_exchange(head, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                self.count.fetch_sub(1, Ordering::Relaxed);
                // SAFETY: we won the CAS, so no other thread can reference head.
                let node = unsafe { Box::from_raw(head) };
                let FrameNode { mut buf, .. } = *node;
                if buf.capacity() >= len {
                    buf.resize(len, 0);
                    for b in rejected {
                        self.release(b);
                    }
                    return buf;
                }
                rejected.push(buf);
            }
        }
        for b in rejected {
            self.release(b);
        }
        vec![0u8; len]
    }

    /// Hand a buffer back for reuse.
    pub fn release(&self, buf: Vec<u8>) {
        let mut cur = self.count.load(Ordering::Relaxed);
        loop {
            if cur >= self.cap {
                return;
            }
            match self.count.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(seen) => cur = seen,
            }
        }
        let node = Box::into_raw(Box::new(FrameNode {
            buf,
            next: std::ptr::null_mut(),
        }));
        let mut head = self.head.load(Ordering::Relaxed);
        loop {
            // SAFETY: `node` is uniquely owned by this thread until the CAS
            // succeeds, so writing its link field cannot race.
            unsafe { (*node).next = head };
            // SAFETY: publishing `node` with Release makes its initialised
            // fields visible to the thread that later pops it with Acquire.
            match self.head.compare_exchange_weak(
                head,
                node,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(seen) => head = seen,
            }
        }
    }
}

impl Drop for FramePool {
    fn drop(&mut self) {
        let mut head = self.head.load(Ordering::Relaxed);
        while !head.is_null() {
            // SAFETY: `&mut self` guarantees no concurrent access; each node was
            // allocated with Box::into_raw and is reclaimed exactly once.
            let node = unsafe { Box::from_raw(head) };
            head = node.next;
        }
        self.head.store(std::ptr::null_mut(), Ordering::Relaxed);
    }
}

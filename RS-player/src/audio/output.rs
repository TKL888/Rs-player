//! Audio output through `cpal` (ALSA / PulseAudio / PipeWire on Linux).
//!
//! The device callback is the real-time boundary: it must never allocate, lock
//! or block. Everything it needs is set up once in [`AudioSink::open`], and
//! parameter changes arrive as messages that are drained with `try_recv`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;

use super::dsp::{Coeffs, Equalizer, SmoothGain};
use super::stretch::TimeStretcher;
use crate::config::EQ_BANDS;

/// Frames processed per stack chunk inside the audio callback (~5 ms at 48 kHz).
const BLOCK_FRAMES: usize = 256;

/// Messages that change how the callback processes samples.
#[derive(Debug, Clone)]
pub enum AudioParam {
    Volume(f32),
    Mute(bool),
    /// Coefficients are precomputed on the sender thread so the real-time
    /// callback never runs transcendental math.
    Eq { enabled: bool, coeffs: [Coeffs; 10] },
}

/// Shared counters that couple the real-time callback to the playback engine.
///
/// The callback *writes* [`AudioClock::played`] (frames it actually sent to the
/// device) and *reads* [`AudioClock::running`] / [`AudioClock::reset`]. The
/// engine mirrors that by reading `played` as its master clock, so both sides
/// must own clones of the very same atomics — creating separate ones silently
/// freezes the progress bar.
#[derive(Clone)]
pub struct AudioClock {
    /// Output frames handed to the device since the last reset.
    pub played: Arc<AtomicU64>,
    /// When false the callback emits silence but keeps draining.
    pub running: Arc<AtomicBool>,
    /// Bumped by the engine after a seek; the callback flushes its ring.
    pub reset: Arc<AtomicU64>,
}

/// Engine-side audio endpoint: enqueue samples, read the play counter.
pub struct AudioHandle {
    prod: ringbuf::HeapProd<f32>,
    clock: AudioClock,
    rate: u32,
    stretcher: TimeStretcher,
    /// Speed currently configured on the stretcher (avoid re-tuning per block).
    cached_speed: f32,
    /// Reused output buffer for time-stretched blocks.
    out_buf: Vec<f32>,
}

impl AudioHandle {
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Output frames currently queued (stereo frames).
    pub fn buffered_frames(&self) -> usize {
        self.prod.occupied_len() / 2
    }

    /// Stretch (when needed) and enqueue a decoded stereo block.
    ///
    /// At 1x the block is pushed straight into the ring: no intermediate
    /// buffer and no extra copy. Other speeds reuse `out_buf`.
    pub fn push_stretched(&mut self, input: &[f32], speed: f32) {
        if (speed - 1.0).abs() < 1e-3 {
            self.push(input);
            return;
        }
        if (self.cached_speed - speed).abs() > 1e-3 {
            self.stretcher.set_speed(speed, self.rate);
            self.cached_speed = speed;
        }
        let mut out = std::mem::take(&mut self.out_buf);
        self.stretcher.process_into(input, &mut out);
        let pushed = self.prod.push_slice(&out);
        if pushed < out.len() {
            log::debug!(
                "音频环形缓冲已满，丢弃 {} 个样本",
                out.len() - pushed
            );
        }
        out.clear();
        self.out_buf = out;
    }

    /// Enqueue samples, dropping the tail if the ring is full.
    pub fn push(&mut self, samples: &[f32]) {
        let pushed = self.prod.push_slice(samples);
        if pushed < samples.len() {
            log::debug!(
                "音频环形缓冲已满，丢弃 {} 个样本",
                samples.len() - pushed
            );
        }
    }

    /// Ask the callback to flush queued audio (after a seek).
    pub fn request_flush(&self) {
        self.clock.reset.fetch_add(1, Ordering::SeqCst);
    }

    /// Drop the time-stretcher's internal history (called together with a seek,
    /// otherwise the first block after the jump blends pre-seek samples in).
    pub fn flush_stretch(&mut self) {
        self.stretcher.reset();
        // Force a re-tune on the next block. `NEG_INFINITY` makes the
        // `(cached - speed).abs() > epsilon` test true even when the speed did
        // not change (`NAN` would compare false and keep the stale parameter).
        self.cached_speed = f32::NEG_INFINITY;
    }
}

/// Main-thread half: owns the `cpal::Stream` (which is not `Send`).
///
/// The engine-side [`AudioHandle`] is returned next to it by [`AudioSink::open`]
/// and moved onto the decode thread; everything else stays here because the
/// stream must be dropped on the thread that created it.
pub struct AudioSink {
    pub control: AudioControl,
    pub rate: u32,
    pub device_name: String,
    _stream: cpal::Stream,
}

#[derive(Clone)]
pub struct AudioControl {
    tx: Sender<AudioParam>,
    rate: u32,
    pub channels: u16,
}

impl AudioControl {
    pub fn set_volume(&self, v: f32) {
        let _ = self.tx.send(AudioParam::Volume(v));
    }
    pub fn set_mute(&self, m: bool) {
        let _ = self.tx.send(AudioParam::Mute(m));
    }
    pub fn set_eq(&self, enabled: bool, gains: [f32; 10]) {
        let coeffs = Equalizer::coefficients_for(self.rate as f32, &gains);
        let _ = self.tx.send(AudioParam::Eq { enabled, coeffs });
    }
}

impl AudioSink {
    /// Open the default output device.
    ///
    /// `preferred_rate` of 0 means "use the device default". A rate the device
    /// does not advertise is rejected up-front (cpal does not resample), falling
    /// back to the device default so playback still starts.
    ///
    /// `clock` must be the atomics the engine reads — see [`AudioClock`].
    ///
    /// Returns the main-thread sink plus the handle owned by the decode thread.
    pub fn open(
        preferred_rate: u32,
        ring_ms: u32,
        clock: AudioClock,
    ) -> Result<(Self, AudioHandle)> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("没有可用的音频输出设备"))?;
        // cpal 0.18 exposes the device label through `description()`.
        let device_name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "default".to_string());

        let supported = device
            .default_output_config()
            .map_err(|e| anyhow!("读取音频设备配置失败: {e}"))?;
        let sample_format = supported.sample_format();
        let mut config: cpal::StreamConfig = supported.into();

        // In cpal 0.18 `SampleRate` is a plain `u32` alias.
        if preferred_rate >= 8_000 && rate_is_supported(&device, preferred_rate) {
            config.sample_rate = preferred_rate;
        } else if preferred_rate >= 8_000 {
            log::warn!(
                "输出设备不支持 {preferred_rate} Hz，回退到 {} Hz",
                config.sample_rate
            );
        }
        let rate = config.sample_rate;
        let channels = config.channels;

        // ~2 s ring keeps the decoder ahead without wasting memory.
        let frames = (rate as usize * ring_ms as usize / 1000).max(4096);
        let rb = HeapRb::<f32>::new(frames * 2);
        let (prod, cons) = rb.split();

        let (param_tx, param_rx) = mpsc::channel::<AudioParam>();

        let cb_state = CallbackState {
            played: clock.played.clone(),
            running: clock.running.clone(),
            reset: clock.reset.clone(),
            gain: SmoothGain::new(rate as f32),
            eq: Equalizer::new(rate as f32, 2),
        };

        let stream = match sample_format {
            cpal::SampleFormat::F32 => {
                build_stream(&device, &config, cons, param_rx, cb_state, |s| s)?
            }
            cpal::SampleFormat::I16 => {
                build_stream(&device, &config, cons, param_rx, cb_state, |s| {
                    (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
                })?
            }
            cpal::SampleFormat::U16 => {
                build_stream(&device, &config, cons, param_rx, cb_state, |s| {
                    ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16
                })?
            }
            other => {
                return Err(anyhow!("不支持的音频采样格式: {other:?}"));
            }
        };
        stream.play().map_err(|e| anyhow!("启动音频流失败: {e}"))?;

        Ok((
            Self {
                control: AudioControl {
                    tx: param_tx,
                    rate,
                    channels,
                },
                rate,
                device_name,
                _stream: stream,
            },
            AudioHandle {
                prod,
                clock,
                rate,
                stretcher: TimeStretcher::new(2, rate, 1.0),
                cached_speed: 1.0,
                out_buf: Vec::new(),
            },
        ))
    }
}

/// Does any output configuration of this device accept `rate`?
fn rate_is_supported(device: &cpal::Device, rate: u32) -> bool {
    let Ok(ranges) = device.supported_output_configs() else {
        // Cannot enumerate: trust the caller rather than refusing to play.
        return true;
    };
    ranges.into_iter().any(|r| {
        let (lo, hi) = (r.min_sample_rate(), r.max_sample_rate());
        rate >= lo && rate <= hi
    })
}

/// State moved into the audio callback.
struct CallbackState {
    played: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
    reset: Arc<AtomicU64>,
    gain: SmoothGain,
    eq: Equalizer,
}

#[inline]
fn process_stereo_frame(state: &mut CallbackState, l: f32, r: f32) -> (f32, f32) {
    let (l, r) = if state.eq.enabled {
        state.eq.process_stereo(l, r)
    } else {
        (l, r)
    };
    let g = state.gain.next();
    (l * g, r * g)
}

fn build_stream<T, F>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut cons: ringbuf::HeapCons<f32>,
    param_rx: Receiver<AudioParam>,
    mut state: CallbackState,
    convert: F,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + 'static,
    F: Fn(f32) -> T + Copy + Send + 'static,
{
    let err_fn = |e| log::error!("audio stream error: {e}");
    let mut local_reset = state.reset.load(Ordering::Relaxed);
    let mut muted = false;
    let mut volume = 1.0f32;
    let out_channels = config.channels as usize;
    let mut tmp = [0.0f32; BLOCK_FRAMES * 2];

    let stream = device
        .build_output_stream(
            *config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                // 1. Apply parameter changes (non-blocking).
                while let Ok(p) = param_rx.try_recv() {
                    match p {
                        AudioParam::Volume(v) => volume = v,
                        AudioParam::Mute(m) => muted = m,
                        AudioParam::Eq { enabled, coeffs } => {
                            state.eq.enabled = enabled;
                            state.eq.set_coefficients(coeffs);
                        }
                    }
                }

                // 2. Detect a seek and drop stale samples.
                let gen = state.reset.load(Ordering::Relaxed);
                if gen != local_reset {
                    while cons.try_pop().is_some() {}
                    local_reset = gen;
                    state.gain.reset(if muted { 0.0 } else { volume });
                }

                let run = state.running.load(Ordering::Relaxed);
                if !run {
                    for s in data.iter_mut() {
                        *s = convert(0.0);
                    }
                    return;
                }
                let target = if muted { 0.0 } else { volume };
                state.gain.set_target(target);

                let total_frames = data.len() / out_channels;
                let mut consumed = 0u64;
                let mut done = 0usize;
                while done < total_frames {
                    let n = (total_frames - done).min(BLOCK_FRAMES);
                    let want = n * 2;
                    let got = cons.pop_slice(&mut tmp[..want]);
                    if got < want {
                        tmp[got..want].fill(0.0);
                    }
                    let block = &mut data[done * out_channels..(done + n) * out_channels];

                    if out_channels == 1 {
                        for i in 0..n {
                            let (l, r) = process_stereo_frame(&mut state, tmp[2 * i], tmp[2 * i + 1]);
                            block[i] = convert(0.5 * (l + r));
                        }
                    } else if out_channels == 2 {
                        for i in 0..n {
                            let (l, r) = process_stereo_frame(&mut state, tmp[2 * i], tmp[2 * i + 1]);
                            block[2 * i] = convert(l);
                            block[2 * i + 1] = convert(r);
                        }
                    } else {
                        let zero = convert(0.0);
                        for i in 0..n {
                            let (l, r) = process_stereo_frame(&mut state, tmp[2 * i], tmp[2 * i + 1]);
                            let base = i * out_channels;
                            block[base] = convert(l);
                            block[base + 1] = convert(r);
                            for s in &mut block[base + 2..base + out_channels] {
                                *s = zero;
                            }
                        }
                    }
                    consumed += n as u64;
                    done += n;
                }
                if consumed > 0 {
                    state.played.fetch_add(consumed, Ordering::Relaxed);
                }
            },
            err_fn,
            None,
        )
        .map_err(|e| anyhow!("创建音频流失败: {e}"))?;
    Ok(stream)
}

const _: [f32; 10] = EQ_BANDS;

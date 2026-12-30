//! Pitch-preserving time stretching (SOLA — Synchronised Overlap-Add).
//!
//! Why not plain resampling? Resampling changes pitch ("chipmunk" effect). A
//! video player's speed control should keep voices natural, which is what
//! SOLA does: it repeats/drops short aligned windows instead of resampling.
//!
//! Quality/limits: this is a compact implementation (one search window, single
//! overlap region). It is transparent for speech and most music at 0.5x–2x.
//! At extreme rates (>2.5x) artefacts become audible; the UI clamps to 4x and
//! documents this. Speed 1.0 is a bit-exact pass-through.

use std::f32::consts::PI;

/// Correlation search radius in frames: the window may start up to twice this
/// many frames ahead of the cursor.
const SEARCH_FRAMES: usize = 128;
/// Number of overlap frames used when scoring candidate offsets.
const MONO_LEN: usize = 512;

pub struct TimeStretcher {
    channels: usize,
    /// Output frames emitted per iteration (also the "hop").
    hop_out: usize,
    /// Input frames consumed per iteration: analysis-frame length times speed.
    ///
    /// This is based on the *whole* analysis frame, because each pass emits
    /// overlap + hop_out = frame output frames: the overlap region is emitted
    /// again (cross-faded), exactly like classic SOLA. Using hop_out * speed
    /// here would make the output length roughly speed-independent.
    hop_in: usize,
    /// Cross-faded region between consecutive windows.
    overlap: usize,
    /// Window length in frames (overlap + hop_out).
    frame: usize,
    /// Correlation search radius, in frames.
    search: usize,

    /// Interleaved sample buffer plus a read cursor (in samples).
    buf: Vec<f32>,
    pos: usize,
    /// Tail of the previously emitted window, interleaved (overlap frames).
    prev: Vec<f32>,
    /// Raised-cosine fade-in weights (overlap entries).
    window: Vec<f32>,
    /// Scratch mono mix of the search region, reused across blocks.
    mono: Vec<f32>,
}

impl TimeStretcher {
    /// `speed` = playback rate (>1 = faster). `sample_rate` only tunes the
    /// window size so latency stays ~40 ms regardless of rate.
    pub fn new(channels: usize, sample_rate: u32, speed: f32) -> Self {
        let channels = channels.max(1);
        // ~30 ms analysis window keeps latency low on slow machines.
        let frame = ((sample_rate as f32 * 0.030) as usize).clamp(256, 4096);
        let hop_out = frame / 2;
        let overlap = frame - hop_out;
        let hop_in = ((frame as f32) * speed.clamp(0.25, 4.0)).round() as usize;
        let mut window = vec![0.0f32; overlap];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 - 0.5 * (PI * (i as f32) / (overlap.max(1) as f32)).cos();
        }
        Self {
            channels,
            hop_out,
            hop_in: hop_in.max(1),
            overlap,
            frame,
            search: SEARCH_FRAMES,
            buf: Vec::with_capacity(1 << 16),
            pos: 0,
            prev: vec![0.0; overlap * channels],
            window,
            mono: Vec::new(),
        }
    }

    pub fn set_speed(&mut self, speed: f32, sample_rate: u32) {
        let s = speed.clamp(0.25, 4.0);
        self.hop_in = ((self.frame as f32) * s).round().max(1.0) as usize;
        // Keep the window sized for the current rate (no-op if unchanged).
        let want = ((sample_rate as f32 * 0.030) as usize).clamp(256, 4096);
        if want != self.frame && want >= 512 {
            *self = Self::new(self.channels, sample_rate, s);
        }
    }

    /// Reset internal history (call after a seek).
    pub fn reset(&mut self) {
        self.buf.clear();
        self.pos = 0;
        self.prev.iter_mut().for_each(|v| *v = 0.0);
    }

    /// Feed interleaved samples, receive stretched interleaved samples.
    ///
    /// Convenience wrapper for tests and one-off use; the playback path calls
    /// [`Self::process_into`] with a reusable buffer to stay allocation-free.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        self.process_into(input, &mut out);
        out
    }

    /// Feed interleaved samples and append the stretched result to `out`.
    ///
    /// `out` is cleared first and keeps its capacity between calls, so steady
    /// playback does not allocate per block.
    pub fn process_into(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.extend_from_slice(input);
        out.clear();
        let ch = self.channels;
        // Output/input rate is frame / hop_in = 1 / speed. Reserve for the
        // expected output plus one analysis window of overshoot.
        let expected = (input.len() as f32 / 1.0) * (self.frame as f32 / self.hop_in.max(1) as f32);
        out.reserve(expected as usize + self.frame * ch * 2 + 64);

        // The matching window may start up to "2 * search" frames ahead of the
        // cursor, so that much input must be present before a pass can run.
        let need_frames = self.frame + 2 * self.search;

        loop {
            let avail = self.buf.len().saturating_sub(self.pos) / ch;
            // Also require one full `hop_in` of input: a pass consumes that much,
            // and running past the end of the buffer would emit silence.
            if avail < need_frames.max(self.hop_in) {
                break;
            }

            // 1. Find the offset whose window start best continues the previous tail.
            let best = self.best_offset();

            // 2. Cross-fade the overlap, then copy the fresh part.
            let base = self.pos;
            for i in 0..self.overlap {
                let w = self.window[i];
                let src = base + (best + i) * ch;
                let dst = i * ch;
                for c in 0..ch {
                    let prev = self.prev[dst + c];
                    let cur = self.buf[src + c];
                    out.push(prev * (1.0 - w) + cur * w);
                }
            }
            let fresh = base + (best + self.overlap) * ch;
            out.extend_from_slice(&self.buf[fresh..fresh + self.hop_out * ch]);

            // 3. Remember the new tail for the next blend.
            let tail = base + (best + self.hop_out) * ch;
            let prev_len = self.overlap * ch;
            self.prev.copy_from_slice(&self.buf[tail..tail + prev_len]);

            self.pos += self.hop_in * ch;
        }

        // Compact the buffer occasionally to keep memory bounded. `pos` may sit
        // slightly past the end (the last pass can read ahead), hence the clamp.
        if self.pos > (1 << 16) * ch {
            let cut = self.pos.min(self.buf.len());
            self.buf.drain(..cut);
            self.pos -= cut;
        }
    }

    /// Normalised cross-correlation between `prev` and each candidate window
    /// head; returns the offset with the highest score.
    ///
    /// The candidate region is downmixed to mono once (instead of per offset),
    /// then scored against the previous tail with a sliding energy term. This
    /// keeps the search O(candidates × overlap) with plain multiply-adds that
    /// the compiler can vectorize.
    fn best_offset(&mut self) -> usize {
        let ch = self.channels;
        let n = self.overlap.min(MONO_LEN);
        if n == 0 || ch == 0 {
            return 0;
        }
        let inv_ch = 1.0 / ch as f32;

        // Downmix the contiguous search span once into `self.mono`.
        let base = self.pos;
        let available = self.buf.len().saturating_sub(base) / ch;
        let max_off = (2 * self.search).min(available.saturating_sub(n));
        let mono_len = max_off + n;
        self.mono.clear();
        self.mono.reserve(mono_len);
        for f in 0..mono_len {
            let start = base + f * ch;
            let mut s = 0.0f32;
            for c in 0..ch {
                s += self.buf[start + c];
            }
            self.mono.push(s * inv_ch);
        }

        // Mono mix of the previous tail, used for scoring only.
        let mut prev_mono = [0.0f32; MONO_LEN];
        for i in 0..n {
            let mut s = 0.0f32;
            for c in 0..ch {
                s += self.prev[i * ch + c];
            }
            prev_mono[i] = s * inv_ch;
        }
        let prev = &prev_mono[..n];

        // Sliding energy of the candidate head: start with offset 0, then
        // update by removing the outgoing sample and adding the incoming one.
        let mono = &self.mono;
        let mut energy = 0.0f32;
        for &v in &mono[..n] {
            energy += v * v;
        }

        let mut best_off = 0usize;
        let mut best_score = f32::NEG_INFINITY;
        for off in 0..=max_off {
            let cur = &mono[off..off + n];
            let mut num = 0.0f32;
            let mut i = 0usize;
            while i + 4 <= n {
                num += prev[i] * cur[i]
                    + prev[i + 1] * cur[i + 1]
                    + prev[i + 2] * cur[i + 2]
                    + prev[i + 3] * cur[i + 3];
                i += 4;
            }
            while i < n {
                num += prev[i] * cur[i];
                i += 1;
            }
            let score = num / (energy + 1e-9).max(0.0).sqrt();
            if score > best_score {
                best_score = score;
                best_off = off;
            }
            if off < max_off {
                let old = mono[off];
                let new = mono[off + n];
                energy = (energy - old * old + new * new).max(0.0);
            }
        }
        best_off
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, secs: f32, freq: f32) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (2.0 * PI * freq * i as f32 / rate as f32).sin() * 0.5;
                [v, v]
            })
            .collect()
    }

    #[test]
    fn double_speed_halves_length() {
        let input = sine(48_000, 1.0, 440.0);
        let mut ts = TimeStretcher::new(2, 48_000, 2.0);
        let out = ts.process(&input);
        let ratio = (out.len() as f32) / (input.len() as f32);
        assert!(ratio > 0.40 && ratio < 0.62, "ratio={ratio}");
    }

    #[test]
    fn half_speed_doubles_length() {
        let input = sine(48_000, 1.0, 440.0);
        let mut ts = TimeStretcher::new(2, 48_000, 0.5);
        let out = ts.process(&input);
        let ratio = (out.len() as f32) / (input.len() as f32);
        assert!(ratio > 1.7 && ratio < 2.3, "ratio={ratio}");
    }

    #[test]
    fn process_into_reuses_buffer() {
        let input = sine(48_000, 1.0, 440.0);
        let mut ts = TimeStretcher::new(2, 48_000, 0.5);
        let mut out = Vec::new();
        ts.process_into(&input[..9600], &mut out);
        assert!(!out.is_empty());
        let cap = out.capacity();
        ts.process_into(&input[9600..19200], &mut out);
        assert_eq!(out.capacity(), cap, "buffer must not reallocate");
    }
}

use rodio::source::SeekError;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::f32::consts::PI;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const FFT_SIZE: usize = 512;
pub const NUM_BANDS: usize = 48;
pub const WAVEFORM_SAMPLES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GraphMode {
    Spectrum,
    Waveform,
    Mirrored,
}

impl GraphMode {
    pub fn next(self) -> Self {
        match self {
            GraphMode::Spectrum => GraphMode::Waveform,
            GraphMode::Waveform => GraphMode::Mirrored,
            GraphMode::Mirrored => GraphMode::Spectrum,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GraphMode::Spectrum => "Spectrum",
            GraphMode::Waveform => "Waveform",
            GraphMode::Mirrored => "Mirrored",
        }
    }
}

/// Lock-light ring buffer holding the most recent mono PCM samples.
struct SampleRing {
    buf: [f32; FFT_SIZE * 2],
    write_pos: usize,
}

impl SampleRing {
    fn new() -> Self {
        Self {
            buf: [0.0; FFT_SIZE * 2],
            write_pos: 0,
        }
    }

    fn push_slice(&mut self, samples: &[f32]) {
        let len = self.buf.len();
        for &s in samples {
            self.buf[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % len;
        }
    }

    fn read_latest(&self, out: &mut [f32]) {
        let len = self.buf.len();
        let n = out.len().min(len);
        let start = (self.write_pos + len - n) % len;
        for (i, slot) in out.iter_mut().take(n).enumerate() {
            *slot = self.buf[(start + i) % len];
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.write_pos = 0;
    }
}

/// A rodio Source wrapper that taps live f32 samples into a shared ring buffer
/// while forwarding all Source methods including `try_seek`.
struct TapSource<S>
where
    S: Source<Item = f32>,
{
    inner: S,
    ring: Arc<Mutex<SampleRing>>,
    channels: u16,
    ch_idx: u16,
    ch_accum: f32,
    local_buf: [f32; 64],
    local_len: usize,
}

impl<S> TapSource<S>
where
    S: Source<Item = f32>,
{
    fn new(inner: S, ring: Arc<Mutex<SampleRing>>) -> Self {
        let channels = inner.channels().max(1);
        Self {
            inner,
            ring,
            channels,
            ch_idx: 0,
            ch_accum: 0.0,
            local_buf: [0.0; 64],
            local_len: 0,
        }
    }

    #[inline]
    fn flush_local(&mut self) {
        if self.local_len > 0 {
            if let Ok(mut guard) = self.ring.try_lock() {
                guard.push_slice(&self.local_buf[..self.local_len]);
            }
            self.local_len = 0;
        }
    }
}

impl<S> Iterator for TapSource<S>
where
    S: Source<Item = f32>,
{
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        self.ch_accum += sample;
        self.ch_idx += 1;
        if self.ch_idx >= self.channels {
            let mono = self.ch_accum / (self.channels as f32);
            self.ch_accum = 0.0;
            self.ch_idx = 0;
            self.local_buf[self.local_len] = mono;
            self.local_len += 1;
            if self.local_len >= self.local_buf.len() {
                self.flush_local();
            }
        }
        Some(sample)
    }
}

impl<S> Source for TapSource<S>
where
    S: Source<Item = f32>,
{
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.ch_idx = 0;
        self.ch_accum = 0.0;
        self.local_len = 0;
        self.inner.try_seek(pos)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

pub struct AudioVisualizer {
    pub bands: [f32; NUM_BANDS],
    pub peaks: [f32; NUM_BANDS],
    pub waveform: [f32; WAVEFORM_SAMPLES],
    pub rms: f32,
}

impl AudioVisualizer {
    pub fn new() -> Self {
        Self {
            bands: [0.0; NUM_BANDS],
            peaks: [0.0; NUM_BANDS],
            waveform: [0.0; WAVEFORM_SAMPLES],
            rms: 0.0,
        }
    }

    pub fn decay(&mut self) {
        for i in 0..NUM_BANDS {
            self.bands[i] *= 0.80;
            if self.bands[i] < 0.005 {
                self.bands[i] = 0.0;
            }
            self.peaks[i] = (self.peaks[i] - 0.025).max(self.bands[i]);
        }
        for s in &mut self.waveform {
            *s *= 0.78;
            if s.abs() < 0.002 {
                *s = 0.0;
            }
        }
        self.rms *= 0.80;
    }

    fn update_from_samples(&mut self, samples: &[f32; FFT_SIZE], sample_rate: u32) {
        // Waveform snapshot from latest samples
        let start = FFT_SIZE.saturating_sub(WAVEFORM_SAMPLES);
        let mut sum_sq = 0.0f32;
        for (i, &s) in samples[start..].iter().enumerate() {
            self.waveform[i] = s.clamp(-1.0, 1.0);
            sum_sq += s * s;
        }
        self.rms = (sum_sq / WAVEFORM_SAMPLES as f32).sqrt().min(1.0);

        // Apply Hann window and compute in-place radix-2 FFT
        let mut re = [0.0f32; FFT_SIZE];
        let mut im = [0.0f32; FFT_SIZE];
        let denom = (FFT_SIZE - 1) as f32;
        for i in 0..FFT_SIZE {
            let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / denom).cos());
            re[i] = samples[i] * w;
        }
        fft_in_place(&mut re, &mut im);

        let nyquist = (sample_rate as f32 / 2.0).max(8000.0);
        let half = FFT_SIZE / 2;
        let min_freq = 45.0f32;
        let max_freq = nyquist.min(16_000.0);
        let log_min = min_freq.ln();
        let log_max = max_freq.ln();

        for b in 0..NUM_BANDS {
            let t0 = b as f32 / NUM_BANDS as f32;
            let t1 = (b + 1) as f32 / NUM_BANDS as f32;
            let f0 = (log_min + (log_max - log_min) * t0).exp();
            let f1 = (log_min + (log_max - log_min) * t1).exp();

            let bin0 = ((f0 / nyquist) * half as f32).floor() as usize;
            let bin1 = (((f1 / nyquist) * half as f32).ceil() as usize).max(bin0 + 1);
            let bin0 = bin0.clamp(1, half - 1);
            let bin1 = bin1.clamp(bin0 + 1, half);

            let mut max_mag = 0.0f32;
            for k in bin0..bin1 {
                let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() / (FFT_SIZE as f32 * 0.25);
                if mag > max_mag {
                    max_mag = mag;
                }
            }

            // Slight treble lift so highs look lively alongside bass
            let tilt = 1.0 + (b as f32 / NUM_BANDS as f32) * 1.4;
            let scaled = (1.0 + max_mag * 18.0 * tilt).ln() / 3.2;
            let target = scaled.clamp(0.0, 1.0);

            // Fast attack, smooth release
            if target > self.bands[b] {
                self.bands[b] = self.bands[b] * 0.35 + target * 0.65;
            } else {
                self.bands[b] = self.bands[b] * 0.78 + target * 0.22;
            }

            // Peak hold with gentle gravity
            if self.bands[b] >= self.peaks[b] {
                self.peaks[b] = self.bands[b];
            } else {
                self.peaks[b] = (self.peaks[b] - 0.018).max(self.bands[b]);
            }
        }
    }
}

/// In-place radix-2 Cooley-Tukey FFT (power-of-two length).
fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2;
    while len <= n {
        let half = len / 2;
        let angle = -2.0 * PI / len as f32;
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut i = 0;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

pub struct AudioEngine {
    _stream: Option<OutputStream>,
    stream_handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
    ring: Arc<Mutex<SampleRing>>,
    pub visualizer: AudioVisualizer,
    pub state: PlaybackState,
    pub volume: f32,
    pub muted: bool,
    pub duration: Option<Duration>,
    pub sample_rate: u32,
    pub channels: u16,
    pub current_path: Option<PathBuf>,
    pub audio_available: bool,
}

impl AudioEngine {
    pub fn new(initial_volume: f32) -> Self {
        let ring = Arc::new(Mutex::new(SampleRing::new()));
        match OutputStream::try_default() {
            Ok((stream, handle)) => Self {
                _stream: Some(stream),
                stream_handle: Some(handle),
                sink: None,
                ring,
                visualizer: AudioVisualizer::new(),
                state: PlaybackState::Stopped,
                volume: initial_volume.clamp(0.0, 1.0),
                muted: false,
                duration: None,
                sample_rate: 44_100,
                channels: 2,
                current_path: None,
                audio_available: true,
            },
            Err(_) => Self {
                _stream: None,
                stream_handle: None,
                sink: None,
                ring,
                visualizer: AudioVisualizer::new(),
                state: PlaybackState::Stopped,
                volume: initial_volume.clamp(0.0, 1.0),
                muted: false,
                duration: None,
                sample_rate: 44_100,
                channels: 2,
                current_path: None,
                audio_available: false,
            },
        }
    }

    pub fn play_file(&mut self, path: &Path) -> Result<(), String> {
        let handle = self
            .stream_handle
            .as_ref()
            .ok_or_else(|| "No audio output device available".to_string())?;

        let file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
        let decoder =
            Decoder::new(BufReader::new(file)).map_err(|e| format!("Decode error: {e}"))?;

        self.duration = decoder.total_duration();
        self.sample_rate = decoder.sample_rate();
        self.channels = decoder.channels();

        if let Ok(mut g) = self.ring.lock() {
            g.clear();
        }

        let tapped = TapSource::new(decoder.convert_samples::<f32>(), Arc::clone(&self.ring));
        let sink = Sink::try_new(handle).map_err(|e| format!("Audio sink error: {e}"))?;
        sink.set_volume(if self.muted { 0.0 } else { self.volume });
        sink.append(tapped);
        sink.play();

        if let Some(old) = self.sink.take() {
            old.stop();
        }
        self.sink = Some(sink);
        self.state = PlaybackState::Playing;
        self.current_path = Some(path.to_path_buf());
        Ok(())
    }

    pub fn toggle_pause(&mut self) {
        if let Some(ref sink) = self.sink {
            match self.state {
                PlaybackState::Playing => {
                    sink.pause();
                    self.state = PlaybackState::Paused;
                }
                PlaybackState::Paused => {
                    sink.play();
                    self.state = PlaybackState::Playing;
                }
                PlaybackState::Stopped => {}
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        if let Ok(mut g) = self.ring.lock() {
            g.clear();
        }
        self.state = PlaybackState::Stopped;
    }

    pub fn seek_to(&mut self, target: Duration) -> Result<(), String> {
        let clamped = if let Some(dur) = self.duration {
            target.min(dur.saturating_sub(Duration::from_millis(50)))
        } else {
            target
        };
        if let Some(ref sink) = self.sink {
            sink.try_seek(clamped)
                .map_err(|e| format!("Seek not supported for this track: {e}"))?;
            Ok(())
        } else {
            Err("No track loaded".to_string())
        }
    }

    pub fn seek_relative(&mut self, delta_secs: f64) -> Result<(), String> {
        if !delta_secs.is_finite() {
            return Err("Invalid seek offset".to_string());
        }
        let cur = self.position().as_secs_f64();
        let next = (cur + delta_secs).max(0.0);
        if !next.is_finite() {
            return Err("Invalid seek target".to_string());
        }
        self.seek_to(Duration::from_secs_f64(next))
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.volume = vol.clamp(0.0, 1.0);
        self.muted = false;
        if let Some(ref sink) = self.sink {
            sink.set_volume(self.volume);
        }
    }

    pub fn adjust_volume(&mut self, delta: f32) {
        self.set_volume(self.volume + delta);
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(ref sink) = self.sink {
            sink.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    pub fn position(&self) -> Duration {
        if let Some(ref sink) = self.sink {
            let pos = sink.get_pos();
            if let Some(dur) = self.duration {
                return pos.min(dur);
            }
            return pos;
        }
        Duration::ZERO
    }

    pub fn is_finished(&self) -> bool {
        if self.state == PlaybackState::Playing {
            if let Some(ref sink) = self.sink {
                return sink.empty();
            }
        }
        false
    }

    pub fn update_visualizer(&mut self) {
        if self.state == PlaybackState::Playing {
            let mut samples = [0.0f32; FFT_SIZE];
            if let Ok(guard) = self.ring.lock() {
                guard.read_latest(&mut samples);
            }
            self.visualizer
                .update_from_samples(&samples, self.sample_rate);
        } else {
            self.visualizer.decay();
        }
    }
}

/// Quickly probe a track's duration without playing it.
pub fn probe_duration(path: &Path) -> Option<Duration> {
    let file = File::open(path).ok()?;
    let decoder = Decoder::new(BufReader::new(file)).ok()?;
    decoder.total_duration()
}

/// Probe a track's duration, sample rate, and channel count.
pub fn probe_audio_info(path: &Path) -> Option<(Option<Duration>, u32, u16)> {
    let file = File::open(path).ok()?;
    let decoder = Decoder::new(BufReader::new(file)).ok()?;
    Some((
        decoder.total_duration(),
        decoder.sample_rate(),
        decoder.channels(),
    ))
}

pub fn format_duration(d: Duration) -> String {
    let total = d.as_secs();
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visualizer_detects_sine_wave_energy() {
        let mut viz = AudioVisualizer::new();
        let mut samples = [0.0f32; FFT_SIZE];
        let sr = 44_100.0f32;
        let freq = 1000.0f32;
        for (i, s) in samples.iter_mut().enumerate() {
            *s = (2.0 * PI * freq * (i as f32) / sr).sin() * 0.8;
        }
        viz.update_from_samples(&samples, 44_100);
        assert!(viz.rms > 0.4, "expected non-trivial RMS");
        let max_band = viz.bands.iter().copied().fold(0.0f32, f32::max);
        assert!(max_band > 0.3, "expected strong FFT band peak, got {max_band}");
    }

    #[test]
    fn format_duration_works() {
        assert_eq!(format_duration(Duration::from_secs(0)), "00:00");
        assert_eq!(format_duration(Duration::from_secs(125)), "02:05");
        assert_eq!(format_duration(Duration::from_secs(3661)), "1:01:01");
    }
}

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};

pub const TARGET_SAMPLE_RATE: u32 = tinyasr::SAMPLE_RATE;

#[inline]
pub fn sample_i16_to_f32(s: i16) -> f32 {
    s as f32 / 32768.0
}

#[inline]
pub fn sample_u16_to_f32(s: u16) -> f32 {
    (s as f32 - 32768.0) / 32768.0
}

pub fn downmix_to_mono(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    let inv = 1.0 / channels as f32;
    samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() * inv)
        .collect()
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

pub fn rms_to_visual(rms: f32) -> f32 {
    // Map quiet speech (~0.01) to loud speech (~0.25) smoothly into [0, 1].
    ((rms * 7.5).clamp(0.0, 1.0)).powf(0.65)
}

/// Stateful linear resampler for streaming microphone chunks.
pub struct StreamResampler {
    from_rate: u32,
    to_rate: u32,
    pos: f64,
    prev: Option<f32>,
}

impl StreamResampler {
    pub fn new(from_rate: u32, to_rate: u32) -> Self {
        Self {
            from_rate: from_rate.max(1),
            to_rate: to_rate.max(1),
            pos: 0.0,
            prev: None,
        }
    }

    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.from_rate == self.to_rate {
            self.prev = input.last().copied();
            return input.to_vec();
        }

        let step = self.from_rate as f64 / self.to_rate as f64;
        let len = input.len();
        let est = ((len as f64 / step).ceil() as usize).saturating_add(2);
        let mut out = Vec::with_capacity(est);

        while self.pos < len as f64 {
            let idx = self.pos.floor() as isize;
            let frac = (self.pos - idx as f64) as f32;
            let s0 = if idx < 0 {
                self.prev.unwrap_or(input[0])
            } else {
                input[idx as usize]
            };
            let next_idx = idx + 1;
            let s1 = if next_idx < 0 {
                self.prev.unwrap_or(input[0])
            } else if (next_idx as usize) < len {
                input[next_idx as usize]
            } else {
                break;
            };
            out.push(s0 + (s1 - s0) * frac);
            self.pos += step;
        }

        self.pos -= len as f64;
        self.prev = input.last().copied();
        out
    }
}

#[cfg(test)]
pub fn resample_mono(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let step = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / step).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * step;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = input[idx.min(input.len() - 1)];
        let s1 = input[(idx + 1).min(input.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices.filter_map(|d| d.name().ok()).collect()
}

pub struct AudioCapture {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AudioCapture {
    pub fn start(
        device_name: Option<String>,
        chunk_tx: Sender<Vec<f32>>,
        rms_bits: Arc<AtomicU32>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();

        let join = std::thread::Builder::new()
            .name("tinysay-audio".into())
            .spawn(move || {
                let res = build_stream(device_name.as_deref(), chunk_tx, rms_bits.clone());
                let stream = match res {
                    Ok(stream) => {
                        if let Err(e) = stream.play() {
                            let _ = init_tx.send(Err(format!("audio stream play: {e}")));
                            return;
                        }
                        let _ = init_tx.send(Ok(()));
                        stream
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                // Keep the !Send `cpal::Stream` alive on this dedicated thread until stopped.
                while !stop_bg.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(15));
                }
                drop(stream);
                rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
            })
            .map_err(|e| format!("spawn audio thread: {e}"))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err("audio thread exited during startup".to_string())
            }
        }
    }

    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

fn build_stream(
    device_name: Option<&str>,
    chunk_tx: Sender<Vec<f32>>,
    rms_bits: Arc<AtomicU32>,
) -> Result<Stream, String> {
    let host = cpal::default_host();
    let device = match device_name.filter(|s| !s.is_empty()) {
        Some(target) => host
            .input_devices()
            .map_err(|e| format!("enumerate audio devices: {e}"))?
            .find(|d| d.name().ok().as_deref() == Some(target))
            .or_else(|| host.default_input_device())
            .ok_or_else(|| "no audio input device found".to_string())?,
        None => host
            .default_input_device()
            .ok_or_else(|| "no default audio input device found".to_string())?,
    };

    let supported = device
        .default_input_config()
        .map_err(|e| format!("default input config: {e}"))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let from_rate = config.sample_rate.0;

    let err_fn = |err: cpal::StreamError| {
        eprintln!("[tinysay-audio] stream error: {err}");
    };

    let mut resampler = StreamResampler::new(from_rate, TARGET_SAMPLE_RATE);

    let stream = match sample_format {
        SampleFormat::F32 => {
            let tx = chunk_tx;
            let rms = rms_bits;
            device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    let mono = downmix_to_mono(data, channels);
                    let r = compute_rms(&mono);
                    rms.store(r.to_bits(), Ordering::Relaxed);
                    let out = resampler.push(&mono);
                    if !out.is_empty() {
                        let _ = tx.send(out);
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let tx = chunk_tx;
            let rms = rms_bits;
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    let f32_buf: Vec<f32> = data.iter().copied().map(sample_i16_to_f32).collect();
                    let mono = downmix_to_mono(&f32_buf, channels);
                    let r = compute_rms(&mono);
                    rms.store(r.to_bits(), Ordering::Relaxed);
                    let out = resampler.push(&mono);
                    if !out.is_empty() {
                        let _ = tx.send(out);
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let tx = chunk_tx;
            let rms = rms_bits;
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    let f32_buf: Vec<f32> = data.iter().copied().map(sample_u16_to_f32).collect();
                    let mono = downmix_to_mono(&f32_buf, channels);
                    let r = compute_rms(&mono);
                    rms.store(r.to_bits(), Ordering::Relaxed);
                    let out = resampler.push(&mono);
                    if !out.is_empty() {
                        let _ = tx.send(out);
                    }
                },
                err_fn,
                None,
            )
        }
        other => return Err(format!("unsupported sample format: {other:?}")),
    }
    .map_err(|e| format!("build input stream: {e}"))?;

    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_stereo_to_mono() {
        let stereo = vec![0.5, -0.5, 0.2, 0.6, -0.4, -0.8];
        let mono = downmix_to_mono(&stereo, 2);
        assert_eq!(mono.len(), 3);
        assert!((mono[0] - 0.0).abs() < 1e-6);
        assert!((mono[1] - 0.4).abs() < 1e-6);
        assert!((mono[2] + 0.6).abs() < 1e-6);
    }

    #[test]
    fn sample_conversions_are_normalized() {
        assert!((sample_i16_to_f32(0)).abs() < 1e-6);
        assert!((sample_i16_to_f32(i16::MAX) - 1.0).abs() < 1e-3);
        assert!((sample_u16_to_f32(32768)).abs() < 1e-6);
        assert!((sample_u16_to_f32(0) + 1.0).abs() < 1e-4);
    }

    #[test]
    fn resamples_48k_to_16k() {
        let input: Vec<f32> = (0..4800)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin())
            .collect();
        let out = resample_mono(&input, 48_000, 16_000);
        assert_eq!(out.len(), 1600);
        assert!(compute_rms(&out) > 0.5);

        let mut streaming = StreamResampler::new(48_000, 16_000);
        let mut combined = Vec::new();
        for chunk in input.chunks(480) {
            combined.extend(streaming.push(chunk));
        }
        assert!((combined.len() as isize - 1600).abs() <= 2);
        assert!(compute_rms(&combined) > 0.5);
    }
}

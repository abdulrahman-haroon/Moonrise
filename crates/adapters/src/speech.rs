use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams,
};

pub const RATE: u32 = 16_000;
const MAX_SECONDS: u32 = 60;
const VAD_MODEL: &str = "ggml-silero-v6.2.0.bin";

fn mono_16k(samples: &[f32], rate: u32) -> Vec<f32> {
    if rate == RATE || samples.is_empty() {
        return samples.to_vec();
    }
    let step = f64::from(rate) / f64::from(RATE);
    let length = (samples.len() as f64 / step) as usize;
    (0..length)
        .map(|i| {
            let start = (i as f64 * step) as usize;
            let end = (((i + 1) as f64 * step) as usize).clamp(start + 1, samples.len());
            let slice = &samples[start..end];
            slice.iter().sum::<f32>() / slice.len() as f32
        })
        .collect()
}

pub struct Recorder {
    _stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    samples: Arc<Mutex<Vec<f32>>>,
    level: impl Fn(f32) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let limit = (config.sample_rate * MAX_SECONDS) as usize;
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mono: Vec<f32> = data
                .chunks(channels)
                .map(|frame| {
                    frame.iter().map(|s| f32::from_sample_(*s)).sum::<f32>() / frame.len() as f32
                })
                .collect();
            let power = mono.iter().map(|s| s * s).sum::<f32>() / mono.len().max(1) as f32;
            level((power.sqrt() * 8.0).min(1.0));
            if let Ok(mut buffer) = samples.lock()
                && buffer.len() < limit
            {
                buffer.extend(mono);
            }
        },
        |error| eprintln!("microphone: {error}"),
        None,
    )
}

impl Recorder {
    pub fn available() -> bool {
        cpal::default_host().default_input_device().is_some()
    }

    pub fn start(level: impl Fn(f32) + Send + 'static) -> Result<Self, String> {
        let failed = |e: cpal::Error| format!("I cannot use the microphone: {e}");
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("I cannot find a microphone")?;
        let supported = device.default_input_config().map_err(failed)?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rate = config.sample_rate;
        let samples = Arc::new(Mutex::new(Vec::new()));
        let buffer = samples.clone();
        let stream = match format {
            SampleFormat::F32 => stream::<f32>(&device, config, buffer, level),
            SampleFormat::I16 => stream::<i16>(&device, config, buffer, level),
            SampleFormat::I32 => stream::<i32>(&device, config, buffer, level),
            SampleFormat::U16 => stream::<u16>(&device, config, buffer, level),
            other => return Err(format!("Unsupported microphone format {other}")),
        }
        .map_err(failed)?;
        stream.play().map_err(failed)?;
        Ok(Self {
            _stream: stream,
            samples,
            rate,
        })
    }

    pub fn finish(self) -> Vec<f32> {
        let samples = self
            .samples
            .lock()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default();
        mono_16k(&samples, self.rate)
    }
}

pub struct Transcriber {
    context: WhisperContext,
    vad: PathBuf,
}

fn spoken(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Transcriber {
    pub fn load(folder: &Path, model: &str) -> Result<Self, String> {
        let path = folder.join(model);
        if !path.is_file() {
            return Err(format!("The speech model {model} is not downloaded"));
        }
        let context = WhisperContext::new_with_params(&path, WhisperContextParameters::default())
            .map_err(|e| format!("Could not load the speech model: {e}"))?;
        let vad = folder.join(VAD_MODEL);
        if !vad.is_file() {
            return Err(format!("The voice detector {VAD_MODEL} is not downloaded"));
        }
        Ok(Self { context, vad })
    }

    fn contains_speech(&self, samples: &[f32]) -> Result<bool, String> {
        let failed = |e| format!("Voice detection failed: {e}");
        let path = self
            .vad
            .to_str()
            .ok_or("The model folder name is not valid text")?;
        let mut detector =
            WhisperVadContext::new(path, WhisperVadContextParams::new()).map_err(failed)?;
        let segments = detector
            .segments_from_samples(WhisperVadParams::new(), samples)
            .map_err(failed)?;
        Ok(segments.num_segments() > 0)
    }

    pub fn transcribe(&self, samples: &[f32]) -> Result<String, String> {
        if samples.len() < RATE as usize / 4 || !self.contains_speech(samples)? {
            return Ok(String::new());
        }
        let failed = |e| format!("Speech recognition failed: {e}");
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        params.set_n_threads(threads as i32);
        params.set_language(Some("en"));
        params.set_no_context(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);
        let mut padded = samples.to_vec();
        padded.resize(padded.len().max(RATE as usize * 11 / 10), 0.0);
        let mut state = self.context.create_state().map_err(failed)?;
        state.full(params, &padded).map_err(failed)?;
        let text: String = (0..state.full_n_segments())
            .filter_map(|i| state.get_segment(i))
            .filter_map(|s| s.to_str_lossy().ok().map(|t| t.into_owned()))
            .collect();
        Ok(spoken(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_duration() {
        let second = vec![0.5; 48_000];
        let out = mono_16k(&second, 48_000);
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|s| (*s - 0.5).abs() < 1e-6));
        assert!(mono_16k(&[], 44_100).is_empty());
    }

    #[test]
    fn sound_descriptions_are_not_words() {
        assert_eq!(spoken(" [BLANK_AUDIO] "), "");
        assert_eq!(spoken("Open Firefox. (door closes)"), "Open Firefox.");
    }
}

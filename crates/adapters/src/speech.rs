use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams,
};

pub const RATE: u32 = 16_000;
const MAX_SECONDS: u32 = 60;
const VAD_MODEL: &str = "ggml-silero-v6.2.0.bin";
const FRAME: usize = RATE as usize * 30 / 1000;
const LEAD: usize = RATE as usize * 3 / 10;
const PAUSE: usize = RATE as usize * 9 / 10;
const LONGEST: usize = RATE as usize * 15;
const SHORTEST: usize = RATE as usize * 2 / 10;
const BREATH: usize = RATE as usize * 3 / 10;
const OPENING: usize = RATE as usize * 12 / 10;
const SHORT_CONTEXT: i32 = 768;
const QUIETEST: f32 = 0.002;

#[derive(Default)]
pub struct Segmenter {
    pending: Vec<f32>,
    utterance: Vec<f32>,
    silence: usize,
    voiced: usize,
    floor: f32,
    glimpsed: bool,
}

impl Segmenter {
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut finished = Vec::new();
        let whole = self.pending.len() / FRAME * FRAME;
        let frames: Vec<f32> = self.pending.drain(..whole).collect();
        for frame in frames.chunks(FRAME) {
            let level = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
            let loud = level > (self.floor * 3.0).max(QUIETEST);
            self.floor = if level < self.floor {
                level
            } else {
                self.floor + (level - self.floor) * 0.005
            };
            self.utterance.extend_from_slice(frame);
            if loud {
                self.voiced += FRAME;
                self.silence = 0;
            } else if self.voiced == 0 {
                let extra = self.utterance.len().saturating_sub(LEAD);
                self.utterance.drain(..extra);
                continue;
            } else {
                self.silence += FRAME;
            }
            if self.silence >= PAUSE || self.utterance.len() >= LONGEST {
                let utterance = std::mem::take(&mut self.utterance);
                if self.voiced >= SHORTEST {
                    finished.push(utterance);
                }
                self.voiced = 0;
                self.silence = 0;
                self.glimpsed = false;
            }
        }
        finished
    }

    pub fn glimpse(&mut self) -> Option<&[f32]> {
        let early = self.voiced >= OPENING || self.silence >= BREATH;
        if self.glimpsed || self.voiced < SHORTEST || !early {
            return None;
        }
        self.glimpsed = true;
        Some(&self.utterance)
    }

    pub fn talking(&self) -> bool {
        self.voiced > 0
    }

    pub fn clear(&mut self) {
        *self = Self {
            floor: self.floor,
            ..Self::default()
        };
    }
}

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

pub fn loudness(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    ((10.0 * power.max(1e-10).log10() + 55.0) / 35.0).clamp(0.0, 1.0)
}

fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
}

pub fn wake_hint(name: &str) -> String {
    format!("{name}, hi. Hey {name}, how are you? Thanks, {name}.")
}

pub struct Recorder {
    _stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    lost: Arc<AtomicBool>,
    substitute_for: Option<String>,
}

fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    samples: Arc<Mutex<Vec<f32>>>,
    level: impl Fn(f32) + Send + 'static,
    lost: Arc<AtomicBool>,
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
            level(loudness(&mono));
            if let Ok(mut buffer) = samples.lock()
                && buffer.len() < limit
            {
                buffer.extend(mono);
            }
        },
        move |error| {
            if matches!(
                error.kind(),
                ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
            ) {
                lost.store(true, Ordering::Relaxed);
            }
            eprintln!("microphone: {error}");
        },
        None,
    )
}

impl Recorder {
    pub fn available() -> bool {
        cpal::default_host().default_input_device().is_some()
    }

    pub fn microphones() -> Vec<String> {
        cpal::default_host()
            .input_devices()
            .map(|devices| devices.filter_map(|d| device_name(&d)).collect())
            .unwrap_or_default()
    }

    pub fn start(microphone: &str, level: impl Fn(f32) + Send + 'static) -> Result<Self, String> {
        let failed = |e: cpal::Error| format!("I cannot use the microphone: {e}");
        let host = cpal::default_host();
        let chosen = host
            .input_devices()
            .map_err(failed)?
            .find(|d| device_name(d).as_deref() == Some(microphone));
        let substitute_for =
            (chosen.is_none() && !microphone.is_empty()).then(|| microphone.to_owned());
        let device = chosen
            .or_else(|| host.default_input_device())
            .ok_or("I cannot find a microphone")?;
        let supported = device.default_input_config().map_err(failed)?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rate = config.sample_rate;
        let samples = Arc::new(Mutex::new(Vec::new()));
        let buffer = samples.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        let stream = match format {
            SampleFormat::F32 => stream::<f32>(&device, config, buffer, level, flag),
            SampleFormat::I16 => stream::<i16>(&device, config, buffer, level, flag),
            SampleFormat::I32 => stream::<i32>(&device, config, buffer, level, flag),
            SampleFormat::U16 => stream::<u16>(&device, config, buffer, level, flag),
            other => return Err(format!("Unsupported microphone format {other}")),
        }
        .map_err(failed)?;
        stream.play().map_err(failed)?;
        Ok(Self {
            _stream: stream,
            samples,
            rate,
            lost,
            substitute_for,
        })
    }

    pub fn stale(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
            || self
                .substitute_for
                .as_ref()
                .is_some_and(|wanted| Self::microphones().contains(wanted))
    }

    pub fn finish(self) -> Vec<f32> {
        self.drain()
    }

    pub fn drain(&self) -> Vec<f32> {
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

    pub fn transcribe(&self, samples: &[f32], hint: &str) -> Result<String, String> {
        if samples.len() < RATE as usize / 4 || !self.contains_speech(samples)? {
            return Ok(String::new());
        }
        let failed = |e| format!("Speech recognition failed: {e}");
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        params.set_n_threads(threads as i32);
        params.set_language(Some("en"));
        params.set_no_context(true);
        if !hint.is_empty() {
            params.set_initial_prompt(hint);
            if samples.len() <= LONGEST {
                params.set_audio_ctx(SHORT_CONTEXT);
            }
        }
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
    fn speech_from_a_quiet_microphone_is_kept() {
        let tone = |seconds: f32, level: f32| vec![level; (RATE as f32 * seconds) as usize];
        let mut segmenter = Segmenter::default();
        segmenter.push(&tone(3.0, 0.0002));
        assert!(segmenter.push(&tone(0.6, 0.004)).is_empty());
        assert_eq!(segmenter.push(&tone(1.0, 0.0002)).len(), 1);
    }

    #[test]
    fn resampling_keeps_duration() {
        let second = vec![0.5; 48_000];
        let out = mono_16k(&second, 48_000);
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|s| (*s - 0.5).abs() < 1e-6));
        assert!(mono_16k(&[], 44_100).is_empty());
    }

    #[test]
    fn a_phrase_ends_at_a_pause_and_silence_is_dropped() {
        let tone = |seconds: f32, level: f32| vec![level; (RATE as f32 * seconds) as usize];
        let mut segmenter = Segmenter::default();
        assert!(segmenter.push(&tone(3.0, 0.001)).is_empty());
        assert!(segmenter.push(&tone(1.0, 0.2)).is_empty());
        assert!(segmenter.talking());
        let finished = segmenter.push(&tone(1.0, 0.001));
        assert!(!segmenter.talking());
        assert_eq!(finished.len(), 1);
        assert!(finished[0].len() <= RATE as usize * 24 / 10);
        assert!(segmenter.push(&tone(0.1, 0.2)).is_empty());
        assert!(segmenter.push(&tone(1.0, 0.001)).is_empty());
    }

    #[test]
    fn a_phrase_can_be_glimpsed_once_before_it_ends() {
        let tone = |seconds: f32, level: f32| vec![level; (RATE as f32 * seconds) as usize];
        let mut segmenter = Segmenter::default();
        segmenter.push(&tone(1.0, 0.001));
        segmenter.push(&tone(0.6, 0.2));
        assert!(segmenter.glimpse().is_none());
        segmenter.push(&tone(0.4, 0.001));
        assert!(segmenter.glimpse().is_some());
        assert!(segmenter.glimpse().is_none());
        let finished = segmenter.push(&tone(1.0, 0.001));
        assert_eq!(finished.len(), 1);
        assert!(finished[0].len() >= RATE as usize * 18 / 10);
        segmenter.push(&tone(1.5, 0.2));
        assert!(segmenter.glimpse().is_some());
    }

    #[test]
    fn steady_noise_does_not_keep_a_phrase_open() {
        let tone = |seconds: f32, level: f32| vec![level; (RATE as f32 * seconds) as usize];
        let mut segmenter = Segmenter::default();
        segmenter.push(&tone(20.0, 0.012));
        assert!(segmenter.push(&tone(1.0, 0.2)).is_empty());
        assert_eq!(segmenter.push(&tone(1.0, 0.012)).len(), 1);
    }

    #[test]
    fn a_quiet_voice_still_moves_the_level() {
        assert_eq!(loudness(&[0.0; 100]), 0.0);
        assert!(loudness(&[0.01; 100]) > 0.3);
        assert_eq!(loudness(&[0.5; 100]), 1.0);
    }

    #[test]
    fn sound_descriptions_are_not_words() {
        assert_eq!(spoken(" [BLANK_AUDIO] "), "");
        assert_eq!(spoken("Open Firefox. (door closes)"), "Open Firefox.");
    }
}

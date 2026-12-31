use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use moonrise_adapters::ollama::{Ollama, Progress};
use moonrise_adapters::speech::Recorder;
use moonrise_adapters::store::{Config, Logged, Spending, Spent, Store};
use moonrise_core::View;
use moonrise_domain::router::Memory;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, State, Window};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::engine::{Command, Handle};
use crate::voice::Voice;

const BENCHMARK: &str = include_str!("../../../bench/results.json");
const IDLE_HEIGHT: f64 = 190.0;
const ORB_WIDTH: f64 = 620.0;

pub struct App {
    pub engine: Handle,
    pub voice: Voice,
    pub store: Mutex<Store>,
    pub models: PathBuf,
    pub muted: AtomicBool,
}

impl App {
    fn store(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.store
            .lock()
            .map_err(|_| "The settings are unavailable".to_owned())
    }

    fn config(&self) -> Result<Config, String> {
        self.store()?.config().map_err(|e| e.to_string())
    }

    fn apply(&self, app: &AppHandle, config: Config) -> Result<(), String> {
        self.store()?.save(&config).map_err(|e| e.to_string())?;
        self.voice.use_model(config.speech_model.clone());
        self.voice.use_microphone(config.microphone.clone());
        self.voice.wake_for(wake_name(&config));
        autostart(app, config.autostart)?;
        app.emit("config", &config).map_err(|e| e.to_string())?;
        self.engine.send(Command::Configure(Box::new(config)));
        Ok(())
    }

    pub fn spend(&self, spent: &Spent) -> Result<(), String> {
        self.store()?.spend(spent).map_err(|e| e.to_string())
    }

    pub fn recollect(&self, app: &AppHandle, memory: Memory) -> Result<String, String> {
        let mut config = self.config()?;
        let reply = config.recollect(memory);
        self.apply(app, config)?;
        Ok(reply)
    }

    pub fn toggle_mute(&self, app: &AppHandle) {
        let muted = !self.muted.fetch_xor(true, Ordering::SeqCst);
        self.voice.mute(muted);
        if muted {
            self.voice.discard();
            self.engine.stop();
        }
        let _ = app.emit("muted", muted);
    }
}

#[derive(Serialize)]
pub struct Initial {
    view: View,
    config: Config,
    muted: bool,
}

pub fn autostart(app: &AppHandle, on: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let launch = app.autolaunch();
    let failed = |e: tauri_plugin_autostart::Error| e.to_string();
    if on {
        launch.enable().map_err(failed)
    } else if launch.is_enabled().map_err(failed)? {
        launch.disable().map_err(failed)
    } else {
        Ok(())
    }
}

#[tauri::command]
pub fn initial(state: State<'_, App>) -> Result<Initial, String> {
    Ok(Initial {
        view: state.engine.view(),
        config: state.config()?,
        muted: state.muted.load(Ordering::SeqCst),
    })
}

#[tauri::command]
pub fn confirm(state: State<'_, App>, question: u64) {
    state.engine.send(Command::Confirm { question });
}

#[tauri::command]
pub fn pick(state: State<'_, App>, number: usize, question: u64) {
    state.engine.send(Command::Pick { number, question });
}

#[tauri::command]
pub fn deny(state: State<'_, App>) {
    state.engine.send(Command::Cancel);
}

pub fn wake_name(config: &Config) -> Option<String> {
    (config.wake && !config.nickname.is_empty()).then(|| config.nickname.clone())
}

#[tauri::command]
pub fn speaking(state: State<'_, App>, on: bool) {
    state.voice.speaking(on);
}

#[tauri::command]
pub fn stop(state: State<'_, App>) {
    state.engine.stop();
}

#[cfg(debug_assertions)]
#[tauri::command]
pub fn debug_heard(state: State<'_, App>, text: String) {
    state.engine.send(Command::Heard {
        text,
        seen: state.engine.view().question,
    });
}

#[tauri::command]
pub fn fit(window: Window, height: f64, visible: bool) -> Result<(), String> {
    let failed = |e: tauri::Error| e.to_string();
    if !visible {
        return window.hide().map_err(failed);
    }
    let monitor = window.primary_monitor().map_err(failed)?;
    let monitor = monitor.ok_or("No monitor")?;
    let scale = monitor.scale_factor();
    let size = monitor.size().to_logical::<f64>(scale);
    let height = height.clamp(IDLE_HEIGHT, size.height * 0.8);
    window
        .set_size(LogicalSize::new(ORB_WIDTH, height))
        .map_err(failed)?;
    let origin = monitor.position().to_logical::<f64>(scale);
    window
        .set_position(LogicalPosition::new(
            origin.x + (size.width - ORB_WIDTH) / 2.0,
            origin.y,
        ))
        .map_err(failed)?;
    window.show().map_err(failed)
}

#[derive(Deserialize)]
pub struct Change {
    domains: Vec<String>,
    planner_model: String,
    speech_model: String,
    read_aloud: bool,
    reduce_motion: bool,
    autostart: bool,
    nickname: String,
    wake: bool,
    preferences: Vec<String>,
    claude: bool,
}

#[tauri::command]
pub fn save(app: AppHandle, state: State<'_, App>, change: Change) -> Result<(), String> {
    let mut config = state.config()?;
    if !state.models.join(&change.speech_model).is_file() {
        return Err("That speech model is not downloaded".to_owned());
    }
    config.permissions.domains = change.domains;
    config.planner_model = change.planner_model;
    config.speech_model = change.speech_model;
    config.read_aloud = change.read_aloud;
    config.reduce_motion = change.reduce_motion;
    config.autostart = change.autostart;
    config.nickname = change.nickname;
    config.wake = change.wake;
    config.preferences = change.preferences;
    config.claude = change.claude;
    state.apply(&app, config)
}

#[tauri::command]
pub fn microphones() -> Vec<String> {
    Recorder::microphones()
}

#[tauri::command]
pub fn use_microphone(app: AppHandle, state: State<'_, App>, name: String) -> Result<(), String> {
    let mut config = state.config()?;
    config.microphone = name;
    state.apply(&app, config)
}

#[tauri::command]
pub async fn choose_folder(app: AppHandle, state: State<'_, App>) -> Result<(), String> {
    let Some(folder) = app.dialog().file().blocking_pick_folder() else {
        return Ok(());
    };
    let folder = folder.into_path().map_err(|e| e.to_string())?;
    let mut config = state.config()?;
    config.folder = Some(folder.display().to_string());
    state.apply(&app, config)
}

#[tauri::command]
pub fn usage(state: State<'_, App>) -> Result<Spending, String> {
    state.store()?.spending().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn activity(state: State<'_, App>) -> Result<Vec<Logged>, String> {
    state.store()?.entries().map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Model {
    name: String,
    gigabytes: f64,
    quantization: String,
    license: String,
    fit: &'static str,
    benchmark: Option<String>,
    recommended: bool,
}

#[derive(Serialize)]
pub struct Computer {
    video_gigabytes: Option<f64>,
    memory_gigabytes: f64,
}

#[derive(Serialize)]
pub struct Models {
    installed: Vec<Model>,
    computer: Computer,
    speech: Vec<String>,
}

#[derive(Deserialize)]
struct Score {
    model: String,
    passed: u32,
    total: u32,
    median_seconds: f64,
    recommended: bool,
}

fn video_gigabytes() -> Option<f64> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let megabytes: f64 = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()?;
    Some(megabytes / 1024.0)
}

fn computer() -> Computer {
    let memory = sysinfo::System::new().map(|mut system| {
        system.refresh_memory();
        system.total_memory()
    });
    Computer {
        video_gigabytes: video_gigabytes(),
        memory_gigabytes: memory.unwrap_or(0) as f64 / 1024.0_f64.powi(3),
    }
}

fn fit_of(gigabytes: f64, computer: &Computer) -> &'static str {
    let video = computer.video_gigabytes.unwrap_or(0.0);
    if gigabytes <= video * 0.85 {
        "Fits"
    } else if gigabytes <= video + computer.memory_gigabytes * 0.5 {
        "Partly on CPU"
    } else {
        "Won’t fit"
    }
}

fn speech_models(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".bin") && !n.contains("silero"))
        .collect();
    names.sort();
    names
}

fn ollama() -> Result<Ollama, String> {
    Ollama::new(String::new())
}

#[tauri::command]
pub async fn models(state: State<'_, App>) -> Result<Models, String> {
    let ollama = ollama()?;
    let computer = computer();
    let scores: Vec<Score> = serde_json::from_str(BENCHMARK).map_err(|e| e.to_string())?;
    let mut installed = Vec::new();
    for model in ollama.models().await? {
        let info = ollama.info(&model.name).await.unwrap_or_default();
        let gigabytes = model.size as f64 / 1e9;
        let score = scores.iter().find(|s| s.model == model.name);
        installed.push(Model {
            gigabytes,
            quantization: model.details.quantization_level,
            license: info.license,
            fit: fit_of(gigabytes, &computer),
            benchmark: score.map(|s| {
                format!(
                    "{} of {} tasks, {:.1} s",
                    s.passed, s.total, s.median_seconds
                )
            }),
            recommended: score.is_some_and(|s| s.recommended),
            name: model.name,
        });
    }
    Ok(Models {
        installed,
        computer,
        speech: speech_models(&state.models),
    })
}

fn model_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    let valid = !name.is_empty()
        && name.len() <= 200
        && !name.contains("..")
        && !name.contains("://")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c));
    if valid {
        Ok(name)
    } else {
        Err("That is not a model name".to_owned())
    }
}

#[tauri::command]
pub fn clipboard_model(app: AppHandle) -> Result<String, String> {
    let text = app.clipboard().read_text().map_err(|e| e.to_string())?;
    model_name(&text).map(str::to_owned)
}

#[tauri::command]
pub async fn pull(app: AppHandle, name: String) -> Result<(), String> {
    let name = model_name(&name)?;
    ollama()?
        .pull(name, |progress: Progress| {
            let _ = app.emit("pull", progress);
        })
        .await
}

#[tauri::command]
pub async fn delete_model(name: String) -> Result<(), String> {
    ollama()?.delete(model_name(&name)?).await
}

async fn newer(app: &AppHandle) -> Result<Option<Update>, String> {
    let failed = |e: tauri_plugin_updater::Error| format!("Could not check for updates: {e}");
    app.updater().map_err(failed)?.check().await.map_err(failed)
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    Ok(newer(&app).await?.map(|update| update.version))
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = newer(&app).await?.ok_or("Moonrise is already up to date")?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("Could not install the update: {e}"))
}

#[derive(Serialize)]
pub struct Health {
    microphone: bool,
    ollama: bool,
    planner: bool,
    speech: bool,
    voice_detector: bool,
    hotkey: bool,
    models_folder: String,
}

#[tauri::command]
pub async fn health(app: AppHandle, state: State<'_, App>) -> Result<Health, String> {
    let config = state.config()?;
    let installed = ollama()?.models().await;
    Ok(Health {
        microphone: Recorder::available(),
        ollama: installed.is_ok(),
        planner: installed.is_ok_and(|m| m.iter().any(|m| m.name == config.planner_model)),
        speech: state.models.join(&config.speech_model).is_file(),
        voice_detector: state.models.join("ggml-silero-v6.2.0.bin").is_file(),
        hotkey: app.global_shortcut().is_registered(crate::TALK),
        models_folder: state.models.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_cannot_be_paths_or_addresses() {
        assert!(model_name(" hf.co/a/B-GGUF:Q4_K_M ").is_ok());
        for bad in ["", "a b", "http://x/y", "../x", "a;b", "x\ny"] {
            assert!(model_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn fit_depends_on_the_computer() {
        let computer = Computer {
            video_gigabytes: Some(8.0),
            memory_gigabytes: 32.0,
        };
        assert_eq!(fit_of(6.6, &computer), "Fits");
        assert_eq!(fit_of(17.0, &computer), "Partly on CPU");
        assert_eq!(fit_of(40.0, &computer), "Won’t fit");
    }

    #[test]
    fn the_shipped_benchmark_parses() {
        let scores: Vec<Score> = serde_json::from_str(BENCHMARK).unwrap();
        assert!(scores.iter().any(|s| s.recommended));
    }
}

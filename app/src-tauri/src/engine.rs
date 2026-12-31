use std::sync::{Arc, Mutex};

use moonrise_adapters::executor::ExecutorProcess;
use moonrise_adapters::ollama::Ollama;
use moonrise_adapters::store::{Config, Store};
use moonrise_core::{Engine, Settings, View};
use moonrise_domain::policy::Consent;
use moonrise_domain::router::memory;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Notify, mpsc};

use crate::commands::App;

pub enum Command {
    Listen,
    Heard { text: String, seen: Option<u64> },
    Failed(String),
    Confirm { question: u64 },
    Pick { number: usize, question: u64 },
    Cancel,
    Configure(Box<Config>),
}

#[derive(Clone)]
pub struct Handle {
    sender: mpsc::UnboundedSender<Command>,
    stop: Arc<Notify>,
    shown: Arc<Mutex<View>>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        if self.sender.send(command).is_err() {
            eprintln!("the engine has stopped");
        }
    }

    pub fn stop(&self) {
        self.stop.notify_one();
    }

    pub fn view(&self) -> View {
        self.shown.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

fn settings(config: &Config) -> Settings {
    Settings {
        permissions: config.permissions.clone(),
        folder: config.folder.clone(),
    }
}

type Running = Engine<Ollama, ExecutorProcess, Store>;

async fn run(engine: &mut Running, command: Command, app: &AppHandle) {
    match command {
        Command::Listen => engine.listen(),
        Command::Heard { text, seen } => match memory(&text) {
            Some(said) => {
                let reply = app.state::<App>().recollect(app, said);
                engine.tell(&reply.unwrap_or_else(|reason| reason)).await;
            }
            None => engine.heard(&text, seen).await,
        },
        Command::Failed(reason) => {
            let _ = app.emit("view", View::new(moonrise_core::Orb::Error, &reason));
        }
        Command::Confirm { question } => engine.confirm(Consent::Click, Some(question)).await,
        Command::Pick { number, question } => engine.pick(number, Some(question)).await,
        Command::Cancel => engine.cancel(),
        Command::Configure(config) => {
            engine.planner_mut().model = config.planner_model.clone();
            engine.planner_mut().preferences = config.preferences.clone();
            engine.planner_mut().claude = config.claude;
            engine.settings = settings(&config);
        }
    }
}

pub fn start(
    app: AppHandle,
    config: Config,
    audit: Store,
    executor_path: std::path::PathBuf,
) -> Result<Handle, String> {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let stop = Arc::new(Notify::new());
    let shown = Arc::new(Mutex::new(View::idle()));
    let handle = Handle {
        sender,
        stop: stop.clone(),
        shown: shown.clone(),
    };
    let mut planner = Ollama::new(config.planner_model.clone())?;
    planner.preferences = config.preferences.clone();
    planner.claude = config.claude;
    let stop_key = stop.clone();
    tauri::async_runtime::spawn(async move {
        let mut executor = ExecutorProcess::new(executor_path, move || stop_key.notify_one());
        if let Err(reason) = executor.start() {
            eprintln!("{reason}");
        }
        let window = app.clone();
        let mut engine = Engine::new(
            planner,
            executor,
            audit,
            settings(&config),
            move |view: View| {
                if let Ok(mut current) = shown.lock() {
                    *current = view.clone();
                }
                if let Err(error) = window.emit("view", view) {
                    eprintln!("could not update the orb: {error}");
                }
            },
        );
        loop {
            let interrupted = tokio::select! {
                biased;
                () = stop.notified() => true,
                command = receiver.recv() => {
                    let Some(command) = command else { break };
                    tokio::select! {
                        biased;
                        () = stop.notified() => true,
                        () = run(&mut engine, command, &app) => false,
                    }
                }
            };
            if let Some(spent) = engine.planner_mut().take_spent()
                && let Err(reason) = app.state::<App>().spend(&spent)
            {
                eprintln!("could not count the usage: {reason}");
            }
            if interrupted {
                while receiver.try_recv().is_ok() {}
                engine.stopped();
                if let Err(reason) = engine.executor_mut().restart() {
                    eprintln!("{reason}");
                }
            }
        }
    });
    Ok(handle)
}

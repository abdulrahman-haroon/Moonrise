use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use ishara_adapters::speech::{Recorder, Transcriber};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::engine::{Command, Handle};

enum Message {
    Press,
    Release,
    Discard,
    Model(String),
}

#[derive(Clone, Serialize)]
struct Mic {
    active: bool,
    level: f32,
}

#[derive(Clone)]
pub struct Voice(mpsc::Sender<Message>);

impl Voice {
    fn send(&self, message: Message) {
        if self.0.send(message).is_err() {
            eprintln!("the microphone thread has stopped");
        }
    }

    pub fn press(&self) {
        self.send(Message::Press);
    }

    pub fn release(&self) {
        self.send(Message::Release);
    }

    pub fn discard(&self) {
        self.send(Message::Discard);
    }

    pub fn use_model(&self, model: String) {
        self.send(Message::Model(model));
    }
}

fn mic(app: &AppHandle, active: bool, level: f32) {
    let _ = app.emit("mic", Mic { active, level });
}

pub fn start(app: AppHandle, engine: Handle, folder: PathBuf, mut model: String) -> Voice {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut transcriber: Option<Transcriber> = None;
        let mut recording: Option<(Recorder, Option<u64>)> = None;
        for message in receiver {
            match message {
                Message::Model(next) => {
                    if next != model {
                        model = next;
                        transcriber = None;
                    }
                }
                Message::Press if recording.is_none() => {
                    let seen = engine.view().question;
                    let window = app.clone();
                    match Recorder::start(move |level| mic(&window, true, level)) {
                        Ok(recorder) => {
                            recording = Some((recorder, seen));
                            engine.send(Command::Listen);
                            mic(&app, true, 0.0);
                        }
                        Err(reason) => engine.send(Command::Failed(reason)),
                    }
                }
                Message::Press => {}
                Message::Discard => {
                    recording = None;
                    mic(&app, false, 0.0);
                }
                Message::Release => {
                    let Some((recorder, seen)) = recording.take() else {
                        continue;
                    };
                    let audio = recorder.finish();
                    mic(&app, false, 0.0);
                    if transcriber.is_none() {
                        transcriber = match Transcriber::load(&folder, &model) {
                            Ok(loaded) => Some(loaded),
                            Err(reason) => {
                                engine.send(Command::Failed(reason));
                                continue;
                            }
                        };
                    }
                    if let Some(transcriber) = &transcriber {
                        match transcriber.transcribe(&audio) {
                            Ok(text) => engine.send(Command::Heard { text, seen }),
                            Err(reason) => engine.send(Command::Failed(reason)),
                        }
                    }
                }
            }
        }
    });
    Voice(sender)
}

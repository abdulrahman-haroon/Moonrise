use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use moonrise_adapters::speech::{Recorder, Segmenter, Transcriber, loudness, wake_hint};
use moonrise_core::{Orb, View};
use moonrise_domain::router::{Control, Route, route, trails_off, wake};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::engine::{Command, Handle};

const TICK: Duration = Duration::from_millis(100);
const FOLLOW_UP: Duration = Duration::from_secs(8);
const REOPEN: Duration = Duration::from_secs(5);

enum Message {
    Press,
    Release,
    Discard,
    Model(String),
    Microphone(String),
    Wake(Option<String>),
    Mute(bool),
    Speaking(bool),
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

    pub fn use_microphone(&self, microphone: String) {
        self.send(Message::Microphone(microphone));
    }

    pub fn wake_for(&self, name: Option<String>) {
        self.send(Message::Wake(name));
    }

    pub fn mute(&self, muted: bool) {
        self.send(Message::Mute(muted));
    }

    pub fn speaking(&self, on: bool) {
        self.send(Message::Speaking(on));
    }
}

fn mic(app: &AppHandle, active: bool, level: f32) {
    let _ = app.emit("mic", Mic { active, level });
}

struct Listener {
    app: AppHandle,
    engine: Handle,
    folder: PathBuf,
    model: String,
    microphone: String,
    transcriber: Option<Transcriber>,
    recording: Option<(Recorder, Option<u64>)>,
    name: Option<String>,
    ears: Option<(Recorder, Segmenter)>,
    check_ears_at: Instant,
    deaf_reported: bool,
    muted: bool,
    speaking: bool,
    attending: Option<Instant>,
    half: Option<String>,
    shown: View,
}

fn load<'a>(
    slot: &'a mut Option<Transcriber>,
    folder: &Path,
    model: &str,
) -> Result<&'a Transcriber, String> {
    let loaded = match slot.take() {
        Some(loaded) => loaded,
        None => Transcriber::load(folder, model)?,
    };
    Ok(slot.insert(loaded))
}

impl Listener {
    fn transcribe(&mut self, audio: &[f32], hint: &str) -> Result<String, String> {
        load(&mut self.transcriber, &self.folder, &self.model)?.transcribe(audio, hint)
    }

    fn attend(&mut self, on: bool) {
        if on || self.attending.is_some() {
            let _ = self.app.emit("attending", on);
        }
        self.attending = on.then(|| Instant::now() + FOLLOW_UP);
    }

    fn handle(&mut self, message: Message) {
        self.check_ears_at = Instant::now();
        match message {
            Message::Model(next) => {
                if next != self.model {
                    self.model = next;
                    self.transcriber = None;
                }
            }
            Message::Microphone(next) => {
                if next != self.microphone {
                    self.microphone = next;
                    self.ears = None;
                }
            }
            Message::Wake(name) => self.name = name,
            Message::Mute(muted) => self.muted = muted,
            Message::Speaking(on) => self.speaking = on,
            Message::Press if self.recording.is_none() => {
                let seen = self.engine.view().question;
                let window = self.app.clone();
                match Recorder::start(&self.microphone, move |level| mic(&window, true, level)) {
                    Ok(recorder) => {
                        self.attend(false);
                        self.half = None;
                        self.recording = Some((recorder, seen));
                        self.engine.send(Command::Listen);
                        mic(&self.app, true, 0.0);
                    }
                    Err(reason) => self.engine.send(Command::Failed(reason)),
                }
            }
            Message::Press => {}
            Message::Discard => {
                self.recording = None;
                mic(&self.app, false, 0.0);
            }
            Message::Release => {
                let Some((recorder, seen)) = self.recording.take() else {
                    return;
                };
                let audio = recorder.finish();
                mic(&self.app, false, 0.0);
                match self.transcribe(&audio, "") {
                    Ok(text) => self.engine.send(Command::Heard { text, seen }),
                    Err(reason) => self.engine.send(Command::Failed(reason)),
                }
            }
        }
    }

    fn glimpsed(&mut self, audio: &[f32]) {
        let Some(name) = self.name.clone() else {
            return;
        };
        match self.transcribe(audio, &wake_hint(&name)) {
            Ok(text) if wake(&text, &name).is_some() => self.attend(true),
            Ok(_) => {}
            Err(reason) => self.engine.send(Command::Failed(reason)),
        }
    }

    fn overheard(&mut self, audio: &[f32]) {
        let Some(name) = self.name.clone() else {
            return;
        };
        let text = match self.transcribe(audio, &wake_hint(&name)) {
            Ok(text) if !text.is_empty() => text,
            Ok(_) => return,
            Err(reason) => return self.engine.send(Command::Failed(reason)),
        };
        let busy = matches!(self.engine.view().state, Orb::Thinking | Orb::Executing);
        let said = match wake(&text, &name) {
            Some(rest) => rest,
            None if self.attending.is_some() && !busy => {
                let answer = matches!(route(&text), Route::Control(_));
                if !answer && self.half.is_none() && text.split_whitespace().count() < 2 {
                    return;
                }
                text
            }
            None => return,
        };
        if said.is_empty() {
            self.attend(true);
            return;
        }
        let said = match self.half.take() {
            Some(half) => format!("{half} {said}"),
            None => said,
        };
        if let Some(half) = trails_off(&said) {
            self.half = Some(half.to_owned());
            self.attend(true);
            return;
        }
        self.attend(false);
        if route(&said) == Route::Control(Control::Stop) {
            self.engine.stop();
        } else {
            self.engine.send(Command::Heard {
                text: said,
                seen: None,
            });
        }
    }

    fn check_ears(&mut self) {
        self.check_ears_at = Instant::now() + REOPEN;
        if self.ears.as_ref().is_some_and(|(r, _)| r.stale()) {
            self.ears = None;
        }
        if self.ears.is_some() {
            return;
        }
        match Recorder::start(&self.microphone, |_| {}) {
            Ok(recorder) => {
                self.ears = Some((recorder, Segmenter::default()));
                self.deaf_reported = false;
                if let Err(reason) = load(&mut self.transcriber, &self.folder, &self.model) {
                    self.engine.send(Command::Failed(reason));
                }
            }
            Err(reason) if !self.deaf_reported => {
                self.deaf_reported = true;
                self.engine.send(Command::Failed(reason));
            }
            Err(_) => {}
        }
    }

    fn tick(&mut self) {
        if self.name.is_none() || self.muted {
            self.ears = None;
            self.attend(false);
        } else if Instant::now() >= self.check_ears_at {
            self.check_ears();
        }
        let deaf = self.recording.is_some() || self.speaking;
        let mut heard = Vec::new();
        let mut opening = None;
        if let Some((recorder, segmenter)) = &mut self.ears {
            let audio = recorder.drain();
            if self.attending.is_some() && !deaf {
                let _ = self.app.emit("level", loudness(&audio));
            }
            if deaf {
                segmenter.clear();
            } else {
                heard = segmenter.push(&audio);
                if self.attending.is_none() {
                    opening = segmenter.glimpse().map(<[f32]>::to_vec);
                }
            }
        }
        if let Some(audio) = opening {
            self.glimpsed(&audio);
        }
        for utterance in heard {
            self.overheard(&utterance);
        }
        let view = self.engine.view();
        if view != self.shown {
            if self.ears.is_some() && matches!(view.state, Orb::Replying | Orb::Done) {
                self.attend(true);
            }
            self.shown = view;
        }
        let talking = self.ears.as_ref().is_some_and(|(_, s)| s.talking());
        if !talking && self.attending.is_some_and(|until| Instant::now() > until) {
            self.attend(false);
            if let Some(text) = self.half.take() {
                self.engine.send(Command::Heard { text, seen: None });
            }
        }
    }
}

pub fn start(app: AppHandle, engine: Handle, folder: PathBuf, model: String) -> Voice {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut listener = Listener {
            app,
            engine,
            folder,
            model,
            microphone: String::new(),
            transcriber: None,
            recording: None,
            name: None,
            ears: None,
            check_ears_at: Instant::now(),
            deaf_reported: false,
            muted: false,
            speaking: false,
            attending: None,
            half: None,
            shown: View::default(),
        };
        loop {
            match receiver.recv_timeout(TICK) {
                Ok(message) => listener.handle(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            listener.tick();
        }
    });
    Voice(sender)
}

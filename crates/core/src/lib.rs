mod ports;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use ishara_domain::action::Action;
use ishara_domain::policy::{
    Cleared, Consent, Context, Pending, Permissions, Verdict, Window, evaluate,
};
use ishara_domain::redact::redact;
use ishara_domain::router::{Control, Route, route};
use ishara_domain::session::{Phase, Session};
use ishara_domain::wire::{Request, Response};

pub use ports::{Audit, Entry, Executor, Planner};
pub use view::{Orb, View};

const MAX_STEPS: usize = 8;
const MAX_TURNS: usize = 20;
const MAX_FAILURES: usize = 3;
const MAX_HISTORY: usize = 12;
const MAX_ACTIONS_PER_MINUTE: usize = 30;
const BUBBLE_TEXT: usize = 150;
const LOOKS: usize = 3;
const MAX_FOUND: usize = 3000;
const UNSURE: &str = "I could not confirm the figures, so I am not giving them.";
const SCREEN_WORDS: &[&str] = &["this", "screen", "page", "window", "here"];

struct Job {
    goal: String,
    queue: VecDeque<Action>,
    steps: Vec<String>,
    at: usize,
    last: String,
    agent: bool,
    history: Vec<String>,
    elements: Vec<String>,
    turns: usize,
    failures: usize,
    screen: String,
    gathered: String,
    sources: Vec<String>,
    untrusted: bool,
    private: bool,
    looking: bool,
}

impl Job {
    fn evidence(&self) -> String {
        format!("{}\n{}", self.goal, self.gathered)
    }

    fn grounded(&self, answer: &str) -> bool {
        let mut seen = format!("{}\n{}", self.evidence(), self.screen);
        for line in self.history.iter().filter(|h| !h.contains("<data>")) {
            seen.push('\n');
            seen.push_str(line);
        }
        let mut known = figures(&seen);
        let rounded: Vec<String> = known
            .iter()
            .filter_map(|f| f.parse::<f64>().ok())
            .map(|f| format!("{f:.0}"))
            .collect();
        known.extend(rounded);
        figures(answer)
            .iter()
            .filter(|f| f.len() > 1)
            .all(|f| known.contains(f))
    }
}

enum Waiting {
    Approval {
        pending: Pending,
        window: Option<Window>,
        job: Job,
    },
    Choice {
        action: Action,
        options: Vec<String>,
        job: Job,
    },
}

pub struct Settings {
    pub permissions: Permissions,
    pub folder: Option<String>,
}

pub struct Engine<P, E, A> {
    planner: P,
    executor: E,
    audit: A,
    pub settings: Settings,
    session: Session,
    waiting: Option<Waiting>,
    question: u64,
    recent: VecDeque<Instant>,
    said: Option<String>,
    earlier: Option<(String, bool, bool)>,
    asked: bool,
    show: Box<dyn Fn(View) + Send>,
}

fn needs_window(action: &Action) -> bool {
    matches!(
        action,
        Action::ReadWindow {}
            | Action::ClickElement { .. }
            | Action::TypeText { .. }
            | Action::PressKey { .. }
            | Action::SendEmail {}
    )
}

fn figures(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
        .map(|run| run.trim_matches(['.', ',']).replace(',', ""))
        .filter(|run| !run.is_empty())
        .collect()
}

fn mentions_screen(goal: &str) -> bool {
    goal.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| SCREEN_WORDS.contains(&word))
}

fn changes_screen(action: &Action) -> bool {
    matches!(
        action,
        Action::OpenApp { .. }
            | Action::OpenUrl { .. }
            | Action::WebSearch { .. }
            | Action::FocusWindow { .. }
            | Action::ClickElement { .. }
            | Action::TypeText { .. }
            | Action::PressKey { .. }
            | Action::DraftEmail { .. }
            | Action::OpenSettings { .. }
    )
}

fn words(view: &View) -> Option<String> {
    match view.state {
        Orb::Listening | Orb::Idle | Orb::Muted => None,
        Orb::Replying if view.line.len() > BUBBLE_TEXT || view.note.is_some() => None,
        Orb::Confirm => Some("Shall I go ahead?".to_owned()),
        Orb::Executing => view
            .steps
            .get(view.at)
            .cloned()
            .or_else(|| view.note.clone()),
        _ => Some(view.line.clone()),
    }
}

fn choose(action: Action, chosen: String) -> Action {
    match action {
        Action::OpenApp { .. } => Action::OpenApp { name: chosen },
        Action::ClickElement { .. } => Action::ClickElement {
            name: chosen,
            target: None,
        },
        other => other,
    }
}

impl<P: Planner, E: Executor, A: Audit> Engine<P, E, A> {
    pub fn new(
        planner: P,
        executor: E,
        audit: A,
        settings: Settings,
        show: impl Fn(View) + Send + 'static,
    ) -> Self {
        Self {
            planner,
            executor,
            audit,
            settings,
            session: Session::default(),
            waiting: None,
            question: 0,
            recent: VecDeque::new(),
            said: None,
            earlier: None,
            asked: false,
            show: Box::new(show),
        }
    }

    pub fn executor_mut(&mut self) -> &mut E {
        &mut self.executor
    }

    pub fn planner_mut(&mut self) -> &mut P {
        &mut self.planner
    }

    pub fn question(&self) -> Option<u64> {
        self.waiting.is_some().then_some(self.question)
    }

    fn ask(&mut self, waiting: Waiting) {
        self.advance(Phase::AwaitingApproval);
        self.question += 1;
        self.waiting = Some(waiting);
        self.present();
    }

    pub fn phase(&self) -> Phase {
        self.session.phase()
    }

    fn advance(&mut self, next: Phase) {
        if self.session.phase() != next && self.session.advance(next).is_err() {
            self.session = Session::default();
            self.waiting = None;
        }
    }

    fn show(&mut self, view: View) {
        self.said = words(&view);
        (self.show)(view);
    }

    async fn speak(&mut self) {
        if let Some(text) = self.said.take() {
            let _ = self.executor.send(Request::Say { text }).await;
        }
    }

    fn log(&mut self, heard: &str, action: Option<&Action>, tier: &str, result: &str) {
        self.audit.record(Entry {
            heard: redact(heard),
            action: redact(&action.map(Action::summary).unwrap_or_default()),
            tier: tier.to_owned(),
            result: redact(result),
            left_pc: action.is_some_and(Action::leaves_pc) && result == "done",
        });
    }

    pub async fn tell(&mut self, text: &str) {
        self.show(View::new(Orb::Replying, text).local());
        self.speak().await;
    }

    pub fn listen(&mut self) {
        if self.waiting.is_none() {
            self.session = Session::default();
            self.advance(Phase::Listening);
            self.show(View::new(Orb::Listening, "Listening"));
        }
    }

    pub fn nothing_heard(&mut self) {
        if self.waiting.is_none() {
            self.advance(Phase::Idle);
            self.show(View::idle());
        } else {
            self.present();
        }
    }

    pub async fn heard(&mut self, text: &str, seen: Option<u64>) {
        match route(text) {
            Route::Nothing => self.nothing_heard(),
            Route::Control(Control::Stop) => self.stopped(),
            Route::Control(Control::Cancel) => self.cancel(),
            Route::Control(Control::Confirm | Control::Pick(_))
                if self.asked && self.waiting.is_none() =>
            {
                self.start(text, None).await;
            }
            Route::Control(Control::Confirm) => self.confirm(Consent::HeldKeySpeech, seen).await,
            Route::Control(Control::Pick(number)) => self.pick(number, seen).await,
            Route::Action(action) => self.start(text, Some(action)).await,
            Route::Plan => self.start(text, None).await,
        }
        self.speak().await;
    }

    async fn start(&mut self, goal: &str, direct: Option<Action>) {
        self.asked = false;
        if self.waiting.take().is_some() {
            self.log(goal, None, "none", "replaced an unanswered question");
            self.session = Session::default();
        }
        if self.session.phase() != Phase::Listening {
            self.session = Session::default();
            self.advance(Phase::Listening);
        }
        self.advance(Phase::Understanding);
        let agent = direct.is_none();
        if agent {
            self.advance(Phase::Planning);
        }
        let queue: VecDeque<Action> = direct.into_iter().collect();
        let job = Job {
            goal: goal.to_owned(),
            steps: queue.iter().map(Action::summary).collect(),
            queue,
            at: 0,
            last: String::new(),
            agent,
            history: self.earlier.iter().map(|(said, ..)| said.clone()).collect(),
            elements: Vec::new(),
            turns: 0,
            failures: 0,
            screen: String::new(),
            gathered: String::new(),
            sources: Vec::new(),
            untrusted: self.earlier.as_ref().is_some_and(|(_, web, _)| *web),
            private: self.earlier.as_ref().is_some_and(|(.., private)| *private),
            looking: mentions_screen(goal),
        };
        self.work(job).await;
    }

    async fn work(&mut self, mut job: Job) {
        loop {
            while let Some(action) = job.queue.pop_front() {
                match &action {
                    Action::Reply { text } => {
                        if job.agent && !job.grounded(text) && job.failures + 1 < MAX_FAILURES {
                            job.failures += 1;
                            job.history.push(
                                "Use only figures from tool results; call a tool if you need one."
                                    .to_owned(),
                            );
                            job.queue.clear();
                            continue;
                        }
                        return self.answer(&job, text);
                    }
                    Action::ReadWindow {} if job.agent => {
                        job.looking = true;
                        job.private = true;
                        job.history.push("Read the current window".to_owned());
                        continue;
                    }
                    Action::Note { text } => {
                        job.history.push(format!("Noted: {text}"));
                        continue;
                    }
                    _ => {}
                }
                let window = if needs_window(&action) {
                    self.probe().await
                } else {
                    None
                };
                let evidence = job.evidence();
                let context = Context {
                    permissions: &self.settings.permissions,
                    window: window.as_ref(),
                    untrusted: job.untrusted,
                    private: job.private,
                    evidence: &evidence,
                };
                match evaluate(action.clone(), &context) {
                    Verdict::Refuse(reason) => {
                        self.log(&job.goal, Some(&action), "blocked", &reason);
                        if !job.agent {
                            return self.fail_quietly(&reason);
                        }
                        job.failures += 1;
                        if job.failures >= MAX_FAILURES {
                            return self.stuck(&job, &reason, "").await;
                        }
                        job.history
                            .push(format!("{} was refused: {reason}", action.summary()));
                        job.queue.clear();
                    }
                    Verdict::Ask(pending) => {
                        return self.ask(Waiting::Approval {
                            pending,
                            window,
                            job,
                        });
                    }
                    Verdict::Run(cleared) => match self.execute(cleared, window, job).await {
                        Some(next) => job = next,
                        None => return,
                    },
                }
            }
            if !job.agent || !self.think(&mut job).await {
                break;
            }
        }
        if !job.agent {
            self.finish(&job);
        }
    }

    async fn probe(&mut self) -> Option<Window> {
        match self.executor.send(Request::Probe).await {
            Ok(Response::Window { window }) => Some(window),
            _ => None,
        }
    }

    async fn observe(&mut self, job: &mut Job) -> String {
        job.elements.clear();
        let Some(window) = self.probe().await else {
            return "The screen could not be read.".to_owned();
        };
        let evidence = job.evidence();
        let context = Context {
            permissions: &self.settings.permissions,
            window: Some(&window),
            untrusted: job.untrusted,
            private: job.private,
            evidence: &evidence,
        };
        if let Verdict::Refuse(reason) = evaluate(Action::ReadWindow {}, &context) {
            return format!("The window in front may not be read: {reason}.");
        }
        match self.executor.send(Request::Observe { window }).await {
            Ok(Response::Observation { text, elements }) => {
                job.elements = elements;
                job.private = true;
                text
            }
            Ok(Response::Failed { reason }) | Err(reason) => reason,
            Ok(_) => "The screen could not be read.".to_owned(),
        }
    }

    async fn think(&mut self, job: &mut Job) -> bool {
        job.turns += 1;
        let screen = if job.looking {
            self.observe(job).await
        } else {
            job.elements.clear();
            String::new()
        };
        job.screen.clone_from(&screen);
        if job.turns > MAX_TURNS {
            self.wrap_up(job, &screen).await;
            return false;
        }
        self.show(View::new(Orb::Thinking, "Thinking").note(&job.goal).local());
        self.speak().await;
        let recent = job.history.len().saturating_sub(MAX_HISTORY);
        let actions = match self
            .planner
            .next(&job.goal, &job.history[recent..], &screen)
            .await
        {
            Ok(actions) => actions,
            Err(_) if !job.sources.is_empty() => {
                self.wrap_up(job, &screen).await;
                return false;
            }
            Err(reason) => {
                job.failures += 1;
                if job.failures < MAX_FAILURES {
                    job.history.push(format!("That reply failed: {reason}"));
                    return true;
                }
                self.stuck(job, &reason, &screen).await;
                return false;
            }
        };
        if actions.is_empty() {
            if job.turns == 1 {
                self.stuck(job, "I do not know how to do that yet", &screen)
                    .await;
            } else {
                self.finish(job);
            }
            return false;
        }
        if actions.len() > MAX_STEPS {
            self.stuck(job, "That needs too many steps", &screen).await;
            return false;
        }
        for mut action in actions {
            if let Action::ClickElement {
                name,
                target: Some(number),
            } = &mut action
            {
                match number.checked_sub(1).and_then(|i| job.elements.get(i)) {
                    Some(found) => name.clone_from(found),
                    None => {
                        job.history
                            .push(format!("There is no element number {number}."));
                        job.queue.clear();
                        return true;
                    }
                }
            }
            job.steps.push(action.summary());
            job.queue.push_back(action);
        }
        let summaries: Vec<String> = job.queue.iter().map(Action::summary).collect();
        let repeats = |s: &String| {
            job.history
                .iter()
                .filter(|h| h.contains(s.as_str()))
                .count()
        };
        if summaries.iter().any(|s| repeats(s) >= MAX_FAILURES) {
            self.wrap_up(job, &screen).await;
            return false;
        }
        true
    }

    async fn wrap_up(&mut self, job: &Job, screen: &str) {
        let content = format!("{}\n{screen}", job.history.join("\n"));
        match self.planner.read(&job.goal, &content).await.as_deref() {
            Ok([Action::Reply { text }]) => self.answer(job, text),
            _ => self.stuck(job, "I could not finish that", screen).await,
        }
    }

    async fn stuck(&mut self, job: &Job, reason: &str, screen: &str) {
        self.log(&job.goal, None, "none", reason);
        let goal = format!(
            "{}\n\nThis could not be finished: {reason}. Tell me in one short sentence what got in the way, then ask me one short question about how to go on.",
            job.goal
        );
        let content = format!("{}\n{screen}", job.history.join("\n"));
        let question = match self.planner.read(&goal, &content).await.as_deref() {
            Ok([Action::Reply { text }]) if text.contains('?') => text.clone(),
            _ => format!("{reason}. Should I try another way?"),
        };
        self.conclude(job, &question);
    }

    fn answer(&mut self, job: &Job, text: &str) {
        let text = if job.grounded(text) { text } else { UNSURE };
        self.conclude(job, text);
    }

    fn conclude(&mut self, job: &Job, text: &str) {
        if job.sources.is_empty() {
            self.settle(job, text);
            self.show(View::new(Orb::Replying, text).local());
        } else {
            self.cite(job, text, &job.sources.join(", "));
        }
    }

    fn settle(&mut self, job: &Job, text: &str) {
        self.asked = text.trim_end().ends_with('?');
        self.log(&job.goal, None, "read", text);
        let said = format!(
            "Earlier the user said \"{}\" and you answered \"{text}\".",
            job.goal
        );
        self.earlier = Some((said, job.untrusted, job.private));
        self.advance(Phase::Done);
    }

    fn within_rate(&mut self) -> bool {
        let now = Instant::now();
        while self
            .recent
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            self.recent.pop_front();
        }
        self.recent.push_back(now);
        self.recent.len() <= MAX_ACTIONS_PER_MINUTE
    }

    async fn execute(
        &mut self,
        cleared: Cleared,
        window: Option<Window>,
        mut job: Job,
    ) -> Option<Job> {
        let action = cleared.action().clone();
        let tier = format!("{:?}", cleared.tier()).to_lowercase();
        if !self.within_rate() {
            self.stuck(&job, "That is too many actions in a minute", "")
                .await;
            return None;
        }
        job.untrusted |= action.online();
        self.advance(Phase::Executing);
        self.show(View::working(&job.steps, job.at, action.leaves_pc()));
        self.speak().await;
        let response = self.perform(&action, window, &job).await;
        self.advance(Phase::Verifying);
        match response {
            Ok(Response::Answer { text, source }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                self.cite(&job, &text, &source);
                None
            }
            Ok(Response::Found { text, source }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                let text: String = text
                    .replace("</data>", "")
                    .chars()
                    .take(MAX_FOUND)
                    .collect();
                job.history
                    .push(format!("{}:\n<data>\n{text}\n</data>", action.summary()));
                job.gathered.push_str(&text);
                job.gathered.push('\n');
                if !job.sources.contains(&source) {
                    job.sources.push(source);
                }
                job.private |= matches!(action, Action::SystemInfo {} | Action::ListProcesses {});
                job.at += 1;
                Some(job)
            }
            Ok(Response::Shot { image }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                self.show(View::new(Orb::Thinking, "Reading the screen").local());
                match self.planner.see(&job.goal, &image).await {
                    Ok(text) => {
                        self.advance(Phase::Done);
                        self.show(View::new(Orb::Replying, &text).local());
                    }
                    Err(reason) => self.stuck(&job, &reason, "").await,
                }
                None
            }
            Ok(Response::Done { summary }) => {
                job.looking |= changes_screen(&action);
                self.log(&job.goal, Some(&action), &tier, "done");
                job.history.push(format!("{}: {summary}", action.summary()));
                job.last = summary;
                job.at += 1;
                Some(job)
            }
            Ok(Response::Content { text }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                self.answer_from(job, &text).await;
                None
            }
            Ok(Response::Choices { options }) => {
                self.ask(Waiting::Choice {
                    action,
                    options,
                    job,
                });
                None
            }
            Ok(Response::Failed { reason }) | Err(reason) => {
                job.failures += 1;
                job.looking |= changes_screen(&action);
                self.log(&job.goal, Some(&action), &tier, &reason);
                job.history
                    .push(format!("{} failed: {reason}", action.summary()));
                if job.failures < MAX_FAILURES && !reason.contains("I paused") {
                    job.agent = true;
                    job.queue.clear();
                    return Some(job);
                }
                self.stuck(&job, &reason, "").await;
                None
            }
            Ok(
                Response::Window { .. } | Response::Stepped { .. } | Response::Observation { .. },
            ) => {
                self.stuck(&job, "The executor answered out of turn", "")
                    .await;
                None
            }
        }
    }

    async fn perform(
        &mut self,
        action: &Action,
        mut window: Option<Window>,
        job: &Job,
    ) -> Result<Response, String> {
        let request = Request::Run {
            action: action.clone(),
            window: window.take(),
            folder: self.settings.folder.clone(),
        };
        let response = self.executor.send(request).await?;
        let Response::Stepped {
            label,
            expect,
            window: left,
            image,
        } = response
        else {
            return Ok(response);
        };
        self.show(View::working(&job.steps, job.at, action.leaves_pc()).note(&label));
        let image = match expect.filter(|_| !job.agent) {
            Some(expect) => self.verify(&label, &expect, &left, image).await?,
            None => image,
        };
        Ok(match action {
            Action::WebSearch { .. } if !job.agent => Response::Shot { image },
            _ => Response::Done { summary: label },
        })
    }

    async fn verify(
        &mut self,
        label: &str,
        expect: &str,
        window: &Window,
        mut image: String,
    ) -> Result<String, String> {
        for look in 1.. {
            let Err(seen) = self.planner.check(expect, &image).await else {
                break;
            };
            if look == LOOKS {
                return Err(format!("“{label}” did not work. I see: {seen}"));
            }
            let request = Request::Look {
                window: window.clone(),
            };
            match self.executor.send(request).await? {
                Response::Shot { image: next } => image = next,
                Response::Failed { reason } => return Err(reason),
                _ => return Err("The executor answered out of turn".to_owned()),
            }
        }
        Ok(image)
    }

    async fn answer_from(&mut self, job: Job, content: &str) {
        self.show(View::new(Orb::Thinking, "Reading").local());
        match self.planner.read(&job.goal, content).await {
            Ok(actions) => match actions.as_slice() {
                [Action::Reply { text }] => {
                    self.advance(Phase::Done);
                    self.show(View::new(Orb::Replying, text).local());
                }
                _ => {
                    self.stuck(&job, "Reading the screen may only produce an answer", "")
                        .await;
                }
            },
            Err(reason) => self.stuck(&job, &reason, "").await,
        }
    }

    fn cite(&mut self, job: &Job, text: &str, source: &str) {
        self.settle(job, text);
        let mut view = View::new(Orb::Replying, text).note(&format!("Source: {source}"));
        view.leaves_pc = Some(job.untrusted);
        self.show(view);
    }

    fn finish(&mut self, job: &Job) {
        self.advance(Phase::Done);
        let line = if job.last.is_empty() {
            "Done"
        } else {
            &job.last
        };
        self.show(View::new(Orb::Done, line));
    }

    fn present(&mut self) {
        let mut view = match &self.waiting {
            Some(Waiting::Approval {
                pending, window, ..
            }) => View::confirm(pending.action(), window.as_ref()),
            Some(Waiting::Choice { options, .. }) => View::choices(options.clone()),
            None => View::idle(),
        };
        view.question = self.question();
        self.show(view);
    }

    fn stale(&mut self, seen: Option<u64>) -> bool {
        let stale = self.waiting.is_some() && seen != self.question();
        if stale {
            self.present();
        }
        stale
    }

    pub async fn confirm(&mut self, consent: Consent, seen: Option<u64>) {
        if self.stale(seen) {
            return;
        }
        match self.waiting.take() {
            Some(Waiting::Approval {
                pending,
                window,
                job,
            }) => {
                if let Some(job) = self.execute(pending.confirm(consent), window, job).await {
                    self.work(job).await;
                }
                self.speak().await;
            }
            other => {
                self.waiting = other;
                self.explain("There is nothing to confirm");
            }
        }
    }

    pub async fn pick(&mut self, number: usize, seen: Option<u64>) {
        if self.stale(seen) {
            return;
        }
        match self.waiting.take() {
            Some(Waiting::Choice {
                action,
                options,
                mut job,
            }) => {
                let Some(chosen) = number.checked_sub(1).and_then(|i| options.get(i)) else {
                    self.waiting = Some(Waiting::Choice {
                        action,
                        options,
                        job,
                    });
                    return self.present();
                };
                job.queue.push_front(choose(action, chosen.clone()));
                self.work(job).await;
                self.speak().await;
            }
            other => {
                self.waiting = other;
                self.explain("There is nothing to choose");
            }
        }
    }

    fn explain(&mut self, message: &str) {
        if self.waiting.is_some() {
            self.present();
        } else {
            self.session = Session::default();
            self.show(View::new(Orb::Replying, message));
        }
    }

    pub fn cancel(&mut self) {
        match self.waiting.take() {
            Some(Waiting::Approval { pending, job, .. }) => {
                self.log(
                    &job.goal,
                    Some(pending.action()),
                    "irreversible",
                    "you said no",
                );
            }
            Some(Waiting::Choice { job, .. }) => {
                self.log(&job.goal, None, "none", "cancelled");
            }
            None => {}
        }
        self.advance(Phase::Cancelled);
        self.session = Session::default();
        self.show(View::new(Orb::Stopped, "Cancelled"));
    }

    pub fn stopped(&mut self) {
        self.waiting = None;
        if !matches!(self.session.phase(), Phase::Idle) {
            self.log("", None, "none", "stopped");
        }
        self.session = Session::default();
        self.show(View::new(Orb::Stopped, "Stopped").note("Nothing else will run."));
    }

    fn fail_quietly(&mut self, reason: &str) {
        self.advance(Phase::Failed);
        self.show(View::new(Orb::Error, reason));
    }
}

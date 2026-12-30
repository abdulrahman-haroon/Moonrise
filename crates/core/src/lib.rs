mod ports;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use moonrise_domain::action::Action;
use moonrise_domain::policy::{
    Cleared, Consent, Context, Pending, Permissions, Verdict, Window, evaluate, invented, offer,
};
use moonrise_domain::redact::redact;
use moonrise_domain::router::{Control, Route, route};
use moonrise_domain::session::{Phase, Session};
use moonrise_domain::wire::{Link, Request, Response};

pub use ports::{Audit, Entry, Executor, Outcome, Planner, Turn};
pub use view::{Orb, View};

const MAX_STEPS: usize = 8;
const MAX_TURNS: usize = 20;
const MAX_FAILURES: usize = 4;
const SPECIFIC: usize = 3;
const CONSTANTS: [&str; 10] = [
    "1024", "1609", "1609344", "254", "3048", "314159", "365", "453592", "621", "621371",
];
const MAX_REPEATS: usize = 3;
const MAX_GIVE_UPS: usize = 2;
const PATIENCE: Duration = Duration::from_secs(30);
const MAX_CONTEXT: usize = 14_000;
const MIN_CONTEXT: usize = 4_000;
const REMEMBERED: Duration = Duration::from_secs(600);
const RESULTS: &str = "\nNumbered results:\n";
const MAX_ACTIONS_PER_MINUTE: usize = 30;
const BUBBLE_TEXT: usize = 150;
const LOOKS: usize = 3;
const MAX_FOUND: usize = 3000;
const UNSEEN: &str = "Not done: that address was in no result, so it may not exist. For an earlier result use open_result or read_result with its number, otherwise search.";
const UNKNOWN: &str = "Not done: nobody gave that email address. Ask the user for it.";
const UNSURE: &str = "I could not confirm the figures, so I am not giving them.";
const SEEN: &str = "I see: ";

#[derive(Clone)]
struct Memory {
    turns: Vec<Turn>,
    links: Vec<Link>,
    untrusted: bool,
    private: bool,
    at: Instant,
}

struct Job {
    goal: String,
    queue: VecDeque<Action>,
    steps: Vec<String>,
    at: usize,
    last: String,
    agent: bool,
    history: Vec<Turn>,
    links: Vec<Link>,
    calls: Vec<String>,
    elements: Vec<String>,
    turns: usize,
    failures: usize,
    gave_up: usize,
    searched: bool,
    last_query: Option<String>,
    screen: String,
    clock: String,
    thought: Duration,
    sources: Vec<String>,
    untrusted: bool,
    private: bool,
    looking: bool,
}

impl Job {
    fn evidence(&self) -> String {
        let read = self.history.iter().filter_map(|turn| match turn {
            Turn::User(text)
            | Turn::Call {
                result: text,
                data: true,
                ..
            } => Some(text.as_str()),
            _ => None,
        });
        let links = self.links.iter().map(|link| link.url.as_str());
        read.chain(links).collect::<Vec<_>>().join("\n")
    }

    fn grounded(&self, answer: &str) -> bool {
        self.seen(answer, |figure| figure.len() > 1)
    }

    fn seen(&self, stated: &str, matters: impl Fn(&str) -> bool) -> bool {
        let read = self.history.iter().filter_map(|turn| match turn {
            Turn::User(text) => Some(text.as_str()),
            Turn::Call { result, .. } => result.split(RESULTS).next(),
            Turn::Reply(_) | Turn::Hint(_) => None,
        });
        let titles = self.links.iter().map(|link| link.title.as_str());
        let seen: Vec<&str> = read
            .chain(titles)
            .chain([self.screen.as_str(), self.clock.as_str()])
            .collect();
        let known = figures(&seen.join("\n"));
        figures(stated)
            .iter()
            .filter(|f| matters(f))
            .all(|f| known.contains(f) || known.iter().any(|k| rounds_to(k, f)))
    }

    fn context<'a>(
        &self,
        permissions: &'a Permissions,
        window: Option<&'a Window>,
        evidence: &'a str,
    ) -> Context<'a> {
        Context {
            permissions,
            window,
            untrusted: self.untrusted,
            private: self.private,
            evidence,
        }
    }

    fn result(&self, action: &Action) -> Option<(usize, &Link)> {
        let (Action::OpenUrl { url } | Action::ReadPage { url }) = action else {
            return None;
        };
        let found = self.links.iter().enumerate().find(|(_, l)| l.url == *url);
        found.map(|(i, link)| (i + 1, link))
    }

    fn describe(&self, action: &Action) -> String {
        match (action, self.result(action)) {
            (Action::ReadPage { .. }, Some((_, link))) => format!("Read “{}”", link.title),
            (_, Some((_, link))) => format!("Open “{}”", link.title),
            _ => action.summary(),
        }
    }

    fn resolve(&self, action: &mut Action) -> Result<(), String> {
        let link = |number: usize| {
            let link = number.checked_sub(1).and_then(|i| self.links.get(i));
            link.map(|link| link.url.clone())
                .ok_or_else(|| format!("There is no result number {number}."))
        };
        match action {
            Action::Calculate { expression }
                if !self.seen(expression, |figure| {
                    let digits = figure.replace('.', "");
                    let digits = digits.trim_matches('0');
                    digits.len() >= SPECIFIC && !CONSTANTS.contains(&digits)
                }) =>
            {
                return Err(
                    "A number in that sum was neither said nor read. Look it up first.".to_owned(),
                );
            }
            Action::Countdown { date }
                if date
                    .rsplit_once('-')
                    .and_then(|(rest, _)| rest.rsplit_once('-'))
                    .is_some_and(|(year, _)| !self.seen(year, |_| true)) =>
            {
                return Err(
                    "That year was neither said nor read. Give the date as MM-DD.".to_owned(),
                );
            }
            Action::OpenResult { number } => {
                *action = Action::OpenUrl {
                    url: link(*number)?,
                };
            }
            Action::ReadResult { number } => {
                let url = link(*number)?;
                if self
                    .links
                    .iter()
                    .any(|link| link.url == url && !link.readable)
                {
                    return Err(format!(
                        "Result {number} cannot be read in the background. Use open_result, or read_window if it is already open."
                    ));
                }
                *action = Action::ReadPage { url };
            }
            Action::ClickElement {
                name,
                target: Some(number),
            } => match number.checked_sub(1).and_then(|i| self.elements.get(i)) {
                Some(found) => name.clone_from(found),
                None => return Err(format!("There is no element number {number}.")),
            },
            _ => {}
        }
        Ok(())
    }

    fn record(&mut self, action: &Action, result: String, data: bool) {
        let action = match (action, self.result(action)) {
            (Action::ReadPage { .. }, Some((number, _))) => Action::ReadResult { number },
            (_, Some((number, _))) => Action::OpenResult { number },
            _ => action.clone(),
        };
        self.history.push(Turn::Call {
            action,
            result,
            data,
        });
    }

    fn reject(&mut self, action: &Action, reason: &str) {
        self.failures += 1;
        self.queue.clear();
        self.record(action, format!("Not done: {reason}"), false);
    }

    fn hint(&mut self, text: &str) {
        self.queue.clear();
        self.history.push(Turn::Hint(text.to_owned()));
    }

    fn found(&mut self, action: &Action, text: &str, links: Vec<Link>) {
        let mut body: String = text.chars().take(MAX_FOUND).collect();
        if !links.is_empty() {
            body.push_str(RESULTS);
            for (link, number) in links.iter().zip(self.links.len() + 1..) {
                body.push_str(&format!("[{number}] {}\n", link.title));
            }
        }
        self.links.extend(links);
        let body = body.replace("</data>", "");
        self.record(action, format!("<data>\n{body}\n</data>"), true);
    }

    fn tried(&self) -> String {
        let from = self.steps.len().saturating_sub(3);
        self.steps[from..].join("; ")
    }

    fn transcript(&self) -> String {
        let lines = recent(&self.history, MAX_CONTEXT)
            .into_iter()
            .map(|turn| match turn {
                Turn::User(text) => format!("The user said: {text}"),
                Turn::Reply(text) => format!("You answered: {text}"),
                Turn::Call { action, result, .. } => format!("{}: {result}", action.summary()),
                Turn::Hint(text) => text,
            });
        lines.collect::<Vec<_>>().join("\n")
    }
}

fn recent(turns: &[Turn], mut room: usize) -> Vec<Turn> {
    let mut from = turns.len();
    while let Some(turn) = from.checked_sub(1).and_then(|i| turns.get(i)) {
        let (Turn::User(text)
        | Turn::Reply(text)
        | Turn::Hint(text)
        | Turn::Call { result: text, .. }) = turn;
        let Some(left) = room.checked_sub(text.len()) else {
            break;
        };
        room = left;
        from -= 1;
    }
    let goal = turns[..from]
        .iter()
        .rfind(|turn| matches!(turn, Turn::User(_)))
        .filter(|_| !turns[from..].iter().any(|t| matches!(t, Turn::User(_))));
    goal.into_iter().chain(&turns[from..]).cloned().collect()
}

enum Step {
    Go,
    Close,
    End,
}

enum Waiting {
    Approval {
        pending: Pending,
        window: Option<Window>,
        job: Job,
        why: Option<(String, String)>,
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
    memory: Option<Memory>,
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
    text.split(|c: char| !c.is_alphanumeric() && c != '.' && c != ',')
        .filter(|word| word.chars().take_while(|c| c.is_alphabetic()).count() < 2)
        .flat_map(|word| word.split(|c: char| !c.is_ascii_digit() && c != '.' && c != ','))
        .map(|run| run.trim_matches(['.', ',']).replace(',', ""))
        .filter(|run| !run.is_empty())
        .collect()
}

fn rounds_to(known: &str, stated: &str) -> bool {
    let (Ok(known), Ok(value)) = (known.parse::<f64>(), stated.parse::<f64>()) else {
        return false;
    };
    let steps: Vec<f64> = match stated.split_once('.') {
        Some((_, decimals)) => vec![0.1_f64.powf(decimals.len() as f64)],
        None => {
            let zeros = stated.len() - stated.trim_end_matches('0').len();
            (0..=zeros).map(|n| 10_f64.powf(n as f64)).collect()
        }
    };
    steps
        .into_iter()
        .filter(|step| value / step >= 9.5)
        .any(|step| {
            [known, known / 1000.0, known / 1024.0]
                .iter()
                .any(|k| ((k / step).round() * step - value).abs() < step / 100.0)
        })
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
            memory: None,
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
            Route::Action(Action::OpenApp { .. } | Action::WebSearch { .. })
                if self
                    .recalled()
                    .is_some_and(|memory| !memory.links.is_empty()) =>
            {
                self.start(text, None).await;
            }
            Route::Action(action) => self.start(text, Some(action)).await,
            Route::Plan => self.start(text, None).await,
        }
        self.speak().await;
    }

    async fn start(&mut self, goal: &str, direct: Option<Action>) {
        self.asked = false;
        if self.set_aside("the user did not answer") {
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
        let (mut history, links, untrusted, private) = match self.recalled() {
            Some(m) => (m.turns.clone(), m.links.clone(), m.untrusted, m.private),
            None => (Vec::new(), Vec::new(), false, false),
        };
        history.push(Turn::User(goal.to_owned()));
        let job = Job {
            goal: goal.to_owned(),
            steps: queue.iter().map(Action::summary).collect(),
            queue,
            at: 0,
            last: String::new(),
            agent,
            history,
            links,
            calls: Vec::new(),
            elements: Vec::new(),
            turns: 0,
            failures: 0,
            gave_up: 0,
            searched: false,
            last_query: None,
            screen: String::new(),
            clock: self.planner.clock(),
            thought: Duration::ZERO,
            sources: Vec::new(),
            untrusted,
            private,
            looking: false,
        };
        self.work(job).await;
    }

    fn recalled(&self) -> Option<&Memory> {
        self.memory
            .as_ref()
            .filter(|memory| memory.at.elapsed() < REMEMBERED)
    }

    fn remember(&mut self, job: &Job) {
        let mut turns = recent(&job.history, MAX_CONTEXT);
        turns.retain(|turn| !matches!(turn, Turn::Hint(_)));
        self.memory = Some(Memory {
            turns,
            links: job.links.clone(),
            untrusted: job.untrusted,
            private: job.private,
            at: Instant::now(),
        });
    }

    fn set_aside(&mut self, why: &str) -> bool {
        let (mut job, action) = match self.waiting.take() {
            Some(Waiting::Approval { pending, job, .. }) => (job, pending.action().clone()),
            Some(Waiting::Choice { action, job, .. }) => (job, action),
            None => return false,
        };
        job.record(&action, format!("Not done: {why}"), false);
        self.remember(&job);
        true
    }

    async fn work(&mut self, mut job: Job) {
        loop {
            while let Some(action) = job.queue.pop_front() {
                match &action {
                    Action::Reply { text } => {
                        let grounded = job.grounded(text);
                        let patient = job.thought < PATIENCE;
                        if job.agent && !grounded && patient && job.failures + 1 < MAX_FAILURES {
                            job.failures += 1;
                            job.hint(
                                "That reply was not shown: its figures are in no tool result. Give figures and units as the results write them, or call a tool that can confirm them.",
                            );
                            continue;
                        }
                        let text = if grounded { text } else { UNSURE };
                        if !job.agent || grounded && !self.gave_up(&job, text).await {
                            return self.conclude(&mut job, text);
                        }
                        if grounded && patient && job.gave_up < MAX_GIVE_UPS {
                            job.gave_up += 1;
                            let tried = match job.tried() {
                                tried if tried.is_empty() => "nothing".to_owned(),
                                tried => tried,
                            };
                            job.hint(&format!(
                                "The request is not finished. Already tried: {tried}. Call a different tool now, or web_search if no other tool fits."
                            ));
                            continue;
                        }
                        if text.ends_with('?') {
                            return self.conclude(&mut job, text);
                        }
                        return self.suggest(job, text);
                    }
                    Action::ReadWindow {} if job.agent => {
                        job.looking = true;
                        job.private = true;
                        job.record(&action, "The screen is shown below.".to_owned(), false);
                        continue;
                    }
                    Action::Note { text } => {
                        job.record(&action, format!("Noted: {text}"), false);
                        continue;
                    }
                    _ => {}
                }
                let window = if needs_window(&action) {
                    self.probe().await
                } else {
                    None
                };
                if job.agent {
                    let problem = match action.validate() {
                        Err(invalid) => Some(invalid.to_string()),
                        Ok(()) if needs_window(&action) && window.is_none() => {
                            Some("I could not tell which window is in front".to_owned())
                        }
                        Ok(()) => None,
                    };
                    if let Some(problem) = problem {
                        job.reject(&action, &problem);
                        if job.failures >= MAX_FAILURES {
                            return self.exhausted(job, &problem);
                        }
                        continue;
                    }
                }
                let evidence = job.evidence();
                let context = job.context(&self.settings.permissions, window.as_ref(), &evidence);
                match evaluate(action.clone(), &context) {
                    Verdict::Refuse(reason) => {
                        self.log(&job.goal, Some(&action), "blocked", &reason);
                        job.reject(&action, &reason);
                        if !job.agent {
                            self.remember(&job);
                            return self.fail_quietly(&reason);
                        }
                        return self.conclude(&mut job, &format!("I can't do that. {reason}."));
                    }
                    Verdict::Ask(pending) => {
                        return self.ask(Waiting::Approval {
                            pending,
                            window,
                            job,
                            why: None,
                        });
                    }
                    Verdict::Run(cleared) => match self.execute(cleared, window, job).await {
                        Some(next) => job = next,
                        None => return,
                    },
                }
            }
            if !job.agent {
                return self.finish(&job);
            }
            match self.think(&mut job).await {
                Step::Go => {}
                Step::Close => return self.wrap_up(job).await,
                Step::End => return,
            }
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
        let context = job.context(&self.settings.permissions, Some(&window), &evidence);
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

    async fn think(&mut self, job: &mut Job) -> Step {
        job.turns += 1;
        let screen = if job.looking {
            self.observe(job).await
        } else {
            job.elements.clear();
            String::new()
        };
        job.screen.clone_from(&screen);
        if job.turns > MAX_TURNS {
            return Step::Close;
        }
        self.show(View::new(Orb::Thinking, "Thinking").note(&job.goal).local());
        self.speak().await;
        let room = MAX_CONTEXT.saturating_sub(screen.len()).max(MIN_CONTEXT);
        let history = recent(&job.history, room);
        let asked = Instant::now();
        let proposed = self.planner.next(&history, &screen).await;
        job.thought += asked.elapsed();
        let actions = match proposed {
            Ok(actions) => actions,
            Err(_) if !job.sources.is_empty() => return Step::Close,
            Err(reason) => {
                job.failures += 1;
                if job.failures < MAX_FAILURES {
                    job.hint(&format!("That reply failed: {reason}"));
                    return Step::Go;
                }
                self.stuck(job, &reason).await;
                return Step::End;
            }
        };
        if actions.is_empty() {
            if job.turns == 1 {
                self.stuck(job, "I do not know how to do that yet").await;
            } else {
                self.finish(job);
            }
            return Step::End;
        }
        if actions.len() > MAX_STEPS {
            self.stuck(job, "That needs too many steps").await;
            return Step::End;
        }
        job.at = job.steps.len();
        for mut action in actions {
            if let Err(problem) = job.resolve(&mut action) {
                job.failures += 1;
                job.hint(&problem);
                if job.failures >= MAX_FAILURES {
                    return Step::Close;
                }
                return Step::Go;
            }
            let call = action.summary();
            if !matches!(action, Action::Reply { .. }) {
                job.calls.push(call.clone());
            }
            if job.calls.iter().filter(|c| **c == call).count() > MAX_REPEATS {
                return Step::Close;
            }
            if invented(&action, &format!("{}\n{}", job.evidence(), job.screen)) {
                job.queue.clear();
                let problem = match action {
                    Action::DraftEmail { .. } => UNKNOWN,
                    _ => UNSEEN,
                };
                job.record(&action, problem.to_owned(), false);
                return Step::Go;
            }
            if !matches!(
                action,
                Action::Reply { .. } | Action::Note { .. } | Action::ReadWindow {}
            ) {
                job.steps.push(job.describe(&action));
            }
            job.queue.push_back(action);
        }
        Step::Go
    }

    async fn gave_up(&mut self, job: &Job, reply: &str) -> bool {
        let taken = match job.steps.join("; ") {
            steps if steps.is_empty() => "none".to_owned(),
            steps => steps,
        };
        let request = format!("{}\nActions taken: {taken}", job.goal);
        matches!(
            self.planner.judge(&request, reply).await,
            Ok(Outcome::GaveUp)
        )
    }

    async fn wrap_up(&mut self, mut job: Job) {
        let content = format!("{}\n{}", job.transcript(), job.screen);
        match self.planner.read(&job.goal, &content).await.as_deref() {
            Ok([Action::Reply { text }]) if !job.grounded(text) => self.suggest(job, UNSURE),
            Ok([Action::Reply { text }]) if self.gave_up(&job, text).await => {
                self.suggest(job, text);
            }
            Ok([Action::Reply { text }]) => self.conclude(&mut job, text),
            _ => self.exhausted(job, "I ran out of ways to try"),
        }
    }

    fn exhausted(&mut self, job: Job, reason: &str) {
        let text = match job.tried() {
            tried if tried.is_empty() => format!("I could not do that: {reason}."),
            tried => format!("I tried: {tried}. It did not work: {reason}."),
        };
        self.suggest(job, &text);
    }

    fn suggest(&mut self, mut job: Job, text: &str) {
        let query = job
            .last_query
            .clone()
            .filter(|_| !job.private)
            .unwrap_or_else(|| job.goal.clone());
        let evidence = job.evidence();
        let context = job.context(&self.settings.permissions, None, &evidence);
        let line = format!("Shall I search the web for “{query}”?");
        let search = Action::WebSearch { query };
        match offer(search, &context).filter(|_| !job.searched) {
            Some(pending) => {
                self.log(&job.goal, None, "read", text);
                self.ask(Waiting::Approval {
                    pending,
                    window: None,
                    job,
                    why: Some((line, text.to_owned())),
                });
            }
            None => self.conclude(&mut job, text),
        }
    }

    async fn stuck(&mut self, job: &mut Job, reason: &str) {
        self.log(&job.goal, None, "none", reason);
        let goal = format!(
            "{}\n\nThis could not be finished: {reason}. Tell me in one short sentence what got in the way, then ask me one short question about how to go on.",
            job.goal
        );
        let content = format!("{}\n{}", job.transcript(), job.screen);
        let question = match self.planner.read(&goal, &content).await.as_deref() {
            Ok([Action::Reply { text }]) if text.contains('?') && job.grounded(text) => {
                text.clone()
            }
            _ => format!("{reason}. Should I try another way?"),
        };
        self.conclude(job, &question);
    }

    fn conclude(&mut self, job: &mut Job, text: &str) {
        self.settle(job, text);
        let view = View::new(Orb::Replying, text);
        self.show(if job.sources.is_empty() {
            view.local()
        } else {
            View {
                leaves_pc: Some(job.untrusted),
                ..view.note(&format!("Source: {}", job.sources.join(", ")))
            }
        });
    }

    fn settle(&mut self, job: &mut Job, text: &str) {
        self.asked = text.trim_end().ends_with('?');
        self.log(&job.goal, None, "read", text);
        job.history.push(Turn::Reply(text.to_owned()));
        self.remember(job);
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
            self.stuck(&mut job, "That is too many actions in a minute")
                .await;
            return None;
        }
        job.untrusted |= action.online();
        job.searched |= matches!(action, Action::WebSearch { .. });
        if action.online() {
            job.last_query = action
                .outgoing()
                .filter(|_| !matches!(action, Action::ReadPage { .. } | Action::Weather { .. }))
                .map(str::to_owned);
        }
        self.advance(Phase::Executing);
        self.show(View::working(&job.steps, job.at, action.leaves_pc()));
        self.speak().await;
        let response = self.perform(&action, window, &job).await;
        self.advance(Phase::Verifying);
        match response {
            Ok(Response::Found {
                text,
                source,
                links,
            }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                job.found(&action, &text, links);
                if !job.sources.contains(&source) {
                    job.sources.push(source);
                }
                job.private |= matches!(
                    action,
                    Action::SystemInfo {} | Action::ListProcesses {} | Action::ListApps {}
                );
                job.at += 1;
                Some(job)
            }
            Ok(Response::Shot { image }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                self.show(View::new(Orb::Thinking, "Reading the screen").local());
                match self.planner.see(&job.goal, &image).await {
                    Ok(text) => {
                        job.untrusted = true;
                        job.private = true;
                        self.conclude(&mut job, &text);
                    }
                    Err(reason) => self.stuck(&mut job, &reason).await,
                }
                None
            }
            Ok(Response::Done { summary }) => {
                job.looking |= changes_screen(&action);
                self.log(&job.goal, Some(&action), &tier, "done");
                if job.agent {
                    job.record(&action, summary.clone(), false);
                } else {
                    let unnamed = choose(action, "what the user asked for".to_owned());
                    job.record(&unnamed, "done".to_owned(), false);
                }
                job.last = summary;
                job.at += 1;
                Some(job)
            }
            Ok(Response::Content { text }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                job.private = true;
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
                job.looking |= changes_screen(&action);
                self.log(&job.goal, Some(&action), &tier, &reason);
                if reason.contains(SEEN) {
                    job.untrusted = true;
                    job.private = true;
                }
                job.reject(&action, &reason);
                if reason.contains("I paused") {
                    self.stuck(&mut job, &reason).await;
                    return None;
                }
                if job.failures >= MAX_FAILURES {
                    self.exhausted(job, &reason);
                    return None;
                }
                job.agent = true;
                Some(job)
            }
            Ok(
                Response::Window { .. } | Response::Stepped { .. } | Response::Observation { .. },
            ) => {
                self.stuck(&mut job, "The executor answered out of turn")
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
                return Err(format!("“{label}” did not work. {SEEN}{seen}"));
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

    async fn answer_from(&mut self, mut job: Job, content: &str) {
        self.show(View::new(Orb::Thinking, "Reading").local());
        match self.planner.read(&job.goal, content).await {
            Ok(actions) => match actions.as_slice() {
                [Action::Reply { text }] => self.conclude(&mut job, text),
                _ => {
                    self.stuck(&mut job, "Reading the screen may only produce an answer")
                        .await;
                }
            },
            Err(reason) => self.stuck(&mut job, &reason).await,
        }
    }

    fn finish(&mut self, job: &Job) {
        self.remember(job);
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
                pending,
                window,
                job,
                why,
            }) => {
                let mut view = View::confirm(pending.action(), window.as_ref());
                if let Some((line, reason)) = why {
                    view.line.clone_from(line);
                    view.note = Some(reason.clone());
                }
                if let Some((_, link)) = job.result(pending.action()) {
                    let page = ("Page".to_owned(), link.title.clone());
                    view.preview.insert(0, page);
                }
                view
            }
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
                ..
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
        match &self.waiting {
            Some(Waiting::Approval { pending, job, .. }) => {
                let (goal, action) = (job.goal.clone(), pending.action().clone());
                self.log(&goal, Some(&action), "irreversible", "you said no");
            }
            Some(Waiting::Choice { job, .. }) => {
                let goal = job.goal.clone();
                self.log(&goal, None, "none", "cancelled");
            }
            None => {}
        }
        self.set_aside("the user said no");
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

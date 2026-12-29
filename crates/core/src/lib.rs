mod ports;
mod view;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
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
const MAX_ACTIONS_PER_MINUTE: usize = 30;
const MAX_STAGES: usize = 6;
const LOOKS: usize = 3;

struct Job {
    goal: String,
    queue: VecDeque<Action>,
    steps: Vec<String>,
    at: usize,
    last: String,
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

fn choose(action: Action, chosen: String) -> Action {
    match action {
        Action::OpenApp { .. } => Action::OpenApp { name: chosen },
        Action::ClickElement { .. } => Action::ClickElement { name: chosen },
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

    fn show(&self, view: View) {
        (self.show)(view);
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
            Route::Control(Control::Confirm) => self.confirm(Consent::HeldKeySpeech, seen).await,
            Route::Control(Control::Pick(number)) => self.pick(number, seen).await,
            Route::Action(action) => self.start(text, Some(action)).await,
            Route::Plan => self.start(text, None).await,
        }
    }

    async fn start(&mut self, goal: &str, direct: Option<Action>) {
        if self.waiting.take().is_some() {
            self.log(goal, None, "none", "replaced an unanswered question");
            self.session = Session::default();
        }
        if self.session.phase() != Phase::Listening {
            self.session = Session::default();
            self.advance(Phase::Listening);
        }
        self.advance(Phase::Understanding);
        let actions = match direct {
            Some(action) => vec![action],
            None => {
                self.advance(Phase::Planning);
                self.show(View::new(Orb::Thinking, "Thinking").note(goal).local());
                match self.planner.plan(goal, None).await {
                    Ok(actions) => actions,
                    Err(reason) => return self.fail(goal, None, &reason),
                }
            }
        };
        if actions.is_empty() {
            return self.fail(goal, None, "I do not know how to do that yet");
        }
        if actions.len() > MAX_STEPS {
            return self.fail(goal, None, "That needs too many steps, so I did not start");
        }
        let job = Job {
            goal: goal.to_owned(),
            steps: actions.iter().map(Action::summary).collect(),
            queue: actions.into(),
            at: 0,
            last: String::new(),
        };
        self.work(job).await;
    }

    async fn work(&mut self, mut job: Job) {
        while let Some(action) = job.queue.pop_front() {
            let window = if needs_window(&action) {
                match self.executor.send(Request::Probe).await {
                    Ok(Response::Window { window }) => Some(window),
                    _ => None,
                }
            } else {
                None
            };
            let context = Context {
                permissions: &self.settings.permissions,
                window: window.as_ref(),
            };
            match evaluate(action.clone(), &context) {
                Verdict::Refuse(reason) => {
                    self.log(&job.goal, Some(&action), "blocked", &reason);
                    return self.fail_quietly(&reason);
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
        self.finish(&job);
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
            self.fail(
                &job.goal,
                Some(&action),
                "Too many actions in a minute, so I stopped",
            );
            return None;
        }
        self.advance(Phase::Executing);
        self.show(View::working(&job.steps, job.at, action.leaves_pc()));
        let response = self.perform(&action, window, &job).await;
        self.advance(Phase::Verifying);
        match response {
            Ok(Response::Shot { image }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
                self.show(View::new(Orb::Thinking, "Reading the screen").local());
                match self.planner.see(&job.goal, &image).await {
                    Ok(text) => {
                        self.advance(Phase::Done);
                        self.show(View::new(Orb::Replying, &text).local());
                    }
                    Err(reason) => self.fail(&job.goal, None, &reason),
                }
                None
            }
            Ok(Response::Done { summary }) => {
                self.log(&job.goal, Some(&action), &tier, "done");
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
                self.fail(&job.goal, Some(&action), &reason);
                None
            }
            Ok(Response::Window { .. } | Response::Stepped { .. }) => {
                self.fail(
                    &job.goal,
                    Some(&action),
                    "The executor answered out of turn",
                );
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
        for stage in 0..MAX_STAGES {
            let request = Request::Run {
                action: action.clone(),
                window: window.clone(),
                folder: self.settings.folder.clone(),
                stage,
            };
            let response = self.executor.send(request).await?;
            let Response::Stepped {
                label,
                expect,
                window: left,
                image,
                more,
            } = response
            else {
                return Ok(response);
            };
            self.show(View::working(&job.steps, job.at, action.leaves_pc()).note(&label));
            let image = match expect {
                Some(expect) => self.verify(&label, &expect, &left, image).await?,
                None => image,
            };
            if !more {
                return Ok(match action {
                    Action::WebSearch { .. } => Response::Shot { image },
                    _ => Response::Done { summary: label },
                });
            }
            window = Some(left);
        }
        Err("That took too many steps, so I stopped".to_owned())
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
        match self.planner.plan(&job.goal, Some(content)).await {
            Ok(actions) => match actions.as_slice() {
                [Action::Reply { text }] => {
                    self.advance(Phase::Done);
                    self.show(View::new(Orb::Replying, text).local());
                }
                _ => self.fail(
                    &job.goal,
                    None,
                    "Reading the screen may only produce an answer",
                ),
            },
            Err(reason) => self.fail(&job.goal, None, &reason),
        }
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

    fn fail(&mut self, goal: &str, action: Option<&Action>, reason: &str) {
        self.log(goal, action, "none", reason);
        self.fail_quietly(reason);
    }

    fn fail_quietly(&mut self, reason: &str) {
        self.advance(Phase::Failed);
        self.show(View::new(Orb::Error, reason));
    }
}

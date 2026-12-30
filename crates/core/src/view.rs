use moonrise_domain::action::Action;
use moonrise_domain::policy::Window;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Orb {
    #[default]
    Idle,
    Listening,
    Thinking,
    Replying,
    Confirm,
    Executing,
    Done,
    Stopped,
    Error,
    Muted,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct View {
    pub state: Orb,
    pub line: String,
    pub note: Option<String>,
    pub choices: Vec<String>,
    pub preview: Vec<(String, String)>,
    pub steps: Vec<String>,
    pub at: usize,
    pub leaves_pc: Option<bool>,
    pub question: Option<u64>,
}

impl View {
    pub fn idle() -> Self {
        Self::default()
    }

    pub fn new(state: Orb, line: &str) -> Self {
        Self {
            state,
            line: line.to_owned(),
            ..Self::default()
        }
    }

    pub(crate) fn note(mut self, note: &str) -> Self {
        self.note = Some(note.to_owned());
        self
    }

    pub(crate) fn local(mut self) -> Self {
        self.leaves_pc = Some(false);
        self
    }

    pub(crate) fn working(steps: &[String], at: usize, leaves_pc: bool) -> Self {
        Self {
            steps: steps.to_vec(),
            at,
            leaves_pc: Some(leaves_pc),
            ..Self::new(Orb::Executing, "Working")
        }
    }

    pub(crate) fn choices(options: Vec<String>) -> Self {
        Self {
            choices: options,
            ..Self::new(Orb::Replying, "Which one?").local()
        }
    }

    pub(crate) fn confirm(action: &Action, window: Option<&Window>) -> Self {
        let row = |key: &str, value: &str| (key.to_owned(), value.to_owned());
        let mut preview = match action {
            Action::OpenUrl { url } => vec![row("Address", url)],
            Action::DraftEmail { to, subject, body } => {
                vec![row("To", to), row("Subject", subject), row("Text", body)]
            }
            Action::CodingTask { prompt } => vec![row("Sent to the coding agent", prompt)],
            Action::TypeText { text } => vec![row("Text", text)],
            other => vec![row("Action", &other.summary())],
        };
        if let Some(window) = window {
            preview.push(row("Window", &window.title));
        }
        Self {
            preview,
            leaves_pc: Some(action.leaves_pc()),
            ..Self::new(Orb::Confirm, "Shall I go ahead?")
        }
    }
}

use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::policy::Window;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum Request {
    Probe,
    Say {
        text: String,
    },
    Look {
        window: Window,
    },
    Observe {
        window: Window,
    },
    Run {
        action: Action,
        window: Option<Window>,
        folder: Option<String>,
        stage: usize,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "response", rename_all = "snake_case")]
pub enum Response {
    Window {
        window: Window,
    },
    Done {
        summary: String,
    },
    Choices {
        options: Vec<String>,
    },
    Content {
        text: String,
    },
    Observation {
        text: String,
        elements: Vec<String>,
    },
    Failed {
        reason: String,
    },
    Shot {
        image: String,
    },
    Stepped {
        label: String,
        expect: Option<String>,
        window: Window,
        image: String,
        more: bool,
    },
}

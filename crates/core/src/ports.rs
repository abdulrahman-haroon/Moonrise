use std::future::Future;

use ishara_domain::action::Action;
use ishara_domain::wire::{Request, Response};
use serde::Serialize;

pub trait Planner: Send {
    fn plan(
        &mut self,
        goal: &str,
        content: Option<&str>,
    ) -> impl Future<Output = Result<Vec<Action>, String>> + Send;
}

pub trait Executor: Send {
    fn send(&mut self, request: Request) -> impl Future<Output = Result<Response, String>> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub heard: String,
    pub action: String,
    pub tier: String,
    pub result: String,
    pub left_pc: bool,
}

pub trait Audit: Send {
    fn record(&mut self, entry: Entry);
}

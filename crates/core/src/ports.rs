use std::future::Future;

use ishara_domain::action::Action;
use ishara_domain::wire::{Request, Response};
use serde::Serialize;

pub trait Planner: Send {
    fn next(
        &mut self,
        goal: &str,
        history: &[String],
        screen: &str,
    ) -> impl Future<Output = Result<Vec<Action>, String>> + Send;

    fn read(
        &mut self,
        goal: &str,
        content: &str,
    ) -> impl Future<Output = Result<Vec<Action>, String>> + Send;

    fn check(
        &mut self,
        expect: &str,
        image: &str,
    ) -> impl Future<Output = Result<(), String>> + Send;

    fn see(
        &mut self,
        goal: &str,
        image: &str,
    ) -> impl Future<Output = Result<String, String>> + Send;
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

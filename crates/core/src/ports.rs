use std::future::Future;

use moonrise_domain::action::Action;
use moonrise_domain::wire::{Request, Response};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    User(String),
    Call {
        action: Action,
        result: String,
        data: bool,
    },
    Reply(String),
    Hint(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Answered,
    Question,
    GaveUp,
}

pub trait Planner: Send {
    fn warm(&mut self) {}

    fn clock(&self) -> String;

    fn next(
        &mut self,
        history: &[Turn],
        screen: &str,
    ) -> impl Future<Output = Result<Vec<Action>, String>> + Send;

    fn judge(
        &mut self,
        goal: &str,
        reply: &str,
    ) -> impl Future<Output = Result<Outcome, String>> + Send;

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

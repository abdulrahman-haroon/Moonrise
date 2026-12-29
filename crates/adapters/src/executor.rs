use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use ishara_core::Executor;
use ishara_domain::action::Action;
use ishara_domain::wire::{Request, Response};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STOPPED_BY_KEY: i32 = 3;
const TIMEOUT: Duration = Duration::from_secs(60);
const SEARCH: &str = "https://en.wikipedia.org/w/api.php";

struct Running {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    _alive: oneshot::Sender<()>,
}

pub struct ExecutorProcess {
    path: PathBuf,
    on_stop_key: Arc<dyn Fn() + Send + Sync>,
    running: Option<Running>,
}

fn watch(mut child: Child, on_stop_key: Arc<dyn Fn() + Send + Sync>) -> oneshot::Sender<()> {
    let (alive, dropped) = oneshot::channel();
    tokio::spawn(async move {
        tokio::select! {
            status = child.wait() => {
                if status.is_ok_and(|s| s.code() == Some(STOPPED_BY_KEY)) {
                    on_stop_key();
                }
            }
            _ = dropped => {
                let _ = child.kill().await;
            }
        }
    });
    alive
}

impl ExecutorProcess {
    pub fn new(path: PathBuf, on_stop_key: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            path,
            on_stop_key: Arc::new(on_stop_key),
            running: None,
        }
    }

    fn spawn(&self) -> Result<Running, String> {
        let mut child = Command::new(&self.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Could not start the executor: {e}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("Could not talk to the executor".to_owned());
        };
        Ok(Running {
            input,
            output: BufReader::new(output).lines(),
            _alive: watch(child, self.on_stop_key.clone()),
        })
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.running.is_none() {
            self.running = Some(self.spawn()?);
        }
        Ok(())
    }

    pub fn restart(&mut self) -> Result<(), String> {
        self.running = None;
        self.start()
    }
}

async fn exchange(running: &mut Running, request: &Request) -> Result<Response, String> {
    let lost = |_| "The executor stopped".to_owned();
    let mut line = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    line.push(b'\n');
    running.input.write_all(&line).await.map_err(lost)?;
    running.input.flush().await.map_err(lost)?;
    let reply = running.output.next_line().await.map_err(lost)?;
    let reply = reply.ok_or("The executor stopped")?;
    serde_json::from_str(&reply).map_err(|e| format!("Unreadable executor reply: {e}"))
}

fn extracts(reply: &Value) -> String {
    let mut pages: Vec<&Value> = reply["query"]["pages"]
        .as_object()
        .map(|pages| pages.values().collect())
        .unwrap_or_default();
    pages.sort_by_key(|page| page["index"].as_u64());
    pages
        .iter()
        .filter_map(|page| {
            Some(format!(
                "{}: {}",
                page["title"].as_str()?,
                page["extract"].as_str()?
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn lookup(query: &str) -> Result<String, String> {
    let failed = |e: reqwest::Error| format!("The background lookup failed: {e}");
    let address = reqwest::Url::parse_with_params(
        SEARCH,
        [
            ("action", "query"),
            ("format", "json"),
            ("generator", "search"),
            ("gsrsearch", query),
            ("gsrlimit", "3"),
            ("prop", "extracts"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exsentences", "4"),
        ],
    )
    .map_err(|e| e.to_string())?;
    let reply: Value = reqwest::Client::builder()
        .user_agent(concat!("Ishara/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(failed)?
        .get(address)
        .send()
        .await
        .map_err(failed)?
        .json()
        .await
        .map_err(failed)?;
    let found = extracts(&reply);
    if found.is_empty() {
        Err("Wikipedia had nothing on that, so use web_search".to_owned())
    } else {
        Ok(format!(
            "From Wikipedia, which may be out of date:\n{found}"
        ))
    }
}

impl Executor for ExecutorProcess {
    async fn send(&mut self, request: Request) -> Result<Response, String> {
        if let Request::Run {
            action: Action::Lookup { query },
            ..
        } = &request
        {
            return Ok(match lookup(query).await {
                Ok(text) => Response::Content { text },
                Err(reason) => Response::Failed { reason },
            });
        }
        let mut running = match self.running.take() {
            Some(running) => running,
            None => self.spawn()?,
        };
        let response = tokio::time::timeout(TIMEOUT, exchange(&mut running, &request))
            .await
            .map_err(|_| "The action took too long, so I stopped it".to_owned())??;
        self.running = Some(running);
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_match_comes_first() {
        let reply = serde_json::json!({ "query": { "pages": {
            "2": { "index": 2, "title": "B", "extract": "second" },
            "1": { "index": 1, "title": "A", "extract": "first" },
        }}});
        assert_eq!(extracts(&reply), "A: first\nB: second");
        assert!(extracts(&Value::Null).is_empty());
    }
}

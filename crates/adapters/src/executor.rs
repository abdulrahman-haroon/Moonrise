use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use moonrise_core::Executor;
use moonrise_domain::wire::{Request, Response};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;

use crate::calculate::calculate;
use crate::lookup::lookup;

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STOPPED_BY_KEY: i32 = 3;
const TIMEOUT: Duration = Duration::from_secs(60);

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

impl Executor for ExecutorProcess {
    async fn send(&mut self, request: Request) -> Result<Response, String> {
        if let Request::Run { action, .. } = &request
            && action.online()
        {
            return Ok(lookup(action)
                .await
                .unwrap_or_else(|reason| Response::Failed { reason }));
        }
        if let Request::Run { action, .. } = &request
            && action.local()
        {
            return Ok(calculate(action).unwrap_or_else(|reason| Response::Failed { reason }));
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

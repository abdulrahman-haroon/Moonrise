use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::executor::CREATE_NO_WINDOW;
use crate::store::Spent;

const MODEL: &str = "claude-opus-5-6";
const TIMEOUT: Duration = Duration::from_secs(60);
const NO_TOOL: &str = "none";

pub(crate) async fn chat(
    messages: &[Value],
    tools: Option<&Value>,
    think: bool,
    spent: &Mutex<Spent>,
) -> Result<Value, String> {
    let (system, input) = request(messages, tools);
    let schema = json!({
        "type": "object",
        "properties": {
            "tool": { "type": "string" },
            "arguments": { "type": "object" },
            "text": { "type": "string" },
        },
        "required": ["tool"],
        "additionalProperties": false,
    });
    let effort = if think { "medium" } else { "low" };
    let mut child = Command::new("claude")
        .args(["-p", "--model", MODEL, "--effort", effort])
        .args(["--tools=", "--setting-sources=", "--strict-mcp-config"])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .args(["--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--json-schema", &schema.to_string()])
        .args(["--system-prompt", &system])
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Claude Code could not be started: {error}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("Claude Code took no input".to_owned())?;
    let exchange = async move {
        stdin.write_all(input.as_bytes()).await?;
        drop(stdin);
        child.wait_with_output().await
    };
    let output = tokio::time::timeout(TIMEOUT, exchange)
        .await
        .map_err(|_| "Claude took too long to answer".to_owned())?
        .map_err(|error| format!("Claude Code stopped: {error}"))?;
    answer(
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
        &mut *spent
            .lock()
            .map_err(|_| "The usage count is unavailable".to_owned())?,
    )
}

fn request(messages: &[Value], tools: Option<&Value>) -> (String, String) {
    let mut system = String::new();
    let mut turns = Vec::new();
    let mut images = Vec::new();
    for message in messages {
        if message["role"] == "system" {
            system.push_str(message["content"].as_str().unwrap_or_default());
            continue;
        }
        let mut turn = message.clone();
        if let Some(attached) = turn.as_object_mut().and_then(|t| t.remove("images")) {
            images.extend(attached.as_array().cloned().unwrap_or_default());
        }
        turns.push(turn.to_string());
    }
    if let Some(tools) = tools {
        system.push_str(&format!(
            "\nThe tools, which you call only by naming one in \"tool\" with its \"arguments\": {tools}"
        ));
    }
    system.push_str(&format!(
        "\nThe input is the conversation so far, one JSON message per line. Answer its last line. \
         To reply in words, set \"tool\" to \"{NO_TOOL}\" and put the reply in \"text\"."
    ));
    let mut content: Vec<Value> = images
        .into_iter()
        .map(|data| {
            json!({ "type": "image", "source": {
                "type": "base64", "media_type": "image/png", "data": data,
            } })
        })
        .collect();
    content.push(json!({ "type": "text", "text": turns.join("\n") }));
    let line = json!({ "type": "user", "message": { "role": "user", "content": content } });
    (system, format!("{line}\n"))
}

fn answer(stdout: &str, stderr: &str, spent: &mut Spent) -> Result<Value, String> {
    let result = stdout
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["type"] == "result")
        .ok_or_else(|| format!("Claude Code gave no answer. {}", stderr.trim()))?;
    count(&result, spent);
    let output = &result["structured_output"];
    if result["is_error"] == true || !output.is_object() {
        let reason = result["result"].as_str().unwrap_or("no answer");
        return Err(format!("Claude: {reason}"));
    }
    Ok(match output["tool"].as_str() {
        Some(NO_TOOL) | None => json!({ "content": output["text"] }),
        Some(name) => json!({ "content": "", "tool_calls": [{ "function": {
            "name": name, "arguments": output["arguments"],
        } }] }),
    })
}

fn count(result: &Value, spent: &mut Spent) {
    let usage = &result["usage"];
    let tokens = |name: &str| usage[name].as_i64().unwrap_or_default();
    spent.requests += 1;
    spent.input += tokens("input_tokens")
        + tokens("cache_creation_input_tokens")
        + tokens("cache_read_input_tokens");
    spent.output += tokens("output_tokens");
    spent.cost += result["total_cost_usd"].as_f64().unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(failed: bool, fields: (&str, Value)) -> String {
        let mut event = json!({ "type": "result", "is_error": failed });
        event[fields.0] = fields.1;
        format!("{{\"type\":\"system\"}}\n{event}\n")
    }

    fn structured(output: Value) -> Value {
        let out = result(false, ("structured_output", output));
        answer(&out, "", &mut Spent::default()).unwrap_or_default()
    }

    #[test]
    fn a_tool_choice_becomes_a_tool_call() {
        let call = structured(json!({ "tool": "open_app", "arguments": { "name": "notepad" } }));
        assert_eq!(call["tool_calls"][0]["function"]["name"], "open_app");
    }

    #[test]
    fn every_kind_of_input_token_is_counted() {
        let result = json!({ "total_cost_usd": 0.25, "usage": {
            "input_tokens": 2, "cache_creation_input_tokens": 10,
            "cache_read_input_tokens": 100, "output_tokens": 7,
        } });
        let mut spent = Spent::default();
        count(&result, &mut spent);
        assert_eq!((spent.input, spent.output, spent.requests), (112, 7, 1));
        assert!((spent.cost - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn no_tool_is_a_reply() {
        let reply = structured(json!({ "tool": "none", "text": "Hello" }));
        assert_eq!(reply["content"], "Hello");
    }

    #[test]
    fn a_failed_run_is_an_error() {
        let out = result(true, ("result", json!("Please run /login")));
        let mut spent = Spent::default();
        assert_eq!(
            answer(&out, "", &mut spent),
            Err("Claude: Please run /login".to_owned())
        );
        assert!(answer("", "boom", &mut spent).is_err_and(|error| error.ends_with("boom")));
        assert_eq!(spent.requests, 1);
    }

    #[test]
    fn the_conversation_goes_in_as_one_message_with_its_images() {
        let messages = [
            json!({ "role": "system", "content": "rules" }),
            json!({ "role": "user", "content": "what is this", "images": ["aGk="] }),
        ];
        let tools = json!([{ "name": "open_app" }]);
        let (system, input) = request(&messages, Some(&tools));
        assert!(system.starts_with("rules") && system.contains("open_app"));
        let sent: Value = serde_json::from_str(&input).unwrap_or_default();
        let content = &sent["message"]["content"];
        assert_eq!(content[0]["source"]["data"], "aGk=");
        assert!(
            content[1]["text"]
                .as_str()
                .is_some_and(|t| t.contains("what is this"))
        );
    }
}

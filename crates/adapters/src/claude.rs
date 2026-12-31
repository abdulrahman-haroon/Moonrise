use std::time::Duration;

use anthropic::error::RequestError;
use anthropic::types::beta::messages::{
    BetaContentBlock, BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig,
    BetaStopReason, BetaToolUnion, MessageCreateParams,
};
use anthropic::{CallError, Client, ClientBuilder};
use serde_json::{Value, json};

const MODEL: &str = "claude-opus-5-6";
const MAX_TOKENS: i64 = 16_000;

pub(crate) fn client() -> Result<Client, String> {
    ClientBuilder::from_env()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(failed)
}

pub(crate) async fn chat(
    client: &Client,
    messages: &[Value],
    tools: Option<&Value>,
    think: bool,
) -> Result<Value, String> {
    let message = client
        .beta()
        .messages()
        .create(params(messages, tools, think))
        .await
        .map_err(|error| match error {
            CallError::Request(RequestError::MissingCredentials { .. }) => {
                "Claude needs an API key. Set ANTHROPIC_API_KEY, then restart Moonrise".to_owned()
            }
            error => failed(error),
        })?;
    if message.stop_reason == Some(BetaStopReason::Refusal) {
        return Err("Claude declined that request".to_owned());
    }
    let answered = message
        .content
        .iter()
        .rposition(|block| matches!(block, BetaContentBlock::Fallback(_)))
        .map_or(0, |at| at + 1);
    let mut text = String::new();
    let mut calls = Vec::new();
    for block in &message.content[answered..] {
        match block {
            BetaContentBlock::Text(block) => text.push_str(&block.text),
            BetaContentBlock::ToolUse(block)
                if message.stop_reason == Some(BetaStopReason::ToolUse) =>
            {
                calls.push(json!({
                    "function": { "name": block.name, "arguments": block.input },
                }));
            }
            _ => {}
        }
    }
    Ok(json!({ "content": text, "tool_calls": calls }))
}

fn params(messages: &[Value], tools: Option<&Value>, think: bool) -> MessageCreateParams {
    let (system, turns) = translate(messages);
    let effort = if think {
        BetaEffortLevel::Medium
    } else {
        BetaEffortLevel::Low
    };
    let mut params = MessageCreateParams::new(MODEL, turns, MAX_TOKENS)
        .add_beta("server-side-fallback-2026-07-01")
        .fallbacks(BetaFallbacksParam::Default)
        .system(system)
        .output_config(BetaOutputConfig::new().effort(effort));
    if let Some(tools) = tools.and_then(Value::as_array) {
        let tools = tools.iter().map(|tool| {
            let function = &tool["function"];
            BetaToolUnion::from_raw(json!({
                "name": function["name"],
                "description": function["description"],
                "input_schema": function["parameters"],
            }))
        });
        params = params.tools(tools.collect::<Vec<_>>());
    }
    params
}

fn translate(messages: &[Value]) -> (String, Vec<BetaMessageParam>) {
    let mut system = String::new();
    let mut turns = Vec::new();
    let mut calls = 0;
    for message in messages {
        let content = &message["content"];
        let turn = match message["role"].as_str() {
            Some("system") => {
                system.push_str(content.as_str().unwrap_or_default());
                continue;
            }
            Some("tool") => json!({ "role": "user", "content": [{
                "type": "tool_result",
                "tool_use_id": format!("call_{calls}"),
                "content": content,
            }] }),
            Some("assistant") if message["tool_calls"].is_array() => {
                calls += 1;
                let function = &message["tool_calls"][0]["function"];
                json!({ "role": "assistant", "content": [{
                    "type": "tool_use",
                    "id": format!("call_{calls}"),
                    "name": function["name"],
                    "input": function["arguments"],
                }] })
            }
            _ if message["images"].is_array() => json!({ "role": "user", "content": [
                { "type": "image", "source": {
                    "type": "base64", "media_type": "image/png", "data": message["images"][0],
                } },
                { "type": "text", "text": content },
            ] }),
            role => json!({ "role": role, "content": content }),
        };
        turns.push(BetaMessageParam::from_raw(turn));
    }
    (system, turns)
}

fn failed(error: impl std::fmt::Display) -> String {
    format!("Claude: {error}")
}

#[cfg(test)]
mod tests {
    use anthropic::transport::mock::MockHttpClient;

    use super::*;

    fn answering(stop: &str, content: Value) -> (MockHttpClient, Client) {
        let api = MockHttpClient::new();
        api.push_json(
            200,
            json!({
                "id": "msg_1", "type": "message", "role": "assistant", "model": MODEL,
                "content": content, "stop_reason": stop,
                "usage": { "input_tokens": 1, "output_tokens": 1 },
            })
            .to_string(),
        );
        let client = api.client();
        (api, client)
    }

    #[tokio::test]
    async fn a_conversation_goes_out_and_a_tool_call_comes_back() {
        let (api, client) = answering(
            "tool_use",
            json!([{ "type": "tool_use", "id": "t", "name": "open_app", "input": { "name": "notepad" } }]),
        );
        let messages = [
            json!({ "role": "system", "content": "rules" }),
            json!({ "role": "user", "content": "weather" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "function": { "name": "weather", "arguments": { "place": "Oslo" } } }] }),
            json!({ "role": "tool", "tool_name": "weather", "content": "rain" }),
        ];
        let tools = json!([{ "type": "function", "function": {
            "name": "open_app", "description": "Open an app", "parameters": { "type": "object" },
        } }]);

        let answer = chat(&client, &messages, Some(&tools), false).await.unwrap();

        assert_eq!(answer["tool_calls"][0]["function"]["name"], "open_app");
        assert_eq!(
            answer["tool_calls"][0]["function"]["arguments"]["name"],
            "notepad"
        );
        let sent = api.last_request().json();
        assert_eq!(sent["model"], MODEL);
        assert_eq!(sent["system"], "rules");
        assert_eq!(sent["fallbacks"], "default");
        assert_eq!(sent["output_config"]["effort"], "low");
        assert_eq!(sent["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(sent["messages"][1]["content"][0]["id"], "call_1");
        assert_eq!(sent["messages"][2]["content"][0]["tool_use_id"], "call_1");
    }

    #[tokio::test]
    async fn a_cut_off_tool_call_is_not_run() {
        let (_, client) = answering(
            "max_tokens",
            json!([{ "type": "tool_use", "id": "t", "name": "open_app", "input": {} }]),
        );
        let answer = chat(&client, &[], None, false).await.unwrap();
        assert_eq!(answer["tool_calls"], json!([]));
    }

    #[tokio::test]
    async fn a_refusal_is_an_error() {
        let (_, client) = answering("refusal", json!([]));
        assert!(chat(&client, &[], None, false).await.is_err());
    }

    #[test]
    fn a_screenshot_travels_as_an_image() {
        let message = json!({ "role": "user", "content": "what is this", "images": ["aGk="] });
        let (_, turns) = translate(&[message]);
        let sent = serde_json::to_value(&turns).unwrap();
        assert_eq!(sent[0]["content"][0]["source"]["data"], "aGk=");
    }
}

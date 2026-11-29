use aqbot_core::error::{AQBotError, Result};
use aqbot_core::types::*;
use async_trait::async_trait;
use futures::Stream;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::pin::Pin;

use crate::reasoning::{resolve_reasoning, ReasoningStyle};
use crate::{
    build_http_client, incomplete_stream_error, parse_base64_data_url, resolve_chat_url,
    resolve_models_url, spawn_abortable_stream, ProviderAdapter, ProviderRequestContext,
};

const DEFAULT_BASE_URL: &str = "https://api.anthropic.com/v1";
const ANTHROPIC_VERSION: &str = "2023-06-01";

pub struct AnthropicAdapter {
    client: reqwest::Client,
}

impl AnthropicAdapter {
    pub fn new() -> Self {
        Self {
            client: crate::build_default_http_client()
                .expect("Failed to build default HTTP client"),
        }
    }

    fn base_url(ctx: &ProviderRequestContext) -> String {
        ctx.base_url
            .clone()
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
    }

    fn chat_url(ctx: &ProviderRequestContext) -> String {
        resolve_chat_url(&Self::base_url(ctx), ctx.api_path.as_deref(), "/messages")
    }

    fn get_client(&self, ctx: &ProviderRequestContext) -> Result<reqwest::Client> {
        match &ctx.proxy_config {
            Some(c) if c.proxy_type.as_deref() != Some("none") => build_http_client(Some(c)),
            _ => Ok(self.client.clone()),
        }
    }
}

// --- Internal types ---

#[derive(Serialize)]
struct AnthropicRequest {
    model: String,
    messages: Vec<AnthropicMessage>,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<AnthropicTool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<AnthropicThinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<AnthropicOutputConfig>,
}

#[derive(Serialize)]
struct AnthropicThinking {
    r#type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_tokens: Option<u32>,
}

#[derive(Serialize)]
struct AnthropicOutputConfig {
    effort: String,
}

#[derive(Serialize)]
struct AnthropicTool {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    input_schema: serde_json::Value,
}

#[derive(Serialize)]
struct AnthropicMessage {
    role: String,
    content: serde_json::Value,
}

#[derive(Deserialize)]
struct AnthropicResponse {
    id: String,
    model: String,
    content: Vec<AnthropicContentBlock>,
    usage: AnthropicUsage,
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    text: Option<String>,
    thinking: Option<String>,
    id: Option<String>,
    name: Option<String>,
    input: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct AnthropicUsage {
    /// Uncached input only; cache reads/writes are reported separately.
    #[serde(default)]
    input_tokens: u32,
    #[serde(default)]
    output_tokens: u32,
    #[serde(default)]
    cache_read_input_tokens: Option<u32>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u32>,
}

impl AnthropicUsage {
    fn to_token_usage(&self) -> TokenUsage {
        crate::usage::usage_with_separate_cache(
            self.input_tokens,
            self.output_tokens,
            self.cache_read_input_tokens,
            self.cache_creation_input_tokens,
        )
    }
}

/// Accumulates usage across `message_start` / `message_delta` stream events.
/// Anthropic reports cumulative counts, so later values replace earlier ones.
#[derive(Default)]
struct AnthropicStreamUsage {
    input_tokens: u32,
    output_tokens: u32,
    cache_read_input_tokens: Option<u32>,
    cache_creation_input_tokens: Option<u32>,
}

impl AnthropicStreamUsage {
    fn absorb(&mut self, usage: &serde_json::Value) {
        use crate::usage::json_u32;
        if let Some(value) = json_u32(usage.get("input_tokens")) {
            self.input_tokens = value;
        }
        if let Some(value) = json_u32(usage.get("output_tokens")) {
            self.output_tokens = value;
        }
        if let Some(value) = json_u32(usage.get("cache_read_input_tokens")) {
            self.cache_read_input_tokens = Some(value);
        }
        if let Some(value) = json_u32(usage.get("cache_creation_input_tokens")) {
            self.cache_creation_input_tokens = Some(value);
        }
    }

    fn to_token_usage(&self) -> TokenUsage {
        crate::usage::usage_with_separate_cache(
            self.input_tokens,
            self.output_tokens,
            self.cache_read_input_tokens,
            self.cache_creation_input_tokens,
        )
    }
}

#[derive(Deserialize)]
struct AnthropicModelsResponse {
    data: Vec<AnthropicModelInfo>,
}

#[derive(Deserialize)]
struct AnthropicModelInfo {
    id: String,
    display_name: Option<String>,
}

/// Separate system messages from conversation messages and convert to Anthropic format.
fn extract_text_content(content: &ChatContent) -> String {
    match content {
        ChatContent::Text(text) => text.clone(),
        ChatContent::Multipart(parts) => parts
            .iter()
            .filter_map(|part| part.text.as_ref())
            .cloned()
            .collect::<Vec<String>>()
            .join(" "),
    }
}

fn convert_messages(messages: &[ChatMessage]) -> (Option<String>, Vec<AnthropicMessage>) {
    let mut system = None;
    let mut result = Vec::new();

    for msg in messages {
        if msg.role == "system" {
            if let ChatContent::Text(text) = &msg.content {
                system = Some(text.clone());
            }
            continue;
        }

        match msg.role.as_str() {
            "tool" => {
                // Anthropic expects tool_result as user message with content blocks
                result.push(AnthropicMessage {
                    role: "user".to_string(),
                    content: serde_json::json!([{
                        "type": "tool_result",
                        "tool_use_id": msg.tool_call_id.as_deref().unwrap_or(""),
                        "content": extract_text_content(&msg.content)
                    }]),
                });
            }
            "assistant" if msg.tool_calls.is_some() => {
                let mut blocks: Vec<serde_json::Value> = Vec::new();
                let text = extract_text_content(&msg.content);
                if !text.is_empty() {
                    blocks.push(serde_json::json!({ "type": "text", "text": text }));
                }
                if let Some(ref tcs) = msg.tool_calls {
                    for tc in tcs {
                        let args: serde_json::Value = serde_json::from_str(&tc.function.arguments)
                            .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));
                        blocks.push(serde_json::json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.function.name,
                            "input": args
                        }));
                    }
                }
                result.push(AnthropicMessage {
                    role: "assistant".to_string(),
                    content: serde_json::json!(blocks),
                });
            }
            _ => {
                let content = match &msg.content {
                    ChatContent::Text(text) => serde_json::Value::String(text.clone()),
                    ChatContent::Multipart(parts) => {
                        let blocks: Vec<serde_json::Value> = parts
                            .iter()
                            .map(|p| {
                                if let Some(text) = &p.text {
                                    serde_json::json!({"type": "text", "text": text})
                                } else if let Some(img) = &p.image_url {
                                    if let Some((media_type, data)) =
                                        parse_base64_data_url(&img.url)
                                    {
                                        serde_json::json!({
                                            "type": "image",
                                            "source": {
                                                "type": "base64",
                                                "media_type": media_type,
                                                "data": data
                                            }
                                        })
                                    } else {
                                        serde_json::json!({
                                            "type": "image",
                                            "source": { "type": "url", "url": img.url }
                                        })
                                    }
                                } else {
                                    serde_json::json!({"type": "text", "text": ""})
                                }
                            })
                            .collect();
                        serde_json::Value::Array(blocks)
                    }
                };

                result.push(AnthropicMessage {
                    role: msg.role.clone(),
                    content,
                });
            }
        }
    }

    (system, result)
}

/// Convert OpenAI-format tools to Anthropic-format tools.
fn convert_tools_to_anthropic(tools: &Option<Vec<ChatTool>>) -> Option<Vec<AnthropicTool>> {
    tools.as_ref().map(|ts| {
        ts.iter()
            .map(|t| AnthropicTool {
                name: t.function.name.clone(),
                description: t.function.description.clone(),
                input_schema: t
                    .function
                    .parameters
                    .clone()
                    .unwrap_or(serde_json::json!({"type": "object"})),
            })
            .collect()
    })
}

fn default_reasoning_style(model: &str) -> ReasoningStyle {
    let model = model.to_lowercase();
    if model.contains("4.6")
        || model.contains("4-6")
        || model.contains("4.7")
        || model.contains("4-7")
    {
        ReasoningStyle::AnthropicAdaptive
    } else {
        ReasoningStyle::AnthropicBudgetTokens
    }
}

fn build_request(
    request: &ChatRequest,
    system: Option<String>,
    messages: Vec<AnthropicMessage>,
    stream: Option<bool>,
) -> AnthropicRequest {
    let reasoning = resolve_reasoning(request, default_reasoning_style(&request.model));
    let mut thinking = None;
    let mut output_config = None;
    let mut suppress_sampling = false;

    if let Some(reasoning) = reasoning {
        match reasoning.style {
            ReasoningStyle::AnthropicAdaptive => {
                if matches!(reasoning.level.as_str(), "off" | "none") {
                    thinking = Some(AnthropicThinking {
                        r#type: "disabled".to_string(),
                        budget_tokens: None,
                    });
                } else {
                    thinking = Some(AnthropicThinking {
                        r#type: "adaptive".to_string(),
                        budget_tokens: None,
                    });
                    output_config = reasoning
                        .reasoning_effort
                        .map(|effort| AnthropicOutputConfig { effort });
                    suppress_sampling = reasoning.suppress_sampling_params;
                }
            }
            ReasoningStyle::AnthropicBudgetTokens => {
                if let Some(budget_tokens) = reasoning.budget_tokens {
                    if budget_tokens == 0 {
                        thinking = Some(AnthropicThinking {
                            r#type: "disabled".to_string(),
                            budget_tokens: None,
                        });
                    } else {
                        thinking = Some(AnthropicThinking {
                            r#type: "enabled".to_string(),
                            budget_tokens: Some(budget_tokens),
                        });
                        suppress_sampling = reasoning.suppress_sampling_params;
                    }
                }
            }
            _ => {}
        }
    }

    AnthropicRequest {
        model: request.model.clone(),
        messages,
        max_tokens: request
            .max_tokens
            .unwrap_or(if suppress_sampling { 16000 } else { 4096 }),
        system,
        temperature: if suppress_sampling {
            None
        } else {
            request.temperature
        },
        top_p: if suppress_sampling {
            None
        } else {
            request.top_p
        },
        stream,
        tools: convert_tools_to_anthropic(&request.tools),
        thinking,
        output_config,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn convert_messages_turns_data_url_images_into_base64_blocks() {
        let (_, messages) = convert_messages(&[ChatMessage {
            role: "user".to_string(),
            content: ChatContent::Multipart(vec![
                ContentPart {
                    r#type: "text".to_string(),
                    text: Some("Describe this image".to_string()),
                    image_url: None,
                },
                ContentPart {
                    r#type: "image_url".to_string(),
                    text: None,
                    image_url: Some(ImageUrl {
                        url: "data:image/png;base64,YWJj".to_string(),
                    }),
                },
            ]),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
        }]);

        assert_eq!(
            messages[0].content,
            json!([
                { "type": "text", "text": "Describe this image" },
                {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/png",
                        "data": "YWJj"
                    }
                }
            ])
        );
    }

    fn request(thinking_level: Option<&str>, reasoning_profile: &str) -> ChatRequest {
        ChatRequest {
            model: "claude-opus-4-7".to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: ChatContent::Text("hi".to_string()),
                reasoning_content: None,
                tool_calls: None,
                tool_call_id: None,
            }],
            stream: false,
            temperature: Some(0.7),
            top_p: Some(0.9),
            max_tokens: None,
            tools: None,
            thinking_budget: Some(8192),
            thinking_level: thinking_level.map(str::to_string),
            reasoning_profile: Some(reasoning_profile.to_string()),
            use_max_completion_tokens: None,
            thinking_param_style: None,
            extra_body: None,
        }
    }

    #[test]
    fn build_request_sends_adaptive_thinking_effort_for_claude_opus_47() {
        let req = request(Some("max"), "anthropic_adaptive");
        let (system, messages) = convert_messages(&req.messages);
        let built = build_request(&req, system, messages, Some(false));

        let thinking = built.thinking.expect("thinking config");
        assert_eq!(thinking.r#type, "adaptive");
        assert_eq!(thinking.budget_tokens, None);
        assert_eq!(built.output_config.expect("output config").effort, "max");
        assert_eq!(built.temperature, None);
        assert_eq!(built.top_p, None);
    }

    #[test]
    fn build_request_keeps_budget_tokens_for_vertex_compatible_claude() {
        let req = request(Some("high"), "anthropic_budget_tokens");
        let (system, messages) = convert_messages(&req.messages);
        let built = build_request(&req, system, messages, Some(false));

        let thinking = built.thinking.expect("thinking config");
        assert_eq!(thinking.r#type, "enabled");
        assert_eq!(thinking.budget_tokens, Some(8192));
        assert!(built.output_config.is_none());
    }
}

#[async_trait]
impl ProviderAdapter for AnthropicAdapter {
    async fn chat(
        &self,
        ctx: &ProviderRequestContext,
        request: ChatRequest,
    ) -> Result<ChatResponse> {
        let url = Self::chat_url(ctx);
        let (system, messages) = convert_messages(&request.messages);
        let body = build_request(&request, system, messages, None);

        let resp = crate::apply_request_headers(
            self.get_client(ctx)?
                .post(&url)
                .header("x-api-key", &ctx.api_key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json")
                .json(&body),
            ctx,
        )
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Request failed: {e}")))?;

        if !resp.status().is_success() {
            let s = resp.status();
            let t = resp.text().await.unwrap_or_default();
            return Err(AQBotError::Provider(format!(
                "Anthropic API error {s}: {t}"
            )));
        }

        let ar: AnthropicResponse = resp
            .json()
            .await
            .map_err(|e| AQBotError::Provider(format!("Parse error: {e}")))?;

        let mut content = String::new();
        let mut thinking = None;
        let mut tool_calls: Vec<aqbot_core::types::ToolCall> = Vec::new();

        for block in &ar.content {
            match block.block_type.as_str() {
                "text" => {
                    if let Some(t) = &block.text {
                        content.push_str(t);
                    }
                }
                "thinking" => {
                    if let Some(t) = &block.thinking {
                        let prev = thinking.unwrap_or_default();
                        thinking = Some(format!("{prev}{t}"));
                    }
                }
                "tool_use" => {
                    if let (Some(id), Some(name)) = (&block.id, &block.name) {
                        let arguments = block
                            .input
                            .as_ref()
                            .map(|v| serde_json::to_string(v).unwrap_or_default())
                            .unwrap_or_default();
                        tool_calls.push(aqbot_core::types::ToolCall {
                            id: id.clone(),
                            call_type: "function".to_string(),
                            function: aqbot_core::types::ToolCallFunction {
                                name: name.clone(),
                                arguments,
                            },
                        });
                    }
                }
                _ => {}
            }
        }

        Ok(ChatResponse {
            id: ar.id,
            model: ar.model,
            content,
            thinking,
            usage: ar.usage.to_token_usage(),
            tool_calls: if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
        })
    }

    fn chat_stream(
        &self,
        ctx: &ProviderRequestContext,
        request: ChatRequest,
    ) -> Pin<Box<dyn Stream<Item = Result<ChatStreamChunk>> + Send>> {
        let client = match self.get_client(ctx) {
            Ok(client) => client,
            Err(error) => return Box::pin(futures::stream::once(async move { Err(error) })),
        };
        let api_key = ctx.api_key.clone();
        let custom_headers = ctx.custom_headers.clone();
        let url = Self::chat_url(ctx);

        let (system, messages) = convert_messages(&request.messages);
        let body = build_request(&request, system, messages, Some(true));

        spawn_abortable_stream(move |tx| async move {
            let resp = match crate::apply_stream_headers_to_request(
                client
                    .post(&url)
                    .header("x-api-key", &api_key)
                    .header("anthropic-version", ANTHROPIC_VERSION)
                    .header("content-type", "application/json")
                    .json(&body),
                &custom_headers,
            )
            .send()
            .await
            {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    let s = r.status();
                    let t = r.text().await.unwrap_or_default();
                    let _ = tx.unbounded_send(Err(AQBotError::Provider(format!(
                        "Anthropic API error {s}: {t}"
                    ))));
                    return;
                }
                Err(e) => {
                    let _ = tx
                        .unbounded_send(Err(AQBotError::Provider(format!("Request failed: {e}"))));
                    return;
                }
            };

            let events = crate::sse::parse_sse_stream(resp.bytes_stream());
            futures::pin_mut!(events);
            let mut finish_reason = None;

            struct PendingToolUse {
                id: String,
                name: String,
                arguments: String,
            }
            let mut pending_tool_uses: Vec<PendingToolUse> = Vec::new();
            let mut current_tool_use: Option<PendingToolUse> = None;
            let mut stream_usage = AnthropicStreamUsage::default();

            while let Some(event) = events.next().await {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        let _ = tx.unbounded_send(Err(error));
                        return;
                    }
                };
                let data = event.data.trim();
                if data.is_empty() {
                    continue;
                }

                let json: serde_json::Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => {
                        let _ = tx.unbounded_send(Err(AQBotError::Provider(
                            "Malformed stream event".into(),
                        )));
                        return;
                    }
                };

                let event_type = json
                    .get("type")
                    .and_then(|t| t.as_str())
                    .unwrap_or(&event.event);

                match event_type {
                    "message_start" => {
                        if let Some(usage) = json.get("message").and_then(|m| m.get("usage")) {
                            stream_usage.absorb(usage);
                        }
                    }
                    "content_block_start" => {
                        if let Some(cb) = json.get("content_block") {
                            if cb.get("type").and_then(|t| t.as_str()) == Some("tool_use") {
                                let id = cb
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let name = cb
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                current_tool_use = Some(PendingToolUse {
                                    id,
                                    name,
                                    arguments: String::new(),
                                });
                            }
                        }
                    }
                    "content_block_delta" => {
                        if let Some(delta) = json.get("delta") {
                            let dt = delta.get("type").and_then(|t| t.as_str()).unwrap_or("");
                            let chunk = match dt {
                                "text_delta" => ChatStreamChunk {
                                    content: delta
                                        .get("text")
                                        .and_then(|v| v.as_str())
                                        .map(String::from),
                                    thinking: None,
                                    done: false,
                                    is_final: None,
                                    usage: None,
                                    tool_calls: None,
                                    finish_reason: None,
                                },
                                "thinking_delta" => ChatStreamChunk {
                                    content: None,
                                    thinking: delta
                                        .get("thinking")
                                        .and_then(|v| v.as_str())
                                        .map(String::from),
                                    done: false,
                                    is_final: None,
                                    usage: None,
                                    tool_calls: None,
                                    finish_reason: None,
                                },
                                "input_json_delta" => {
                                    if let Some(ref mut tu) = current_tool_use {
                                        if let Some(partial) =
                                            delta.get("partial_json").and_then(|v| v.as_str())
                                        {
                                            tu.arguments.push_str(partial);
                                        }
                                    }
                                    continue; // Don't send a ChatStreamChunk for JSON delta
                                }
                                _ => continue,
                            };
                            let _ = tx.unbounded_send(Ok(chunk));
                        }
                    }
                    "content_block_stop" => {
                        if let Some(tu) = current_tool_use.take() {
                            pending_tool_uses.push(tu);
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) = json
                            .get("delta")
                            .and_then(|delta| delta.get("stop_reason"))
                            .and_then(|value| value.as_str())
                        {
                            finish_reason = Some(ChatFinishReason::from_anthropic(reason));
                        }
                        if let Some(u) = json.get("usage") {
                            stream_usage.absorb(u);
                            let _ = tx.unbounded_send(Ok(ChatStreamChunk {
                                content: None,
                                thinking: None,
                                done: false,
                                is_final: None,
                                usage: Some(stream_usage.to_token_usage()),
                                tool_calls: None,
                                finish_reason: None,
                            }));
                        }
                    }
                    "message_stop" => {
                        let tool_calls = if pending_tool_uses.is_empty() {
                            None
                        } else {
                            Some(
                                pending_tool_uses
                                    .iter()
                                    .map(|tu| aqbot_core::types::ToolCall {
                                        id: tu.id.clone(),
                                        call_type: "function".to_string(),
                                        function: aqbot_core::types::ToolCallFunction {
                                            name: tu.name.clone(),
                                            arguments: tu.arguments.clone(),
                                        },
                                    })
                                    .collect(),
                            )
                        };
                        let final_usage = Some(stream_usage.to_token_usage())
                            .filter(|usage| usage.prompt_tokens > 0 || usage.completion_tokens > 0);
                        let _ = tx.unbounded_send(Ok(ChatStreamChunk {
                            content: None,
                            thinking: None,
                            done: true,
                            is_final: None,
                            usage: final_usage,
                            tool_calls,
                            finish_reason,
                        }));
                        return;
                    }
                    "error" => {
                        let message = json
                            .get("error")
                            .and_then(|error| error.get("message"))
                            .and_then(|value| value.as_str())
                            .unwrap_or("Anthropic stream error");
                        let _ = tx.unbounded_send(Err(AQBotError::Provider(message.to_string())));
                        return;
                    }
                    _ => {}
                }
            }

            let _ = tx.unbounded_send(Err(incomplete_stream_error()));
        })
    }

    async fn list_models(&self, ctx: &ProviderRequestContext) -> Result<Vec<Model>> {
        let url = reqwest::Url::parse(&resolve_models_url(&Self::base_url(ctx)))
            .map_err(|e| AQBotError::Provider(format!("Invalid models URL: {e}")))?;
        let mut request = self
            .get_client(ctx)?
            .get(url.clone())
            .header("x-api-key", &ctx.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION);
        let has_custom_authorization = ctx.custom_headers.as_ref().is_some_and(|headers| {
            headers
                .keys()
                .any(|name| name.eq_ignore_ascii_case("authorization"))
        });
        // Third-party model catalogs may require Bearer even when chat accepts x-api-key.
        if url.host_str() != Some("api.anthropic.com") && !has_custom_authorization {
            request = request.bearer_auth(&ctx.api_key);
        }
        let resp = crate::apply_request_headers(request, ctx)
            .send()
            .await
            .map_err(|e| AQBotError::Provider(format!("Request failed: {e}")))?;

        if !resp.status().is_success() {
            let s = resp.status();
            let t = resp.text().await.unwrap_or_default();
            return Err(AQBotError::Provider(format!(
                "Anthropic API error {s}: {t}"
            )));
        }

        let models: AnthropicModelsResponse = resp
            .json()
            .await
            .map_err(|e| AQBotError::Provider(format!("Parse error: {e}")))?;

        Ok(models
            .data
            .into_iter()
            .map(|m| {
                let name = m.display_name.unwrap_or_else(|| m.id.clone());
                let (model_type, capabilities) = infer_model_type_and_capabilities(&m.id, &name);
                Model {
                    provider_id: ctx.provider_id.clone(),
                    model_id: m.id,
                    name,
                    group_name: None,
                    model_type,
                    capabilities,
                    context_window: None,
                    max_output_tokens: None,
                    enabled: true,
                    param_overrides: None,
                    image_config: None,
                    metadata_state: None,
                    aliases: Vec::new(),
                    icon: None,
                }
            })
            .collect())
    }

    async fn validate_key(&self, ctx: &ProviderRequestContext) -> Result<bool> {
        // Try list_models first (works with official Anthropic API)
        if self.list_models(ctx).await.is_ok() {
            return Ok(true);
        }
        // Fallback: probe the /messages endpoint with an empty body.
        // Valid key → 400 (bad request); invalid key → 401/403.
        // This avoids token consumption and works with proxy services
        // that don't support the /models endpoint.
        let url = Self::chat_url(ctx);
        let resp = crate::apply_request_headers(
            self.get_client(ctx)?
                .post(&url)
                .header("x-api-key", &ctx.api_key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json")
                .body("{}"),
            ctx,
        )
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Validation request failed: {e}")))?;
        let status = resp.status().as_u16();
        Ok(status != 401 && status != 403)
    }

    async fn embed(
        &self,
        _ctx: &ProviderRequestContext,
        _request: EmbedRequest,
    ) -> Result<EmbedResponse> {
        Err(AQBotError::Provider("Anthropic does not support embedding API. Please use an OpenAI-compatible or Gemini provider for embeddings.".into()))
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn anthropic_usage_adds_cache_tokens_back_into_prompt_tokens() {
        let usage: AnthropicUsage = serde_json::from_value(json!({
            "input_tokens": 12,
            "output_tokens": 30,
            "cache_read_input_tokens": 9000,
            "cache_creation_input_tokens": 500
        }))
        .unwrap();
        let usage = usage.to_token_usage();
        assert_eq!(usage.prompt_tokens, 9512);
        assert_eq!(usage.completion_tokens, 30);
        assert_eq!(usage.total_tokens, 9542);
        assert_eq!(usage.cache_read_tokens, Some(9000));
        assert_eq!(usage.cache_write_tokens, Some(500));
    }

    #[test]
    fn anthropic_usage_without_cache_fields() {
        let usage: AnthropicUsage =
            serde_json::from_value(json!({ "input_tokens": 12, "output_tokens": 30 })).unwrap();
        let usage = usage.to_token_usage();
        assert_eq!(usage.prompt_tokens, 12);
        assert_eq!(usage.cache_read_tokens, None);
    }

    #[test]
    fn anthropic_stream_usage_merges_start_and_delta_events() {
        let mut state = AnthropicStreamUsage::default();
        state.absorb(&json!({
            "input_tokens": 8,
            "output_tokens": 1,
            "cache_read_input_tokens": 4000,
            "cache_creation_input_tokens": 0
        }));
        // message_delta usually carries only the cumulative output count.
        state.absorb(&json!({ "output_tokens": 256 }));
        let usage = state.to_token_usage();
        assert_eq!(usage.prompt_tokens, 4008);
        assert_eq!(usage.completion_tokens, 256);
        assert_eq!(usage.cache_read_tokens, Some(4000));
        assert_eq!(usage.cache_write_tokens, Some(0));
    }
}

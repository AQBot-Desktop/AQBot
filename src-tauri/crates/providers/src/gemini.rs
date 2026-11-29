use aqbot_core::error::{AQBotError, Result};
use aqbot_core::types::*;
use async_trait::async_trait;
use futures::Stream;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::pin::Pin;

use crate::reasoning::{resolve_reasoning, ReasoningStyle};
use crate::{
    build_http_client, incomplete_stream_error, parse_base64_data_url, spawn_abortable_stream,
    ProviderAdapter, ProviderRequestContext,
};

const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

pub struct GeminiAdapter {
    client: reqwest::Client,
}

impl GeminiAdapter {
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

    fn get_client(&self, ctx: &ProviderRequestContext) -> Result<reqwest::Client> {
        match &ctx.proxy_config {
            Some(c) if c.proxy_type.as_deref() != Some("none") => build_http_client(Some(c)),
            _ => Ok(self.client.clone()),
        }
    }
}

// --- Internal types ---

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest {
    contents: Vec<GeminiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<GeminiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation_config: Option<GeminiGenerationConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<GeminiToolDeclaration>>,
}

#[derive(Serialize, Deserialize)]
struct GeminiContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    parts: Vec<GeminiPart>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiPart {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thought: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inline_data: Option<GeminiInlineData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    function_call: Option<GeminiFunctionCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    function_response: Option<GeminiFunctionResponse>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiFunctionCall {
    name: String,
    args: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiFunctionResponse {
    name: String,
    response: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiInlineData {
    mime_type: String,
    data: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_config: Option<GeminiThinkingConfig>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiThinkingConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_budget: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_level: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiResponse {
    error: Option<serde_json::Value>,
    prompt_feedback: Option<serde_json::Value>,
    candidates: Option<Vec<GeminiCandidate>>,
    usage_metadata: Option<GeminiUsageMetadata>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: Option<GeminiContent>,
    #[serde(default, rename = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiUsageMetadata {
    prompt_token_count: Option<u32>,
    candidates_token_count: Option<u32>,
    total_token_count: Option<u32>,
    /// Cached-content hits; already included in `prompt_token_count`.
    cached_content_token_count: Option<u32>,
}

impl GeminiUsageMetadata {
    fn to_token_usage(&self) -> TokenUsage {
        TokenUsage {
            prompt_tokens: self.prompt_token_count.unwrap_or(0),
            completion_tokens: self.candidates_token_count.unwrap_or(0),
            total_tokens: self.total_token_count.unwrap_or(0),
            cache_read_tokens: self.cached_content_token_count,
            cache_write_tokens: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModelsResponse {
    models: Option<Vec<GeminiModel>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModel {
    name: String,
    display_name: Option<String>,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiToolDeclaration {
    function_declarations: Vec<GeminiFunctionDeclaration>,
}

#[derive(Serialize)]
struct GeminiFunctionDeclaration {
    name: String,
    description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameters: Option<serde_json::Value>,
}

fn convert_tools_to_gemini(tools: &Option<Vec<ChatTool>>) -> Option<Vec<GeminiToolDeclaration>> {
    tools.as_ref().map(|ts| {
        vec![GeminiToolDeclaration {
            function_declarations: ts
                .iter()
                .map(|t| GeminiFunctionDeclaration {
                    name: t.function.name.clone(),
                    description: t.function.description.clone().unwrap_or_default(),
                    parameters: t.function.parameters.clone(),
                })
                .collect(),
        }]
    })
}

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

fn convert_messages(messages: &[ChatMessage]) -> (Option<GeminiContent>, Vec<GeminiContent>) {
    let mut system_instruction = None;
    let mut contents = Vec::new();

    // Pre-build a map from tool_call_id to function name for Gemini's functionResponse
    let mut tool_id_to_name: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for msg in messages {
        if let Some(ref tcs) = msg.tool_calls {
            for tc in tcs {
                tool_id_to_name.insert(tc.id.clone(), tc.function.name.clone());
            }
        }
    }

    for msg in messages {
        if msg.role == "system" {
            let parts = match &msg.content {
                ChatContent::Text(text) => vec![GeminiPart {
                    thought: None,
                    text: Some(text.clone()),
                    inline_data: None,
                    function_call: None,
                    function_response: None,
                }],
                ChatContent::Multipart(parts) => parts
                    .iter()
                    .filter_map(|p| {
                        if let Some(text) = &p.text {
                            Some(GeminiPart {
                                thought: None,
                                text: Some(text.clone()),
                                inline_data: None,
                                function_call: None,
                                function_response: None,
                            })
                        } else if let Some(img) = &p.image_url {
                            parse_base64_data_url(&img.url).map(|(mime_type, data)| GeminiPart {
                                thought: None,
                                text: None,
                                inline_data: Some(GeminiInlineData { mime_type, data }),
                                function_call: None,
                                function_response: None,
                            })
                        } else {
                            None
                        }
                    })
                    .collect(),
            };
            system_instruction = Some(GeminiContent { role: None, parts });
            continue;
        }

        match msg.role.as_str() {
            "tool" => {
                // Gemini needs the function NAME, not the call ID
                // Look up the actual name from the tool_call_id → name map
                let tool_name = msg
                    .tool_call_id
                    .as_deref()
                    .and_then(|id| tool_id_to_name.get(id).map(|s| s.as_str()))
                    .unwrap_or("unknown");
                let result_value: serde_json::Value = serde_json::from_str(&extract_text_content(
                    &msg.content,
                ))
                .unwrap_or(serde_json::json!({ "result": extract_text_content(&msg.content) }));
                contents.push(GeminiContent {
                    role: Some("user".to_string()),
                    parts: vec![GeminiPart {
                        thought: None,
                        text: None,
                        inline_data: None,
                        function_call: None,
                        function_response: Some(GeminiFunctionResponse {
                            name: tool_name.to_string(),
                            response: result_value,
                        }),
                    }],
                });
            }
            "assistant" if msg.tool_calls.is_some() => {
                let mut parts = Vec::new();
                let text = extract_text_content(&msg.content);
                if !text.is_empty() {
                    parts.push(GeminiPart {
                        thought: None,
                        text: Some(text),
                        inline_data: None,
                        function_call: None,
                        function_response: None,
                    });
                }
                if let Some(ref tcs) = msg.tool_calls {
                    for tc in tcs {
                        let args: serde_json::Value = serde_json::from_str(&tc.function.arguments)
                            .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));
                        parts.push(GeminiPart {
                            thought: None,
                            text: None,
                            inline_data: None,
                            function_call: Some(GeminiFunctionCall {
                                name: tc.function.name.clone(),
                                args,
                            }),
                            function_response: None,
                        });
                    }
                }
                contents.push(GeminiContent {
                    role: Some("model".to_string()),
                    parts,
                });
            }
            _ => {
                let parts = match &msg.content {
                    ChatContent::Text(text) => vec![GeminiPart {
                        thought: None,
                        text: Some(text.clone()),
                        inline_data: None,
                        function_call: None,
                        function_response: None,
                    }],
                    ChatContent::Multipart(parts) => parts
                        .iter()
                        .filter_map(|p| {
                            if let Some(text) = &p.text {
                                Some(GeminiPart {
                                    thought: None,
                                    text: Some(text.clone()),
                                    inline_data: None,
                                    function_call: None,
                                    function_response: None,
                                })
                            } else if let Some(img) = &p.image_url {
                                parse_base64_data_url(&img.url).map(|(mime_type, data)| {
                                    GeminiPart {
                                        thought: None,
                                        text: None,
                                        inline_data: Some(GeminiInlineData { mime_type, data }),
                                        function_call: None,
                                        function_response: None,
                                    }
                                })
                            } else {
                                None
                            }
                        })
                        .collect(),
                };

                let role = match msg.role.as_str() {
                    "assistant" => "model",
                    other => other,
                };

                contents.push(GeminiContent {
                    role: Some(role.to_string()),
                    parts,
                });
            }
        }
    }

    (system_instruction, contents)
}

fn make_gen_config(request: &ChatRequest) -> Option<GeminiGenerationConfig> {
    let model_id = request.model.to_lowercase();
    let default_style =
        if model_id.contains("3.") || model_id.contains("gemini-3") || model_id.contains("-3-") {
            ReasoningStyle::GeminiThinkingLevel
        } else {
            ReasoningStyle::GeminiThinkingBudget
        };
    let thinking_config = resolve_reasoning(request, default_style).map(|r| GeminiThinkingConfig {
        thinking_budget: r.budget_tokens,
        thinking_level: r.thinking_level,
    });
    if request.temperature.is_some()
        || request.top_p.is_some()
        || request.max_tokens.is_some()
        || thinking_config.is_some()
    {
        Some(GeminiGenerationConfig {
            temperature: request.temperature,
            top_p: request.top_p,
            max_output_tokens: request.max_tokens,
            thinking_config,
        })
    } else {
        None
    }
}

fn usage_from_meta(meta: Option<GeminiUsageMetadata>) -> TokenUsage {
    meta.as_ref()
        .map(GeminiUsageMetadata::to_token_usage)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gemini_usage_reads_cached_content_token_count() {
        let meta: GeminiUsageMetadata = serde_json::from_value(json!({
            "promptTokenCount": 5000,
            "candidatesTokenCount": 100,
            "totalTokenCount": 5100,
            "cachedContentTokenCount": 4096
        }))
        .unwrap();
        let usage = meta.to_token_usage();
        assert_eq!(usage.prompt_tokens, 5000);
        assert_eq!(usage.cache_read_tokens, Some(4096));

        let meta: GeminiUsageMetadata = serde_json::from_value(json!({
            "promptTokenCount": 10,
            "candidatesTokenCount": 2,
            "totalTokenCount": 12
        }))
        .unwrap();
        assert_eq!(meta.to_token_usage().cache_read_tokens, None);
    }

    #[test]
    fn convert_messages_keeps_inline_image_parts() {
        let (_, contents) = convert_messages(&[ChatMessage {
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
            serde_json::to_value(&contents[0]).unwrap(),
            json!({
                "role": "user",
                "parts": [
                    { "text": "Describe this image" },
                    {
                        "inlineData": {
                            "mimeType": "image/png",
                            "data": "YWJj"
                        }
                    }
                ]
            })
        );
    }

    fn request(
        model: &str,
        thinking_level: Option<&str>,
        thinking_budget: Option<u32>,
    ) -> ChatRequest {
        ChatRequest {
            model: model.to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: ChatContent::Text("hi".to_string()),
                reasoning_content: None,
                tool_calls: None,
                tool_call_id: None,
            }],
            stream: false,
            temperature: Some(0.7),
            top_p: None,
            max_tokens: None,
            tools: None,
            thinking_budget,
            thinking_level: thinking_level.map(str::to_string),
            reasoning_profile: Some("gemini_thinking_level".to_string()),
            use_max_completion_tokens: None,
            thinking_param_style: None,
            extra_body: None,
        }
    }

    #[test]
    fn make_gen_config_sends_thinking_level_for_gemini_3() {
        let config = make_gen_config(&request("gemini-3.1-flash", Some("minimal"), Some(8192)))
            .expect("generation config");
        let thinking = config.thinking_config.expect("thinking config");

        assert_eq!(thinking.thinking_level.as_deref(), Some("minimal"));
        assert_eq!(thinking.thinking_budget, None);
    }
}

fn simple_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("gemini-{ts:x}")
}

#[async_trait]
impl ProviderAdapter for GeminiAdapter {
    async fn chat(
        &self,
        ctx: &ProviderRequestContext,
        request: ChatRequest,
    ) -> Result<ChatResponse> {
        let base_url = Self::base_url(ctx);
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            base_url, request.model, ctx.api_key
        );

        let (system_instruction, contents) = convert_messages(&request.messages);
        let body = GeminiRequest {
            contents,
            system_instruction,
            generation_config: make_gen_config(&request),
            tools: convert_tools_to_gemini(&request.tools),
        };

        let resp = crate::apply_request_headers(self.get_client(ctx)?.post(&url).json(&body), ctx)
            .send()
            .await
            .map_err(|e| AQBotError::Provider(format!("Request failed: {e}")))?;

        if !resp.status().is_success() {
            let s = resp.status();
            let t = resp.text().await.unwrap_or_default();
            return Err(AQBotError::Provider(format!("Gemini API error {s}: {t}")));
        }

        let gr: GeminiResponse = resp
            .json()
            .await
            .map_err(|e| AQBotError::Provider(format!("Parse error: {e}")))?;

        let parts = gr
            .candidates
            .as_ref()
            .and_then(|c| c.first())
            .and_then(|c| c.content.as_ref())
            .map(|c| &c.parts);

        let mut content = String::new();
        let mut tool_calls: Vec<aqbot_core::types::ToolCall> = Vec::new();

        if let Some(parts) = parts {
            for part in parts {
                if let Some(ref text) = part.text {
                    content.push_str(text);
                }
                if let Some(ref fc) = part.function_call {
                    tool_calls.push(aqbot_core::types::ToolCall {
                        id: format!(
                            "gemini_{}",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_nanos())
                                .unwrap_or(0)
                        ),
                        call_type: "function".to_string(),
                        function: aqbot_core::types::ToolCallFunction {
                            name: fc.name.clone(),
                            arguments: serde_json::to_string(&fc.args).unwrap_or_default(),
                        },
                    });
                }
            }
        }

        Ok(ChatResponse {
            id: simple_id(),
            model: request.model,
            content,
            thinking: None,
            usage: usage_from_meta(gr.usage_metadata),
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
        let base_url = Self::base_url(ctx);
        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse&key={}",
            base_url, request.model, api_key
        );

        let (system_instruction, contents) = convert_messages(&request.messages);
        let body = GeminiRequest {
            contents,
            system_instruction,
            generation_config: make_gen_config(&request),
            tools: convert_tools_to_gemini(&request.tools),
        };

        spawn_abortable_stream(move |tx| async move {
            let resp = match crate::apply_stream_headers_to_request(
                client.post(&url).json(&body),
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
                        "Gemini API error {s}: {t}"
                    ))));
                    return;
                }
                Err(e) => {
                    let _ = tx.unbounded_send(Err(AQBotError::Provider(format!(
                        "Request failed: {}",
                        e.without_url()
                    ))));
                    return;
                }
            };

            let events = crate::sse::parse_sse_stream(resp.bytes_stream());
            futures::pin_mut!(events);
            let mut finish_reason = None;
            let mut latest_usage: Option<TokenUsage> = None;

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
                let gr = match serde_json::from_str::<GeminiResponse>(data) {
                    Ok(value) => value,
                    Err(_) => {
                        let _ = tx.unbounded_send(Err(AQBotError::Provider(
                            "Malformed stream event".into(),
                        )));
                        return;
                    }
                };
                if let Some(error) = &gr.error {
                    let message = error
                        .get("message")
                        .and_then(|value| value.as_str())
                        .unwrap_or("Gemini stream error");
                    let _ = tx.unbounded_send(Err(AQBotError::Provider(message.to_string())));
                    return;
                }
                if gr
                    .prompt_feedback
                    .as_ref()
                    .and_then(|feedback| feedback.get("blockReason"))
                    .and_then(|reason| reason.as_str())
                    .is_some_and(|reason| {
                        !reason.is_empty() && reason != "BLOCK_REASON_UNSPECIFIED"
                    })
                {
                    finish_reason = Some(ChatFinishReason::ContentFilter);
                }
                let candidate = gr.candidates.as_ref().and_then(|c| c.first());
                if let Some(reason) = candidate.and_then(|c| c.finish_reason.as_deref()) {
                    finish_reason = Some(ChatFinishReason::from_gemini(reason));
                }
                let parts = candidate.and_then(|c| c.content.as_ref()).map(|c| &c.parts);
                let mut content = String::new();
                let mut thinking = String::new();
                let mut tool_calls_vec: Vec<aqbot_core::types::ToolCall> = Vec::new();

                if let Some(parts) = parts {
                    for part in parts {
                        if let Some(ref text) = part.text {
                            if part.thought == Some(true) {
                                thinking.push_str(text);
                            } else {
                                content.push_str(text);
                            }
                        }
                        if let Some(ref fc) = part.function_call {
                            tool_calls_vec.push(aqbot_core::types::ToolCall {
                                id: format!(
                                    "gemini_{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_nanos())
                                        .unwrap_or(0)
                                ),
                                call_type: "function".to_string(),
                                function: aqbot_core::types::ToolCallFunction {
                                    name: fc.name.clone(),
                                    arguments: serde_json::to_string(&fc.args).unwrap_or_default(),
                                },
                            });
                        }
                    }
                }

                let tool_calls = (!tool_calls_vec.is_empty()).then_some(tool_calls_vec);
                let usage = gr
                    .usage_metadata
                    .as_ref()
                    .map(GeminiUsageMetadata::to_token_usage);
                latest_usage = usage.clone().or(latest_usage);
                let _ = tx.unbounded_send(Ok(ChatStreamChunk {
                    content: (!content.is_empty()).then_some(content),
                    thinking: (!thinking.is_empty()).then_some(thinking),
                    done: false,
                    is_final: None,
                    usage,
                    tool_calls,
                    finish_reason: None,
                }));
            }

            if finish_reason.is_some() {
                let _ = tx.unbounded_send(Ok(ChatStreamChunk {
                    content: None,
                    thinking: None,
                    done: true,
                    is_final: None,
                    usage: latest_usage,
                    tool_calls: None,
                    finish_reason,
                }));
                return;
            }
            let _ = tx.unbounded_send(Err(incomplete_stream_error()));
        })
    }

    async fn list_models(&self, ctx: &ProviderRequestContext) -> Result<Vec<Model>> {
        let url = format!(
            "{}?key={}",
            crate::resolve_models_url(&Self::base_url(ctx)),
            ctx.api_key
        );

        let resp = crate::apply_request_headers(self.get_client(ctx)?.get(&url), ctx)
            .send()
            .await
            .map_err(|e| AQBotError::Provider(format!("Request failed: {e}")))?;

        if !resp.status().is_success() {
            let s = resp.status();
            let t = resp.text().await.unwrap_or_default();
            return Err(AQBotError::Provider(format!("Gemini API error {s}: {t}")));
        }

        let models: GeminiModelsResponse = resp
            .json()
            .await
            .map_err(|e| AQBotError::Provider(format!("Parse error: {e}")))?;

        Ok(models
            .models
            .unwrap_or_default()
            .into_iter()
            .map(|m| {
                let model_id = m
                    .name
                    .strip_prefix("models/")
                    .unwrap_or(&m.name)
                    .to_string();
                let name = m.display_name.unwrap_or_else(|| model_id.clone());
                let (model_type, capabilities) =
                    infer_model_type_and_capabilities(&model_id, &name);
                let image_config = (model_type == ModelType::Image).then(|| {
                    let normalized = model_id.to_ascii_lowercase();
                    let mode = if normalized.starts_with("imagen-")
                        || m.supported_generation_methods
                            .iter()
                            .any(|method| method.eq_ignore_ascii_case("predict"))
                    {
                        "predict"
                    } else if normalized.contains("3.1-flash-image")
                        || normalized.contains("3.1-flash-lite-image")
                        || normalized.contains("3-pro-image")
                    {
                        "interactions"
                    } else {
                        "generate_content"
                    };
                    serde_json::json!({ "gemini_api_mode": mode })
                });
                Model {
                    provider_id: ctx.provider_id.clone(),
                    model_id: model_id.clone(),
                    name,
                    group_name: None,
                    model_type,
                    capabilities,
                    context_window: None,
                    max_output_tokens: None,
                    enabled: true,
                    param_overrides: None,
                    image_config,
                    metadata_state: None,
                    aliases: Vec::new(),
                    icon: None,
                }
            })
            .collect())
    }

    async fn embed(
        &self,
        ctx: &ProviderRequestContext,
        request: EmbedRequest,
    ) -> Result<EmbedResponse> {
        let base_url = Self::base_url(ctx);
        let url = format!(
            "{}/models/{}:batchEmbedContents?key={}",
            base_url, request.model, ctx.api_key
        );

        let requests: Vec<serde_json::Value> = request
            .input
            .iter()
            .map(|text| {
                let mut req = serde_json::json!({
                    "model": format!("models/{}", request.model),
                    "content": { "parts": [{ "text": text }] }
                });
                if let Some(dims) = request.dimensions {
                    req["outputDimensionality"] = serde_json::json!(dims);
                }
                req
            })
            .collect();

        let body = serde_json::json!({ "requests": requests });

        let resp = crate::apply_request_headers(self.get_client(ctx)?.post(&url).json(&body), ctx)
            .send()
            .await
            .map_err(|e| AQBotError::Provider(format!("Gemini embed request failed: {e}")))?;

        if !resp.status().is_success() {
            let s = resp.status();
            let t = resp.text().await.unwrap_or_default();
            return Err(AQBotError::Provider(format!(
                "Gemini embed API error {s}: {t}"
            )));
        }

        #[derive(Deserialize)]
        struct GeminiBatchEmbedResponse {
            embeddings: Vec<GeminiEmbedValues>,
        }
        #[derive(Deserialize)]
        struct GeminiEmbedValues {
            values: Vec<f32>,
        }

        let result: GeminiBatchEmbedResponse = resp
            .json()
            .await
            .map_err(|e| AQBotError::Provider(format!("Gemini embed parse error: {e}")))?;

        let dimensions = result
            .embeddings
            .first()
            .map(|e| e.values.len())
            .unwrap_or(0);
        let embeddings: Vec<Vec<f32>> = result.embeddings.into_iter().map(|e| e.values).collect();

        Ok(EmbedResponse {
            embeddings,
            dimensions,
        })
    }
}

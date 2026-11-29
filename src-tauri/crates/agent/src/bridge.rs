//! AQBotProviderBridge: adapts AQBot's ProviderAdapter to the SDK's LLMProvider trait.

use async_trait::async_trait;
use futures::StreamExt;
use open_agent_sdk::api::provider::ProviderRequest;
use open_agent_sdk::api::ApiError;
use open_agent_sdk::types::{ImageContentSource, ToolResultContentBlock};
use open_agent_sdk::{
    ApiType, ContentBlock, LLMProvider, Message, MessageRole, ProviderResponse, SDKMessage, Usage,
};

use aqbot_core::types::{
    ChatContent, ChatFinishReason, ChatMessage, ChatRequest, ChatTool, ChatToolFunction,
    ContentPart, ImageUrl, ModelParamOverrides, TokenUsage, ToolCall, ToolCallFunction,
};
use aqbot_providers::{ProviderAdapter, ProviderRequestContext};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// Bridge between AQBot providers and the open-agent-sdk LLMProvider interface.
pub struct AQBotProviderBridge {
    adapter: Arc<dyn ProviderAdapter>,
    ctx: ProviderRequestContext,
    api_type: ApiType,
    model_param_overrides: Option<ModelParamOverrides>,
    model_max_output_tokens: Option<u32>,
    app: Option<tauri::AppHandle>,
    conversation_id: Option<String>,
    first_packet_timeout: Option<Duration>,
    idle_timeout: Option<Duration>,
}

impl AQBotProviderBridge {
    pub fn new(
        adapter: Arc<dyn ProviderAdapter>,
        ctx: ProviderRequestContext,
        provider_type: &str,
    ) -> Result<Self, String> {
        let api_type = match provider_type {
            "anthropic" => ApiType::AnthropicMessages,
            "openai" => ApiType::OpenAICompletions,
            "gemini" => ApiType::OpenAICompletions,
            "custom" => ApiType::OpenAICompletions,
            "openai_responses" => ApiType::OpenAICompletions,
            "deepseek" => ApiType::OpenAICompletions,
            "xai" => ApiType::OpenAICompletions,
            "glm" => ApiType::OpenAICompletions,
            "siliconflow" => ApiType::OpenAICompletions,
            other => {
                tracing::warn!(
                    "Unknown provider type '{}', defaulting to OpenAI compat",
                    other
                );
                ApiType::OpenAICompletions
            }
        };

        Ok(Self {
            adapter,
            ctx,
            api_type,
            model_param_overrides: None,
            model_max_output_tokens: None,
            app: None,
            conversation_id: None,
            first_packet_timeout: Some(Duration::from_secs(180)),
            idle_timeout: Some(Duration::from_secs(90)),
        })
    }

    pub fn with_model_param_overrides(mut self, overrides: Option<ModelParamOverrides>) -> Self {
        self.model_param_overrides = overrides;
        self
    }

    pub fn with_model_max_output_tokens(mut self, max_output_tokens: Option<u32>) -> Self {
        self.model_max_output_tokens = max_output_tokens;
        self
    }

    /// Attach a Tauri AppHandle for streaming text chunks to the frontend.
    pub fn with_app(mut self, app: tauri::AppHandle, conversation_id: String) -> Self {
        self.app = Some(app);
        self.conversation_id = Some(conversation_id);
        self
    }

    pub fn with_stream_timeouts(
        mut self,
        first_packet: Option<Duration>,
        idle: Option<Duration>,
    ) -> Self {
        self.first_packet_timeout = first_packet;
        self.idle_timeout = idle;
        self
    }
}

#[async_trait]
impl LLMProvider for AQBotProviderBridge {
    fn api_type(&self) -> ApiType {
        self.api_type.clone()
    }

    async fn create_message(
        &self,
        request: ProviderRequest<'_>,
        stream_tx: Option<tokio::sync::mpsc::Sender<SDKMessage>>,
    ) -> Result<ProviderResponse, ApiError> {
        let chat_request = convert_request(
            request,
            self.model_param_overrides.as_ref(),
            self.model_max_output_tokens,
        );

        let mut stream = self.adapter.chat_stream(&self.ctx, chat_request);
        let mut accumulated_text = String::new();
        let mut accumulated_thinking = String::new();
        let mut final_tool_calls: Option<Vec<ToolCall>> = None;
        let mut final_usage: Option<TokenUsage> = None;
        let mut emitted_delta = false;
        let mut finish_reason = None;

        if let Some(ref tx) = stream_tx {
            let _ = tx
                .send(SDKMessage::Stage {
                    stage: "waiting_model".to_string(),
                    retry_attempt: None,
                    retry_wait_ms: None,
                })
                .await;
        }

        loop {
            let timeout = if emitted_delta {
                self.idle_timeout
            } else {
                self.first_packet_timeout
            };
            let next = match timeout {
                Some(limit) => match tokio::time::timeout(limit, stream.next()).await {
                    Ok(item) => item,
                    Err(_) => {
                        let phase = if emitted_delta {
                            "idle"
                        } else {
                            "first_packet"
                        };
                        return Err(ApiError::StreamTimeout {
                            phase: phase.to_string(),
                            timeout_secs: limit.as_secs(),
                        });
                    }
                },
                None => stream.next().await,
            };

            match next {
                Some(Ok(chunk)) => {
                    if chunk.finish_reason.is_some() {
                        finish_reason = chunk.finish_reason;
                    }
                    let mut chunk_has_delta = false;
                    if let Some(ref text) = chunk.content {
                        if !text.is_empty() {
                            chunk_has_delta = true;
                            accumulated_text.push_str(text);

                            if let Some(ref tx) = stream_tx {
                                // Deltas are the consumer's only copy of the reply — try_send
                                // would silently drop text whenever the channel is full.
                                let _ = tx.send(SDKMessage::TextDelta { text: text.clone() }).await;
                            }
                        }
                    }

                    if let Some(ref thinking) = chunk.thinking {
                        if !thinking.is_empty() {
                            chunk_has_delta = true;
                            accumulated_thinking.push_str(thinking);

                            if let Some(ref tx) = stream_tx {
                                let _ = tx
                                    .send(SDKMessage::ThinkingDelta {
                                        thinking: thinking.clone(),
                                    })
                                    .await;
                            }
                        }
                    }

                    if chunk
                        .tool_calls
                        .as_ref()
                        .is_some_and(|calls| !calls.is_empty())
                    {
                        chunk_has_delta = true;
                        final_tool_calls.clone_from(&chunk.tool_calls);
                    }

                    if chunk.usage.is_some() {
                        final_usage.clone_from(&chunk.usage);
                    }

                    if chunk_has_delta && !emitted_delta {
                        emitted_delta = true;
                        if let Some(ref tx) = stream_tx {
                            let _ = tx
                                .send(SDKMessage::Stage {
                                    stage: "streaming".to_string(),
                                    retry_attempt: None,
                                    retry_wait_ms: None,
                                })
                                .await;
                        }
                    }

                    if chunk.done {
                        if finish_reason == Some(ChatFinishReason::OutputLimit)
                            && final_tool_calls
                                .as_ref()
                                .is_some_and(|calls| !calls.is_empty())
                        {
                            return Err(ApiError::StreamInterrupted(
                                "Output limit reached before tool calls completed".into(),
                            ));
                        }
                        if finish_reason == Some(ChatFinishReason::ContentFilter) {
                            return Err(ApiError::StreamInterrupted(
                                "Provider filtered the response".into(),
                            ));
                        }
                        break;
                    }
                }
                Some(Err(error)) => {
                    if emitted_delta {
                        return Err(ApiError::StreamInterrupted(error.to_string()));
                    }
                    return Err(classify_provider_error(error));
                }
                None => {
                    return Err(ApiError::StreamInterrupted(
                        "Stream ended without a protocol terminal event".into(),
                    ))
                }
            }
        }

        let usage = final_usage.unwrap_or_default();

        let response = aqbot_core::types::ChatResponse {
            id: String::new(),
            model: String::new(),
            content: accumulated_text,
            thinking: if accumulated_thinking.is_empty() {
                None
            } else {
                Some(accumulated_thinking)
            },
            usage,
            tool_calls: final_tool_calls,
        };

        let mut converted = convert_response(response);
        if finish_reason == Some(ChatFinishReason::OutputLimit) {
            // The SDK loop treats end_turn and max_tokens alike, so this log
            // is currently the only trace of an output-limit truncation.
            tracing::warn!(
                "[agent] Provider stopped at the output-token limit; the reply may be incomplete"
            );
            converted.stop_reason = Some("max_tokens".into());
        }
        Ok(converted)
    }
}

// ---------------------------------------------------------------------------
// SDK ProviderRequest → AQBot ChatRequest
// ---------------------------------------------------------------------------

fn convert_request(
    request: ProviderRequest<'_>,
    model_param_overrides: Option<&ModelParamOverrides>,
    model_max_output_tokens: Option<u32>,
) -> ChatRequest {
    let messages: Vec<ChatMessage> = request
        .messages
        .iter()
        .flat_map(convert_sdk_message_to_chat_messages)
        .collect();

    let tools: Option<Vec<ChatTool>> = request.tools.as_ref().map(|tools| {
        tools
            .iter()
            .map(|t| ChatTool {
                r#type: "function".to_string(),
                function: ChatToolFunction {
                    name: t.name.clone(),
                    description: Some(t.description.clone()),
                    parameters: Some(t.input_schema.clone()),
                },
            })
            .collect()
    });

    let system_text: Option<String> = request.system.as_ref().map(|blocks| {
        blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    });

    let mut final_messages = Vec::new();
    if let Some(sys) = system_text {
        final_messages.push(ChatMessage {
            role: if model_param_overrides.and_then(|overrides| overrides.no_system_role)
                == Some(true)
            {
                "user"
            } else {
                "system"
            }
            .to_string(),
            content: ChatContent::Text(sys),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
        });
    }
    final_messages.extend(messages);

    let force_model_max_tokens =
        model_param_overrides.and_then(|overrides| overrides.force_max_tokens) == Some(true);
    let configured_max_tokens = if request.max_tokens > 0 {
        Some(request.max_tokens as u32)
    } else if force_model_max_tokens {
        model_param_overrides
            .and_then(|overrides| overrides.max_tokens)
            .or(Some(4096))
    } else {
        None
    };
    let max_tokens = match (configured_max_tokens, model_max_output_tokens) {
        (Some(configured), Some(limit)) if configured > limit => {
            tracing::warn!(
                configured_max_tokens = configured,
                model_max_output_tokens = limit,
                "Clamped agent output tokens to the model metadata limit"
            );
            Some(limit)
        }
        (configured, _) => configured,
    };

    ChatRequest {
        model: request.model.to_string(),
        messages: final_messages,
        stream: true,
        temperature: None,
        top_p: None,
        max_tokens,
        tools,
        thinking_budget: request
            .thinking
            .as_ref()
            .and_then(|t| t.budget_tokens.map(|b| b as u32)),
        thinking_level: None,
        reasoning_profile: model_param_overrides
            .and_then(|overrides| overrides.reasoning_profile.clone()),
        use_max_completion_tokens: model_param_overrides
            .and_then(|overrides| overrides.use_max_completion_tokens),
        thinking_param_style: model_param_overrides
            .and_then(|overrides| overrides.thinking_param_style.clone()),
        extra_body: model_param_overrides.and_then(|overrides| overrides.extra_body.clone()),
    }
}

/// Convert a single SDK Message into one or more AQBot ChatMessages.
/// ToolResult content blocks become separate tool-role messages.
fn convert_sdk_message_to_chat_messages(msg: &Message) -> Vec<ChatMessage> {
    let role = match msg.role {
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
    };

    let mut text_parts: Vec<String> = Vec::new();
    let mut thinking_parts: Vec<String> = Vec::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut tool_results: Vec<(String, String)> = Vec::new();
    let mut image_parts: Vec<ImageContentSource> = Vec::new();

    for block in &msg.content {
        match block {
            ContentBlock::Text { text } => {
                text_parts.push(text.clone());
            }
            ContentBlock::ToolUse { id, name, input } => {
                tool_calls.push(ToolCall {
                    id: id.clone(),
                    call_type: "function".to_string(),
                    function: ToolCallFunction {
                        name: name.clone(),
                        arguments: serde_json::to_string(input).unwrap_or_default(),
                    },
                });
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error: _,
            } => {
                let text = content
                    .iter()
                    .filter_map(|c| match c {
                        ToolResultContentBlock::Text { text } => Some(text.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                tool_results.push((tool_use_id.clone(), text));
            }
            ContentBlock::Thinking { thinking, .. } => {
                if msg.role == MessageRole::Assistant && !thinking.is_empty() {
                    thinking_parts.push(thinking.clone());
                }
            }
            ContentBlock::Image { source } => {
                image_parts.push(source.clone());
            }
        }
    }

    let mut result = Vec::new();

    if role == "assistant" {
        let content = if text_parts.is_empty() {
            ChatContent::Text(String::new())
        } else {
            ChatContent::Text(text_parts.join(""))
        };

        result.push(ChatMessage {
            role: "assistant".to_string(),
            content,
            reasoning_content: if thinking_parts.is_empty() {
                None
            } else {
                Some(thinking_parts.join(""))
            },
            tool_calls: if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
            tool_call_id: None,
        });
    } else if !tool_results.is_empty() {
        for (tool_use_id, text) in tool_results {
            result.push(ChatMessage {
                role: "tool".to_string(),
                content: ChatContent::Text(text),
                reasoning_content: None,
                tool_calls: None,
                tool_call_id: Some(tool_use_id),
            });
        }
    } else {
        let content = if !image_parts.is_empty() {
            let mut parts: Vec<ContentPart> = text_parts
                .iter()
                .map(|t| ContentPart {
                    r#type: "text".to_string(),
                    text: Some(t.clone()),
                    image_url: None,
                })
                .collect();
            for img in &image_parts {
                parts.push(ContentPart {
                    r#type: "image_url".to_string(),
                    text: None,
                    image_url: Some(ImageUrl {
                        url: format!("data:{};base64,{}", img.media_type, img.data),
                    }),
                });
            }
            ChatContent::Multipart(parts)
        } else {
            ChatContent::Text(text_parts.join(""))
        };

        result.push(ChatMessage {
            role: role.to_string(),
            content,
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
        });
    }

    result
}

// ---------------------------------------------------------------------------
// AQBot ChatResponse → SDK ProviderResponse
// ---------------------------------------------------------------------------

fn convert_response(response: aqbot_core::types::ChatResponse) -> ProviderResponse {
    let mut content_blocks: Vec<ContentBlock> = Vec::new();

    if let Some(thinking) = &response.thinking {
        if !thinking.is_empty() {
            content_blocks.push(ContentBlock::Thinking {
                thinking: thinking.clone(),
                signature: None,
            });
        }
    }

    if !response.content.is_empty() {
        content_blocks.push(ContentBlock::Text {
            text: response.content.clone(),
        });
    }

    if let Some(tool_calls) = &response.tool_calls {
        for tc in tool_calls {
            let input: Value = serde_json::from_str(&tc.function.arguments).unwrap_or(Value::Null);
            content_blocks.push(ContentBlock::ToolUse {
                id: tc.id.clone(),
                name: tc.function.name.clone(),
                input,
            });
        }
    }

    let stop_reason = if response
        .tool_calls
        .as_ref()
        .map_or(false, |tc| !tc.is_empty())
    {
        Some("tool_use".to_string())
    } else {
        Some("end_turn".to_string())
    };

    ProviderResponse {
        message: Message {
            role: MessageRole::Assistant,
            content: content_blocks,
        },
        usage: sdk_usage_from_token_usage(&response.usage),
        stop_reason,
    }
}

/// Convert AQBot's normalized usage (where `prompt_tokens` includes cached
/// input) into the SDK's Anthropic-style usage, where `input_tokens` counts
/// only the uncached portion and cache reads/writes are tracked separately.
fn sdk_usage_from_token_usage(usage: &TokenUsage) -> Usage {
    let cache_read = usage.cache_read_tokens.unwrap_or(0) as u64;
    let cache_write = usage.cache_write_tokens.unwrap_or(0) as u64;
    Usage {
        input_tokens: (usage.prompt_tokens as u64).saturating_sub(cache_read + cache_write),
        output_tokens: usage.completion_tokens as u64,
        cache_creation_input_tokens: cache_write,
        cache_read_input_tokens: cache_read,
    }
}

// ---------------------------------------------------------------------------
// Error classification
// ---------------------------------------------------------------------------

/// Parse an HTTP status code from provider error messages like "OpenAI API error 400 Bad Request: ..."
fn parse_http_status(err: &str) -> Option<u16> {
    for pattern in &["API error ", "error "] {
        if let Some(pos) = err.find(pattern) {
            let after = &err[pos + pattern.len()..];
            if let Some(end) = after.find(|c: char| !c.is_ascii_digit()) {
                if end > 0 {
                    if let Ok(status) = after[..end].parse::<u16>() {
                        if (100..600).contains(&status) {
                            return Some(status);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Classify a provider error into the appropriate SDK ApiError variant,
/// so the retry logic only retries truly transient errors.
fn classify_provider_error(e: aqbot_core::error::AQBotError) -> ApiError {
    let err_str = e.to_string();
    if let Some(status) = parse_http_status(&err_str) {
        if status == 401 || status == 403 {
            ApiError::AuthError(err_str)
        } else if status == 429 {
            ApiError::RateLimitError
        } else if (400..500).contains(&status) {
            // Client errors (400, 404, 422, etc.) are NOT retryable
            ApiError::HttpError {
                status,
                message: err_str,
            }
        } else {
            // 5xx errors are retryable via NetworkError mapping
            ApiError::NetworkError(err_str)
        }
    } else {
        ApiError::NetworkError(err_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_agent_sdk::api::provider::ProviderRequest;

    fn param_overrides() -> ModelParamOverrides {
        ModelParamOverrides {
            temperature: None,
            max_tokens: Some(2048),
            top_p: None,
            frequency_penalty: None,
            use_max_completion_tokens: Some(false),
            no_system_role: None,
            omit_sampling_params: None,
            force_max_tokens: None,
            thinking_param_style: Some("enable_thinking".to_string()),
            reasoning_profile: Some("siliconflow_enable_thinking".to_string()),
            reasoning_options: None,
            reasoning_default: None,
            extra_body: None,
        }
    }

    #[test]
    fn convert_request_applies_non_token_model_param_overrides() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let request = ProviderRequest {
            model: "deepseek-reasoner",
            max_tokens: 0,
            messages: &messages,
            system: None,
            tools: None,
            thinking: None,
        };

        let converted = convert_request(request, Some(&param_overrides()), None);

        assert_eq!(converted.max_tokens, None);
        assert_eq!(
            converted.reasoning_profile.as_deref(),
            Some("siliconflow_enable_thinking")
        );
        assert_eq!(converted.use_max_completion_tokens, Some(false));
        assert_eq!(
            converted.thinking_param_style.as_deref(),
            Some("enable_thinking")
        );
    }

    #[test]
    fn convert_request_uses_model_max_tokens_only_when_forced() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let request = ProviderRequest {
            model: "deepseek-reasoner",
            max_tokens: 0,
            messages: &messages,
            system: None,
            tools: None,
            thinking: None,
        };
        let mut overrides = param_overrides();
        overrides.force_max_tokens = Some(true);

        let converted = convert_request(request, Some(&overrides), None);

        assert_eq!(converted.max_tokens, Some(2048));
    }

    #[test]
    fn convert_request_prefers_sdk_max_tokens_over_model_default() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let request = ProviderRequest {
            model: "deepseek-reasoner",
            max_tokens: 8192,
            messages: &messages,
            system: None,
            tools: None,
            thinking: None,
        };

        let converted = convert_request(request, Some(&param_overrides()), None);

        assert_eq!(converted.max_tokens, Some(8192));
    }

    #[test]
    fn convert_request_clamps_sdk_max_tokens_to_model_limit() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let request = ProviderRequest {
            model: "deepseek-reasoner",
            max_tokens: 8192,
            messages: &messages,
            system: None,
            tools: None,
            thinking: None,
        };

        let converted = convert_request(request, Some(&param_overrides()), Some(4096));

        assert_eq!(converted.max_tokens, Some(4096));
    }

    #[test]
    fn assistant_thinking_block_becomes_reasoning_content() {
        let message = Message {
            role: MessageRole::Assistant,
            content: vec![
                ContentBlock::Thinking {
                    thinking: "hidden reasoning".to_string(),
                    signature: None,
                },
                ContentBlock::Text {
                    text: "final answer".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "call-1".to_string(),
                    name: "read_file".to_string(),
                    input: serde_json::json!({"path": "README.md"}),
                },
            ],
        };

        let converted = convert_sdk_message_to_chat_messages(&message);

        assert_eq!(converted.len(), 1);
        assert_eq!(
            converted[0].reasoning_content.as_deref(),
            Some("hidden reasoning")
        );
        assert!(converted[0].tool_calls.is_some());
    }

    struct PendingAdapter;

    #[async_trait::async_trait]
    impl aqbot_providers::ProviderAdapter for PendingAdapter {
        async fn chat(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::ChatRequest,
        ) -> aqbot_core::error::Result<aqbot_core::types::ChatResponse> {
            Err(aqbot_core::error::AQBotError::Provider("unused".into()))
        }

        fn chat_stream(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::ChatRequest,
        ) -> std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = aqbot_core::error::Result<aqbot_core::types::ChatStreamChunk>,
                    > + Send,
            >,
        > {
            Box::pin(futures::stream::pending())
        }

        async fn list_models(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
        ) -> aqbot_core::error::Result<Vec<aqbot_core::types::Model>> {
            Ok(Vec::new())
        }

        async fn embed(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::EmbedRequest,
        ) -> aqbot_core::error::Result<aqbot_core::types::EmbedResponse> {
            Err(aqbot_core::error::AQBotError::Provider("unused".into()))
        }
    }

    struct ScriptedAdapter {
        finish_reason: Option<ChatFinishReason>,
        fail_after_text: bool,
        tool_calls: bool,
    }

    #[async_trait::async_trait]
    impl aqbot_providers::ProviderAdapter for ScriptedAdapter {
        async fn chat(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::ChatRequest,
        ) -> aqbot_core::error::Result<aqbot_core::types::ChatResponse> {
            Err(aqbot_core::error::AQBotError::Provider("unused".into()))
        }

        fn chat_stream(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::ChatRequest,
        ) -> std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = aqbot_core::error::Result<aqbot_core::types::ChatStreamChunk>,
                    > + Send,
            >,
        > {
            let mut chunks = vec![Ok(aqbot_core::types::ChatStreamChunk {
                content: Some("partial".to_string()),
                thinking: None,
                done: false,
                is_final: None,
                usage: None,
                tool_calls: None,
                finish_reason: None,
            })];
            if self.fail_after_text {
                chunks.push(Err(aqbot_core::error::AQBotError::Provider("boom".into())));
            } else if let Some(reason) = self.finish_reason {
                chunks.push(Ok(aqbot_core::types::ChatStreamChunk {
                    done: true,
                    finish_reason: Some(reason),
                    tool_calls: self.tool_calls.then(|| {
                        vec![ToolCall {
                            id: "call_1".into(),
                            call_type: "function".into(),
                            function: ToolCallFunction {
                                name: "tool".into(),
                                arguments: "{\"incomplete\":".into(),
                            },
                        }]
                    }),
                    usage: Some(TokenUsage {
                        prompt_tokens: 3,
                        completion_tokens: 4,
                        total_tokens: 7,
                        ..Default::default()
                    }),
                    ..Default::default()
                }));
            }
            Box::pin(futures::stream::iter(chunks))
        }

        async fn list_models(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
        ) -> aqbot_core::error::Result<Vec<aqbot_core::types::Model>> {
            Ok(Vec::new())
        }

        async fn embed(
            &self,
            _ctx: &aqbot_providers::ProviderRequestContext,
            _request: aqbot_core::types::EmbedRequest,
        ) -> aqbot_core::error::Result<aqbot_core::types::EmbedResponse> {
            Err(aqbot_core::error::AQBotError::Provider("unused".into()))
        }
    }

    fn dummy_ctx() -> aqbot_providers::ProviderRequestContext {
        aqbot_providers::ProviderRequestContext {
            api_key: String::new(),
            key_id: String::new(),
            provider_id: "p".to_string(),
            base_url: None,
            api_path: None,
            aws_region: None,
            proxy_config: None,
            custom_headers: None,
        }
    }

    fn user_request(messages: &[Message]) -> ProviderRequest<'_> {
        ProviderRequest {
            model: "test-model",
            max_tokens: 16,
            messages,
            system: None,
            tools: None,
            thinking: None,
        }
    }

    #[tokio::test]
    async fn first_packet_timeout_is_not_retryable() {
        let bridge =
            AQBotProviderBridge::new(std::sync::Arc::new(PendingAdapter), dummy_ctx(), "openai")
                .unwrap()
                .with_stream_timeouts(
                    Some(Duration::from_millis(50)),
                    Some(Duration::from_secs(1)),
                );
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let error = bridge
            .create_message(user_request(&messages), None)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            ApiError::StreamTimeout { ref phase, .. } if phase == "first_packet"
        ));
        assert!(!open_agent_sdk::utils::retry::is_retryable(&error));
    }

    #[tokio::test]
    async fn provider_error_after_delta_is_stream_interrupted() {
        let bridge = AQBotProviderBridge::new(
            std::sync::Arc::new(ScriptedAdapter {
                finish_reason: None,
                fail_after_text: true,
                tool_calls: false,
            }),
            dummy_ctx(),
            "openai",
        )
        .unwrap()
        .with_stream_timeouts(None, None);
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".to_string(),
            }],
        }];
        let error = bridge
            .create_message(user_request(&messages), None)
            .await
            .unwrap_err();
        assert!(matches!(error, ApiError::StreamInterrupted(_)));
        assert!(!open_agent_sdk::utils::retry::is_retryable(&error));
    }

    #[tokio::test]
    async fn stream_output_limit_preserves_content_and_usage_while_filter_or_eof_fails() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: vec![ContentBlock::Text {
                text: "hello".into(),
            }],
        }];
        for reason in [
            Some(ChatFinishReason::OutputLimit),
            Some(ChatFinishReason::ContentFilter),
            None,
        ] {
            let bridge = AQBotProviderBridge::new(
                std::sync::Arc::new(ScriptedAdapter {
                    finish_reason: reason,
                    fail_after_text: false,
                    tool_calls: false,
                }),
                dummy_ctx(),
                "openai",
            )
            .unwrap()
            .with_stream_timeouts(None, None);
            let result = bridge.create_message(user_request(&messages), None).await;
            if reason == Some(ChatFinishReason::OutputLimit) {
                let response = result.unwrap();
                assert_eq!(response.stop_reason.as_deref(), Some("max_tokens"));
                assert_eq!(response.usage.input_tokens, 3);
                assert_eq!(response.usage.output_tokens, 4);
                assert!(
                    matches!(&response.message.content[0], ContentBlock::Text { text } if text == "partial")
                );
            } else {
                let error = result.unwrap_err();
                assert!(matches!(error, ApiError::StreamInterrupted(_)));
                assert!(!open_agent_sdk::utils::retry::is_retryable(&error));
            }
        }
    }

    #[tokio::test]
    async fn output_limit_cannot_publish_incomplete_tool_calls_to_the_agent() {
        let bridge = AQBotProviderBridge::new(
            std::sync::Arc::new(ScriptedAdapter {
                finish_reason: Some(ChatFinishReason::OutputLimit),
                fail_after_text: false,
                tool_calls: true,
            }),
            dummy_ctx(),
            "openai",
        )
        .unwrap()
        .with_stream_timeouts(None, None);
        let error = bridge
            .create_message(user_request(&[]), None)
            .await
            .unwrap_err();
        assert!(matches!(error, ApiError::StreamInterrupted(_)));
        assert!(error.to_string().contains("tool calls completed"));
        assert!(!open_agent_sdk::utils::retry::is_retryable(&error));
    }
}

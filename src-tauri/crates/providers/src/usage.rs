//! Provider-agnostic helpers for normalizing token usage, in particular the
//! prompt-cache breakdown that every vendor reports in a different shape.
//!
//! Normalized invariant (see [`TokenUsage`]): `prompt_tokens` is the total
//! input including cached portions, and `cache_read_tokens` /
//! `cache_write_tokens` are subsets of it.

use aqbot_core::types::TokenUsage;
use serde_json::Value;

/// Read a non-negative integer from an arbitrary JSON value, tolerating
/// `null`, floats and missing fields so an unexpected vendor shape never
/// breaks response parsing.
pub(crate) fn json_u32(value: Option<&Value>) -> Option<u32> {
    let value = value?;
    if let Some(n) = value.as_u64() {
        return Some(n.min(u32::MAX as u64) as u32);
    }
    value
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n.min(u32::MAX as f64) as u32)
}

/// Extract the cache breakdown from an OpenAI Chat Completions compatible
/// `usage` object, where `prompt_tokens` already includes cached input.
///
/// Supported shapes:
/// - OpenAI / Qwen / GLM / OpenRouter: `prompt_tokens_details.cached_tokens`
/// - OpenRouter: `prompt_tokens_details.cache_write_tokens`
/// - DashScope explicit cache: `prompt_tokens_details.cache_creation_input_tokens`
/// - DeepSeek: `prompt_cache_hit_tokens`
/// - Moonshot / Kimi: top-level `cached_tokens`
///
/// Returns `(cache_read_tokens, cache_write_tokens)`.
pub(crate) fn openai_chat_cache_tokens(
    prompt_tokens_details: Option<&Value>,
    prompt_cache_hit_tokens: Option<&Value>,
    top_level_cached_tokens: Option<&Value>,
) -> (Option<u32>, Option<u32>) {
    let details = prompt_tokens_details.filter(|value| value.is_object());
    let cache_read = json_u32(details.and_then(|d| d.get("cached_tokens")))
        .or_else(|| json_u32(prompt_cache_hit_tokens))
        .or_else(|| json_u32(top_level_cached_tokens));
    let cache_write = details.and_then(|d| {
        json_u32(d.get("cache_write_tokens"))
            .or_else(|| json_u32(d.get("cache_creation_input_tokens")))
    });
    (cache_read, cache_write)
}

/// Build a [`TokenUsage`] for vendors whose input count *excludes* cached
/// tokens (Anthropic Messages, Bedrock Converse). The cache read/write counts
/// are added back so `prompt_tokens` reflects the full input.
pub(crate) fn usage_with_separate_cache(
    uncached_input_tokens: u32,
    output_tokens: u32,
    cache_read_tokens: Option<u32>,
    cache_write_tokens: Option<u32>,
) -> TokenUsage {
    let prompt_tokens = uncached_input_tokens
        .saturating_add(cache_read_tokens.unwrap_or(0))
        .saturating_add(cache_write_tokens.unwrap_or(0));
    TokenUsage {
        prompt_tokens,
        completion_tokens: output_tokens,
        total_tokens: prompt_tokens.saturating_add(output_tokens),
        cache_read_tokens,
        cache_write_tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_u32_is_lenient() {
        assert_eq!(json_u32(Some(&json!(12))), Some(12));
        assert_eq!(json_u32(Some(&json!(12.0))), Some(12));
        assert_eq!(json_u32(Some(&json!(null))), None);
        assert_eq!(json_u32(Some(&json!("12"))), None);
        assert_eq!(json_u32(Some(&json!(-1))), None);
        assert_eq!(json_u32(None), None);
    }

    #[test]
    fn openai_details_cached_tokens() {
        let details = json!({ "cached_tokens": 1024, "audio_tokens": 0 });
        assert_eq!(
            openai_chat_cache_tokens(Some(&details), None, None),
            (Some(1024), None)
        );
    }

    #[test]
    fn openai_details_zero_cached_tokens_is_reported() {
        let details = json!({ "cached_tokens": 0 });
        assert_eq!(
            openai_chat_cache_tokens(Some(&details), None, None),
            (Some(0), None)
        );
    }

    #[test]
    fn openrouter_cache_write_tokens() {
        let details = json!({ "cached_tokens": 10, "cache_write_tokens": 90 });
        assert_eq!(
            openai_chat_cache_tokens(Some(&details), None, None),
            (Some(10), Some(90))
        );
    }

    #[test]
    fn dashscope_cache_creation_tokens() {
        let details = json!({ "cached_tokens": 0, "cache_creation_input_tokens": 512 });
        assert_eq!(
            openai_chat_cache_tokens(Some(&details), None, None),
            (Some(0), Some(512))
        );
    }

    #[test]
    fn deepseek_prompt_cache_hit_tokens() {
        assert_eq!(
            openai_chat_cache_tokens(None, Some(&json!(640)), None),
            (Some(640), None)
        );
    }

    #[test]
    fn moonshot_top_level_cached_tokens() {
        assert_eq!(
            openai_chat_cache_tokens(None, None, Some(&json!(300))),
            (Some(300), None)
        );
    }

    #[test]
    fn missing_cache_fields_report_none() {
        assert_eq!(
            openai_chat_cache_tokens(Some(&json!(null)), None, None),
            (None, None)
        );
        assert_eq!(openai_chat_cache_tokens(None, None, None), (None, None));
    }

    #[test]
    fn separate_cache_usage_adds_cache_back_into_prompt() {
        let usage = usage_with_separate_cache(50, 20, Some(1000), Some(200));
        assert_eq!(usage.prompt_tokens, 1250);
        assert_eq!(usage.completion_tokens, 20);
        assert_eq!(usage.total_tokens, 1270);
        assert_eq!(usage.cache_read_tokens, Some(1000));
        assert_eq!(usage.cache_write_tokens, Some(200));
    }

    #[test]
    fn separate_cache_usage_without_cache_fields() {
        let usage = usage_with_separate_cache(50, 20, None, None);
        assert_eq!(usage.prompt_tokens, 50);
        assert_eq!(usage.total_tokens, 70);
        assert_eq!(usage.cache_read_tokens, None);
        assert_eq!(usage.cache_write_tokens, None);
    }
}

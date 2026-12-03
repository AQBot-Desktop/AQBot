use std::time::Instant;

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::error::{AQBotError, Result};

// ── Response types ────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub title: String,
    pub content: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub ok: bool,
    pub query: String,
    pub results: Vec<SearchResult>,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ── Default endpoints ─────────────────────────────────────

pub fn default_endpoint(provider_type: &str) -> &'static str {
    match provider_type {
        "tavily" => "https://api.tavily.com/search",
        "zhipu" => "https://open.bigmodel.cn/api/paas/v4/web_search",
        "bocha" => "https://api.bochaai.com/v1/web-search",
        "exa" => "https://api.exa.ai/search",
        "keenable" => KEENABLE_KEYED_ENDPOINT,
        "specstream" => SPECSTREAM_ENDPOINT,
        _ => "",
    }
}

// ── Main search dispatch ──────────────────────────────────

pub async fn execute_search(
    provider_type: &str,
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<SearchResponse> {
    let start = Instant::now();

    let result = match provider_type {
        "tavily" => search_tavily(endpoint, api_key, query, max_results, timeout_ms).await,
        "zhipu" => search_zhipu(endpoint, api_key, query, max_results, timeout_ms).await,
        "bocha" => search_bocha(endpoint, api_key, query, max_results, timeout_ms).await,
        "exa" => search_exa(endpoint, api_key, query, max_results, timeout_ms).await,
        "keenable" => search_keenable(endpoint, api_key, query, max_results, timeout_ms).await,
        "specstream" => search_specstream(endpoint, api_key, query, max_results, timeout_ms).await,
        _ => {
            return Err(AQBotError::Validation(format!(
                "Unsupported provider type: {}",
                provider_type
            )));
        }
    };

    let latency = start.elapsed().as_millis() as u64;

    match result {
        Ok(results) => Ok(SearchResponse {
            ok: true,
            query: query.to_string(),
            results,
            latency_ms: latency,
            error: None,
        }),
        Err(e) => Ok(SearchResponse {
            ok: false,
            query: query.to_string(),
            results: vec![],
            latency_ms: latency,
            error: Some(e.to_string()),
        }),
    }
}

pub async fn test_provider(
    provider_type: &str,
    endpoint: Option<&str>,
    api_key: &str,
    timeout_ms: i32,
) -> TestResult {
    let resp = execute_search(provider_type, endpoint, api_key, "test", 3, timeout_ms).await;
    match resp {
        Ok(r) if r.ok => TestResult {
            ok: true,
            latency_ms: Some(r.latency_ms),
            result_count: Some(r.results.len()),
            error: None,
        },
        Ok(r) => TestResult {
            ok: false,
            latency_ms: Some(r.latency_ms),
            result_count: None,
            error: r.error,
        },
        Err(e) => TestResult {
            ok: false,
            latency_ms: None,
            result_count: None,
            error: Some(e.to_string()),
        },
    }
}

// ── Tavily ────────────────────────────────────────────────
// POST {endpoint}
// Body: { api_key, query, max_results }
// Response: { results: [{ title, content, url }] }

#[derive(Serialize)]
struct TavilyRequest<'a> {
    api_key: &'a str,
    query: &'a str,
    max_results: i32,
}

#[derive(Deserialize)]
struct TavilyResponse {
    results: Vec<TavilyResult>,
}

#[derive(Deserialize)]
struct TavilyResult {
    title: Option<String>,
    content: Option<String>,
    url: Option<String>,
}

async fn search_tavily(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let url = endpoint.unwrap_or("https://api.tavily.com/search");

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let body = TavilyRequest {
        api_key,
        query,
        max_results: max_results.max(1),
    };

    let resp = client
        .post(url)
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Tavily request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "Tavily API error {status}: {text}"
        )));
    }

    let data: TavilyResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("Tavily response parse error: {e}")))?;

    Ok(data
        .results
        .into_iter()
        .take(max_results as usize)
        .map(|r| SearchResult {
            title: r.title.unwrap_or_else(|| "No title".to_string()),
            content: r.content.unwrap_or_default(),
            url: r.url.unwrap_or_default(),
        })
        .collect())
}

// ── Keenable ──────────────────────────────────────────────
// POST {endpoint}   (default: /v1/search with X-API-Key, or /v1/search/public without a key)
// Body: { query, max_results }
// Response: { results: [{ title, url, description, snippet }] }

#[derive(Serialize)]
struct KeenableRequest<'a> {
    query: &'a str,
    max_results: i32,
}

#[derive(Deserialize)]
struct KeenableResponse {
    #[serde(default)]
    results: Vec<KeenableResult>,
}

#[derive(Deserialize)]
struct KeenableResult {
    title: Option<String>,
    url: Option<String>,
    description: Option<String>,
    snippet: Option<String>,
}

const KEENABLE_KEYED_ENDPOINT: &str = "https://api.keenable.ai/v1/search";
const KEENABLE_PUBLIC_ENDPOINT: &str = "https://api.keenable.ai/v1/search/public";
const KEENABLE_SNIPPET_MAX_CHARS: usize = 2000;

/// Picks the request URL. The default keyed endpoint requires a key, so an
/// empty key falls back to the free public endpoint; custom endpoints are kept.
fn keenable_endpoint<'a>(endpoint: Option<&'a str>, api_key: &str) -> &'a str {
    let keyless = api_key.trim().is_empty();
    match endpoint.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) if keyless && e.trim_end_matches('/') == KEENABLE_KEYED_ENDPOINT => {
            KEENABLE_PUBLIC_ENDPOINT
        }
        Some(e) => e,
        None if keyless => KEENABLE_PUBLIC_ENDPOINT,
        None => KEENABLE_KEYED_ENDPOINT,
    }
}

fn keenable_content(description: Option<String>, snippet: Option<String>) -> String {
    match description.filter(|d| !d.trim().is_empty()) {
        Some(d) => d,
        None => {
            let s = snippet.unwrap_or_default();
            if s.chars().count() > KEENABLE_SNIPPET_MAX_CHARS {
                let mut t: String = s.chars().take(KEENABLE_SNIPPET_MAX_CHARS).collect();
                t.push('…');
                t
            } else {
                s
            }
        }
    }
}

async fn search_keenable(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let api_key = api_key.trim();
    let url = keenable_endpoint(endpoint, api_key);

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let body = KeenableRequest {
        query,
        max_results: max_results.max(1),
    };

    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("X-Keenable-Title", "AQBot");
    if !api_key.is_empty() {
        req = req.header("X-API-Key", api_key);
    }

    let resp = req
        .json(&body)
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Keenable request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "Keenable API error {status}: {text}"
        )));
    }

    let data: KeenableResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("Keenable response parse error: {e}")))?;

    Ok(data
        .results
        .into_iter()
        .filter(|r| r.url.as_deref().is_some_and(|u| !u.is_empty()))
        .take(max_results.max(1) as usize)
        .map(|r| SearchResult {
            title: r.title.unwrap_or_else(|| "No title".to_string()),
            content: keenable_content(r.description, r.snippet),
            url: r.url.unwrap_or_default(),
        })
        .collect())
}

// ── SpecStream ────────────────────────────────────────────
// GET {endpoint}?q={query}&num={n}&speed=fast
// Header: Authorization: Bearer {apiKey}
// Response: { data: { sources: [{ url, title, snippet, published, highlights }] } }
// Error: { error: { code, message, details } }

const SPECSTREAM_ENDPOINT: &str = "https://api.specstream.ai/v1/web-search";
const SPECSTREAM_MAX_RESULTS: i32 = 20;

#[derive(Deserialize)]
struct SpecStreamResponse {
    #[serde(default)]
    data: Option<SpecStreamData>,
}

#[derive(Deserialize)]
struct SpecStreamData {
    #[serde(default)]
    sources: Vec<SpecStreamSource>,
}

#[derive(Deserialize)]
struct SpecStreamSource {
    title: Option<String>,
    url: Option<String>,
    snippet: Option<String>,
    #[serde(default)]
    highlights: Vec<String>,
}

#[derive(Deserialize)]
struct SpecStreamErrorResponse {
    error: SpecStreamError,
}

#[derive(Deserialize)]
struct SpecStreamError {
    message: Option<String>,
}

fn specstream_num(max_results: i32) -> i32 {
    max_results.clamp(1, SPECSTREAM_MAX_RESULTS)
}

/// Uses `snippet`, falling back to the highlights joined with a space.
fn specstream_content(source: &SpecStreamSource) -> String {
    match source.snippet.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => source.highlights.join(" "),
    }
}

/// Reads results from `data.sources`, skipping entries without a URL.
fn specstream_results(data: SpecStreamResponse, max_results: i32) -> Vec<SearchResult> {
    data.data
        .map(|d| d.sources)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.url.as_deref().is_some_and(|u| !u.trim().is_empty()))
        .take(specstream_num(max_results) as usize)
        .map(|s| SearchResult {
            content: specstream_content(&s),
            title: s.title.unwrap_or_else(|| "No title".to_string()),
            url: s.url.unwrap_or_default(),
        })
        .collect()
}

/// Prefers `error.message` from the JSON error body, else the raw body.
fn specstream_error_message(body: &str) -> String {
    serde_json::from_str::<SpecStreamErrorResponse>(body)
        .ok()
        .and_then(|e| e.error.message)
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| body.to_string())
}

async fn search_specstream(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let url = endpoint
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or(SPECSTREAM_ENDPOINT);

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let num = specstream_num(max_results).to_string();
    let url = reqwest::Url::parse_with_params(
        url,
        &[("q", query), ("num", num.as_str()), ("speed", "fast")],
    )
    .map_err(|e| AQBotError::Provider(format!("SpecStream invalid endpoint: {e}")))?;

    let resp = client
        .get(url)
        .bearer_auth(api_key.trim())
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("SpecStream request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "SpecStream API error {status}: {}",
            specstream_error_message(&text)
        )));
    }

    let data: SpecStreamResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("SpecStream response parse error: {e}")))?;

    Ok(specstream_results(data, max_results))
}

// ── Zhipu (智谱) ─────────────────────────────────────────
// POST {endpoint}
// Header: Authorization: Bearer {apiKey}
// Body: { search_query, search_engine: "search_std" }
// Response: { search_result: [{ title, content, link }] }

#[derive(Serialize)]
struct ZhipuRequest<'a> {
    search_query: &'a str,
    search_engine: &'a str,
}

#[derive(Deserialize)]
struct ZhipuResponse {
    search_result: Option<Vec<ZhipuResult>>,
}

#[derive(Deserialize)]
struct ZhipuResult {
    title: Option<String>,
    content: Option<String>,
    link: Option<String>,
}

async fn search_zhipu(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let url = endpoint.unwrap_or("https://open.bigmodel.cn/api/paas/v4/web_search");

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let body = ZhipuRequest {
        search_query: query,
        search_engine: "search_std",
    };

    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Zhipu request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "Zhipu API error {status}: {text}"
        )));
    }

    let data: ZhipuResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("Zhipu response parse error: {e}")))?;

    let results = data.search_result.unwrap_or_default();
    Ok(results
        .into_iter()
        .take(max_results as usize)
        .map(|r| SearchResult {
            title: r.title.unwrap_or_else(|| "No title".to_string()),
            content: r.content.unwrap_or_default(),
            url: r.link.unwrap_or_default(),
        })
        .collect())
}

// ── Bocha (博查) ──────────────────────────────────────────
// POST {endpoint}
// Header: Authorization: Bearer {apiKey}
// Body: { query, count, summary: true, page: 1 }
// Response: { code, data: { webPages: { value: [{ name, url, snippet, summary }] } } }

#[derive(Serialize)]
struct BochaRequest<'a> {
    query: &'a str,
    count: i32,
    summary: bool,
    page: i32,
}

#[derive(Deserialize)]
struct BochaResponse {
    code: Option<i32>,
    msg: Option<String>,
    data: Option<BochaData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BochaData {
    web_pages: Option<BochaWebPages>,
}

#[derive(Deserialize)]
struct BochaWebPages {
    value: Option<Vec<BochaWebResult>>,
}

#[derive(Deserialize)]
struct BochaWebResult {
    name: Option<String>,
    url: Option<String>,
    snippet: Option<String>,
    summary: Option<String>,
}

async fn search_bocha(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let url = endpoint.unwrap_or("https://api.bochaai.com/v1/web-search");

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let body = BochaRequest {
        query,
        count: max_results.max(1),
        summary: true,
        page: 1,
    };

    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Bocha request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "Bocha API error {status}: {text}"
        )));
    }

    let data: BochaResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("Bocha response parse error: {e}")))?;

    if data.code.unwrap_or(0) != 200 {
        return Err(AQBotError::Provider(format!(
            "Bocha search failed: {}",
            data.msg.unwrap_or_else(|| "Unknown error".to_string())
        )));
    }

    let results = data
        .data
        .and_then(|d| d.web_pages)
        .and_then(|wp| wp.value)
        .unwrap_or_default();

    Ok(results
        .into_iter()
        .take(max_results as usize)
        .map(|r| SearchResult {
            title: r.name.unwrap_or_else(|| "No title".to_string()),
            content: r.summary.or(r.snippet).unwrap_or_default(),
            url: r.url.unwrap_or_default(),
        })
        .collect())
}

// ── Exa ─────────────────────────────────────────────────
// POST {endpoint}
// Header: x-api-key: {apiKey}
// Body: { query, numResults, type: "auto", contents: { highlights: true } }
// Response: { results: [{ title, url, highlights, summary, text }] }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExaRequest<'a> {
    query: &'a str,
    num_results: i32,
    #[serde(rename = "type")]
    search_type: &'a str,
    contents: ExaContents,
}

#[derive(Serialize)]
struct ExaContents {
    highlights: bool,
}

#[derive(Deserialize)]
struct ExaResponse {
    results: Vec<ExaResult>,
}

#[derive(Deserialize)]
struct ExaResult {
    title: Option<String>,
    url: Option<String>,
    highlights: Option<Vec<String>>,
    summary: Option<String>,
    text: Option<String>,
}

fn exa_result_content(r: &ExaResult) -> String {
    r.highlights
        .as_ref()
        .filter(|highlights| !highlights.is_empty())
        .map(|highlights| highlights.join("\n\n"))
        .or_else(|| r.summary.clone())
        .or_else(|| r.text.clone())
        .unwrap_or_default()
}

fn exa_result_to_search_result(r: ExaResult) -> SearchResult {
    let content = exa_result_content(&r);
    SearchResult {
        title: r.title.unwrap_or_else(|| "No title".to_string()),
        content,
        url: r.url.unwrap_or_default(),
    }
}

async fn search_exa(
    endpoint: Option<&str>,
    api_key: &str,
    query: &str,
    max_results: i32,
    timeout_ms: i32,
) -> Result<Vec<SearchResult>> {
    let url = endpoint.unwrap_or("https://api.exa.ai/search");

    let client = Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms as u64))
        .build()
        .map_err(|e| AQBotError::Provider(format!("HTTP client error: {e}")))?;

    let body = ExaRequest {
        query,
        num_results: max_results.clamp(1, 100),
        search_type: "auto",
        contents: ExaContents { highlights: true },
    };

    let resp = client
        .post(url)
        .header("x-api-key", api_key)
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| AQBotError::Provider(format!("Exa request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AQBotError::Provider(format!(
            "Exa API error {status}: {text}"
        )));
    }

    let data: ExaResponse = resp
        .json()
        .await
        .map_err(|e| AQBotError::Provider(format!("Exa response parse error: {e}")))?;

    Ok(data
        .results
        .into_iter()
        .take(max_results.max(1) as usize)
        .map(exa_result_to_search_result)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exa_request_serializes_current_payload() {
        let body = ExaRequest {
            query: "latest docs",
            num_results: 2,
            search_type: "auto",
            contents: ExaContents { highlights: true },
        };

        assert_eq!(
            serde_json::to_value(body).unwrap(),
            json!({
                "query": "latest docs",
                "numResults": 2,
                "type": "auto",
                "contents": { "highlights": true }
            })
        );
    }

    #[test]
    fn exa_result_maps_highlights() {
        let result = exa_result_to_search_result(ExaResult {
            title: Some("Doc".into()),
            url: Some("https://example.com/doc".into()),
            highlights: Some(vec!["first".into(), "second".into()]),
            summary: Some("summary".into()),
            text: Some("text".into()),
        });

        assert_eq!(result.title, "Doc");
        assert_eq!(result.url, "https://example.com/doc");
        assert_eq!(result.content, "first\n\nsecond");
    }

    #[test]
    fn exa_result_falls_back_to_summary_then_text() {
        let summary = ExaResult {
            title: None,
            url: None,
            highlights: Some(vec![]),
            summary: Some("summary content".into()),
            text: Some("text content".into()),
        };
        let text = ExaResult {
            title: None,
            url: None,
            highlights: None,
            summary: None,
            text: Some("text content".into()),
        };

        assert_eq!(exa_result_content(&summary), "summary content");
        assert_eq!(exa_result_content(&text), "text content");
    }

    #[test]
    fn keenable_endpoint_uses_public_without_key() {
        assert_eq!(keenable_endpoint(None, ""), KEENABLE_PUBLIC_ENDPOINT);
        assert_eq!(keenable_endpoint(Some("  "), " "), KEENABLE_PUBLIC_ENDPOINT);
        assert_eq!(
            keenable_endpoint(Some("https://api.keenable.ai/v1/search/"), ""),
            KEENABLE_PUBLIC_ENDPOINT
        );
    }

    #[test]
    fn keenable_endpoint_keeps_keyed_and_custom() {
        assert_eq!(keenable_endpoint(None, "key"), KEENABLE_KEYED_ENDPOINT);
        assert_eq!(
            keenable_endpoint(Some(KEENABLE_KEYED_ENDPOINT), "key"),
            KEENABLE_KEYED_ENDPOINT
        );
        assert_eq!(
            keenable_endpoint(Some(" https://proxy.example.com/search "), ""),
            "https://proxy.example.com/search"
        );
    }

    #[test]
    fn keenable_content_prefers_description() {
        assert_eq!(
            keenable_content(Some("desc".into()), Some("snippet".into())),
            "desc"
        );
        assert_eq!(
            keenable_content(Some("  ".into()), Some("snippet".into())),
            "snippet"
        );
        assert_eq!(keenable_content(None, None), "");
    }

    #[test]
    fn keenable_content_truncates_long_snippet_by_chars() {
        let long = "字".repeat(KEENABLE_SNIPPET_MAX_CHARS + 10);
        let content = keenable_content(None, Some(long));
        assert_eq!(content.chars().count(), KEENABLE_SNIPPET_MAX_CHARS + 1);
        assert!(content.ends_with('…'));

        let exact = "a".repeat(KEENABLE_SNIPPET_MAX_CHARS);
        assert_eq!(keenable_content(None, Some(exact.clone())), exact);
    }

    fn specstream_parse(body: serde_json::Value, max_results: i32) -> Vec<SearchResult> {
        specstream_results(serde_json::from_value(body).unwrap(), max_results)
    }

    #[test]
    fn specstream_reads_sources_inside_data() {
        let results = specstream_parse(
            json!({
                "data": {
                    "sources": [
                        {
                            "url": "https://example.com/a",
                            "title": "A",
                            "snippet": "snippet a",
                            "published": "2026-01-02",
                            "highlights": ["ignored"]
                        },
                        {
                            "url": "https://example.com/b",
                            "title": null,
                            "snippet": null,
                            "published": null,
                            "highlights": ["first", "second"]
                        }
                    ]
                }
            }),
            10,
        );

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "A");
        assert_eq!(results[0].url, "https://example.com/a");
        assert_eq!(results[0].content, "snippet a");
        assert_eq!(results[1].title, "No title");
        assert_eq!(results[1].content, "first second");
    }

    #[test]
    fn specstream_ignores_top_level_sources() {
        let results = specstream_parse(
            json!({ "sources": [{ "url": "https://example.com/a", "title": "A" }] }),
            10,
        );
        assert!(results.is_empty());
    }

    #[test]
    fn specstream_skips_sources_without_url_and_caps_count() {
        let results = specstream_parse(
            json!({
                "data": {
                    "sources": [
                        { "title": "no url" },
                        { "url": "", "title": "empty url" },
                        { "url": "https://example.com/1" },
                        { "url": "https://example.com/2" },
                        { "url": "https://example.com/3" }
                    ]
                }
            }),
            2,
        );

        let urls: Vec<_> = results.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, ["https://example.com/1", "https://example.com/2"]);
    }

    #[test]
    fn specstream_num_is_clamped() {
        assert_eq!(specstream_num(0), 1);
        assert_eq!(specstream_num(5), 5);
        assert_eq!(specstream_num(50), 20);
    }

    #[test]
    fn specstream_error_message_prefers_error_message() {
        let body = json!({
            "error": { "code": "insufficient_credit", "message": "Out of credit", "details": {} }
        })
        .to_string();
        assert_eq!(specstream_error_message(&body), "Out of credit");
        assert_eq!(specstream_error_message("Bad Gateway"), "Bad Gateway");
    }

    #[test]
    fn specstream_default_endpoint() {
        assert_eq!(
            default_endpoint("specstream"),
            "https://api.specstream.ai/v1/web-search"
        );
    }
}

use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::*;
use std::collections::{HashMap, HashSet};

use crate::entity::{conversation_summaries, conversations, messages};
use crate::error::{AQBotError, Result};
use crate::types::{
    Attachment, ConversationStats, Message, MessagePage, MessageRole, MessageSummary,
    MessageWindow, MultiModelContinuationMode,
};
use crate::utils::{gen_id, now_ts};

fn parse_role(s: &str) -> MessageRole {
    match s {
        "system" => MessageRole::System,
        "user" => MessageRole::User,
        "tool" => MessageRole::Tool,
        _ => MessageRole::Assistant,
    }
}

fn role_str(role: &MessageRole) -> &'static str {
    match role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    }
}

fn parse_attachment_list(raw: &str) -> Result<Vec<Attachment>> {
    serde_json::from_str(raw)
        .map_err(|e| AQBotError::Validation(format!("Invalid message attachments JSON: {e}")))
}

fn stringify_attachment_list(attachments: &[Attachment]) -> Result<String> {
    serde_json::to_string(attachments).map_err(|e| {
        AQBotError::Validation(format!("Failed to serialize message attachments: {e}"))
    })
}

const STALE_PARTIAL_ASSISTANT_ERROR: &str = "AQBot was closed while this response was running. This stale response has been marked as failed.";
const COMPRESSION_MARKER: &str = "<!-- context-compressed -->";

// Message timestamps are second-precision and IDs are random UUIDs. SQLite's
// insertion rowid preserves the causal order for messages created in one second.
#[derive(Debug, FromQueryResult)]
struct MessageOrderCursor {
    conversation_id: String,
    is_active: i32,
    created_at: i64,
    row_id: i64,
}

async fn get_message_order_cursor(
    db: &DatabaseConnection,
    message_id: &str,
) -> Result<MessageOrderCursor> {
    MessageOrderCursor::find_by_statement(Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT conversation_id, is_active, created_at, rowid AS row_id FROM messages WHERE id = ?",
        vec![message_id.into()],
    ))
    .one(db)
    .await?
    .ok_or_else(|| AQBotError::NotFound(format!("Message {message_id}")))
}

pub(crate) fn message_from_entity(m: messages::Model) -> Result<Message> {
    Ok(Message {
        id: m.id,
        conversation_id: m.conversation_id,
        role: parse_role(&m.role),
        content: m.content,
        provider_id: m.provider_id,
        model_id: m.model_id,
        token_count: m.token_count.map(|v| v as u32),
        prompt_tokens: m.prompt_tokens.map(|v| v as u32),
        completion_tokens: m.completion_tokens.map(|v| v as u32),
        attachments: parse_attachment_list(&m.attachments)?,
        thinking: m.thinking,
        created_at: m.created_at,
        parent_message_id: m.parent_message_id,
        version_index: m.version_index,
        is_active: m.is_active == 1,
        tool_calls_json: m.tool_calls_json,
        tool_call_id: m.tool_call_id,
        status: m.status,
        tokens_per_second: m.tokens_per_second,
        first_token_latency_ms: m.first_token_latency_ms,
        cache_read_tokens: m.cache_read_tokens.map(|v| v as u32),
        cache_write_tokens: m.cache_write_tokens.map(|v| v as u32),
    })
}

pub async fn get_message(db: &DatabaseConnection, id: &str) -> Result<Message> {
    let row = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {id}")))?;
    message_from_entity(row)
}

pub async fn list_messages(db: &DatabaseConnection, conversation_id: &str) -> Result<Vec<Message>> {
    let rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .order_by_asc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Asc)
        .all(db)
        .await?;

    rows.into_iter().map(message_from_entity).collect()
}

pub async fn list_messages_for_model_context(
    db: &DatabaseConnection,
    conversation_id: &str,
) -> Result<Vec<Message>> {
    let rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(
            Condition::any().add(messages::Column::IsActive.eq(1)).add(
                Condition::all()
                    .add(messages::Column::VersionIndex.eq(-1))
                    .add(messages::Column::Role.is_in(["assistant", "tool"])),
            ),
        )
        .order_by_asc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Asc)
        .all(db)
        .await?;

    rows.into_iter().map(message_from_entity).collect()
}

pub async fn list_messages_for_model_context_candidates(
    db: &DatabaseConnection,
    conversation_id: &str,
) -> Result<Vec<Message>> {
    let rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(
            Condition::any()
                .add(
                    Condition::all()
                        .add(messages::Column::IsActive.eq(1))
                        .add(messages::Column::Role.is_in(["user", "system"])),
                )
                .add(
                    Condition::all()
                        .add(messages::Column::Role.eq("assistant"))
                        .add(messages::Column::VersionIndex.gte(0)),
                )
                .add(
                    Condition::all()
                        .add(messages::Column::VersionIndex.eq(-1))
                        .add(messages::Column::Role.is_in(["assistant", "tool"])),
                ),
        )
        .order_by_asc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Asc)
        .all(db)
        .await?;

    rows.into_iter().map(message_from_entity).collect()
}

fn continuation_version_priority(left: &Message, right: &Message) -> std::cmp::Ordering {
    left.version_index
        .cmp(&right.version_index)
        .then_with(|| left.created_at.cmp(&right.created_at))
        .then_with(|| left.id.cmp(&right.id))
}

fn latest_matching_index<F>(messages: &[Message], indices: &[usize], predicate: F) -> Option<usize>
where
    F: Fn(&Message) -> bool,
{
    indices
        .iter()
        .copied()
        .filter(|index| predicate(&messages[*index]))
        .max_by(|left, right| continuation_version_priority(&messages[*left], &messages[*right]))
}

fn select_per_model_version(
    messages: &[Message],
    indices: &[usize],
    provider_id: &str,
    model_id: &str,
) -> Option<usize> {
    let exact_non_error = |message: &Message| {
        message.provider_id.as_deref() == Some(provider_id)
            && message.model_id.as_deref() == Some(model_id)
            && message.status != "error"
    };

    latest_matching_index(messages, indices, |message| {
        exact_non_error(message) && message.is_active
    })
    .or_else(|| {
        latest_matching_index(messages, indices, |message| {
            exact_non_error(message) && message.status == "complete"
        })
    })
    .or_else(|| {
        latest_matching_index(messages, indices, |message| {
            exact_non_error(message) && message.status == "partial"
        })
    })
    .or_else(|| {
        latest_matching_index(messages, indices, |message| {
            message.is_active && message.status != "error"
        })
    })
}

fn extract_continuation_tool_call_ids(content: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    let mut remaining = content;

    while let Some(start) = remaining.find(":::mcp ") {
        let after_marker = &remaining[start + ":::mcp ".len()..];
        let line_end = after_marker.find('\n').unwrap_or(after_marker.len());
        if let Ok(value) =
            serde_json::from_str::<serde_json::Value>(after_marker[..line_end].trim())
        {
            if let Some(id) = value.get("id").and_then(serde_json::Value::as_str) {
                if !id.trim().is_empty() {
                    ids.insert(id.to_string());
                }
            }
        }
        remaining = &after_marker[line_end..];
    }

    ids
}

fn scaffold_tool_call_ids(message: &Message) -> Option<HashSet<String>> {
    let calls =
        serde_json::from_str::<Vec<serde_json::Value>>(message.tool_calls_json.as_deref()?).ok()?;
    let ids = calls
        .iter()
        .filter_map(|call| call.get("id").and_then(serde_json::Value::as_str))
        .filter(|id| !id.trim().is_empty())
        .map(str::to_string)
        .collect::<HashSet<_>>();
    (!ids.is_empty() && ids.len() == calls.len()).then_some(ids)
}

fn allowed_tool_scaffold_ids(
    messages: &[Message],
    selected_indices: &HashSet<usize>,
) -> HashSet<String> {
    let mut allowed = HashSet::new();
    for selected_index in selected_indices {
        let selected = &messages[*selected_index];
        let (Some(provider_id), Some(model_id), Some(parent_id)) = (
            selected.provider_id.as_deref(),
            selected.model_id.as_deref(),
            selected.parent_message_id.as_deref(),
        ) else {
            continue;
        };
        let display_ids = extract_continuation_tool_call_ids(&selected.content);
        if display_ids.is_empty() {
            continue;
        }

        for scaffold in messages.iter().filter(|message| {
            message.role == MessageRole::Assistant
                && message.version_index == -1
                && message.parent_message_id.as_deref() == Some(parent_id)
                && message.provider_id.as_deref() == Some(provider_id)
                && message.model_id.as_deref() == Some(model_id)
        }) {
            if scaffold_tool_call_ids(scaffold).is_some_and(|ids| ids.is_subset(&display_ids)) {
                allowed.insert(scaffold.id.clone());
            }
        }
    }
    allowed
}

pub fn project_messages_for_model_continuation(
    mut messages: Vec<Message>,
    provider_id: &str,
    model_id: &str,
) -> Vec<Message> {
    let mut versions_by_parent: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        if message.role != MessageRole::Assistant || message.version_index < 0 {
            continue;
        }
        if let Some(parent_id) = message.parent_message_id.as_ref() {
            versions_by_parent
                .entry(parent_id.clone())
                .or_default()
                .push(index);
        }
    }

    let selected_indices = versions_by_parent
        .values()
        .filter_map(|indices| select_per_model_version(&messages, indices, provider_id, model_id))
        .collect::<HashSet<_>>();
    let allowed_scaffold_ids = allowed_tool_scaffold_ids(&messages, &selected_indices);

    for (index, message) in messages.iter_mut().enumerate() {
        if message.role == MessageRole::Assistant
            && message.version_index >= 0
            && message.parent_message_id.is_some()
        {
            message.is_active = selected_indices.contains(&index);
        }
    }

    messages.retain(|message| {
        if message.version_index != -1 {
            return true;
        }
        match message.role {
            MessageRole::Assistant => allowed_scaffold_ids.contains(&message.id),
            MessageRole::Tool => message
                .parent_message_id
                .as_ref()
                .is_some_and(|id| allowed_scaffold_ids.contains(id)),
            _ => true,
        }
    });

    messages
}

pub async fn list_messages_for_continuation(
    db: &DatabaseConnection,
    conversation_id: &str,
    mode: MultiModelContinuationMode,
    provider_id: &str,
    model_id: &str,
) -> Result<Vec<Message>> {
    match mode {
        MultiModelContinuationMode::Selected => {
            list_messages_for_model_context(db, conversation_id).await
        }
        MultiModelContinuationMode::PerModel => {
            let candidates =
                list_messages_for_model_context_candidates(db, conversation_id).await?;
            Ok(project_messages_for_model_continuation(
                candidates,
                provider_id,
                model_id,
            ))
        }
    }
}

pub async fn mark_stale_partial_assistant_messages_failed(db: &DatabaseConnection) -> Result<u64> {
    let rows = messages::Entity::find()
        .filter(messages::Column::Role.eq("assistant"))
        .filter(messages::Column::Status.eq("partial"))
        .filter(messages::Column::IsActive.eq(1))
        .all(db)
        .await?;

    let mut changed = 0;
    for row in rows {
        let mut am: messages::ActiveModel = row.clone().into();
        am.status = Set("error".to_string());
        am.content = Set(if row.content.contains(STALE_PARTIAL_ASSISTANT_ERROR) {
            row.content
        } else {
            format!(
                "{}\n\n<!-- aqbot-stream-error -->\n{}",
                row.content, STALE_PARTIAL_ASSISTANT_ERROR
            )
        });
        am.update(db).await?;
        changed += 1;
    }

    Ok(changed)
}

pub async fn list_messages_page(
    db: &DatabaseConnection,
    conversation_id: &str,
    limit: u64,
    before_message_id: Option<&str>,
) -> Result<MessagePage> {
    let total_active_count = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .count(db)
        .await?;

    let mut query = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1));

    if let Some(cursor_id) = before_message_id {
        let cursor = get_message_order_cursor(db, cursor_id).await?;

        query = query.filter(
            Condition::any()
                .add(messages::Column::CreatedAt.lt(cursor.created_at))
                .add(
                    Condition::all()
                        .add(messages::Column::CreatedAt.eq(cursor.created_at))
                        .add(Expr::cust("rowid").lt(cursor.row_id)),
                ),
        );
    }

    let mut rows = query
        .order_by_desc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Desc)
        .limit(limit + 1)
        .all(db)
        .await?;

    let has_older = rows.len() > limit as usize;
    if has_older {
        rows.truncate(limit as usize);
    }
    rows.reverse();

    let messages = rows
        .into_iter()
        .map(message_from_entity)
        .collect::<Result<Vec<_>>>()?;
    let oldest_message_id = messages.first().map(|message| message.id.clone());

    Ok(MessagePage {
        messages,
        has_older,
        oldest_message_id,
        total_active_count,
    })
}

pub async fn list_messages_window(
    db: &DatabaseConnection,
    conversation_id: &str,
    anchor_message_id: &str,
    before_limit: u64,
    after_limit: u64,
) -> Result<MessageWindow> {
    let total_active_count = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .count(db)
        .await?;

    let anchor = get_message_order_cursor(db, anchor_message_id).await?;
    if anchor.conversation_id != conversation_id || anchor.is_active != 1 {
        return Err(AQBotError::NotFound(format!(
            "Message {}",
            anchor_message_id
        )));
    }

    let mut older_rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .filter(
            Condition::any()
                .add(messages::Column::CreatedAt.lt(anchor.created_at))
                .add(
                    Condition::all()
                        .add(messages::Column::CreatedAt.eq(anchor.created_at))
                        .add(Expr::cust("rowid").lt(anchor.row_id)),
                ),
        )
        .order_by_desc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Desc)
        .limit(before_limit + 1)
        .all(db)
        .await?;
    let has_older = older_rows.len() > before_limit as usize;
    if has_older {
        older_rows.truncate(before_limit as usize);
    }
    older_rows.reverse();

    let mut anchor_and_newer_rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .filter(
            Condition::any()
                .add(messages::Column::CreatedAt.gt(anchor.created_at))
                .add(
                    Condition::all()
                        .add(messages::Column::CreatedAt.eq(anchor.created_at))
                        .add(Expr::cust("rowid").gte(anchor.row_id)),
                ),
        )
        .order_by_asc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Asc)
        .limit(after_limit + 2)
        .all(db)
        .await?;
    let newer_window_len = after_limit as usize + 1;
    let has_newer = anchor_and_newer_rows.len() > newer_window_len;
    if has_newer {
        anchor_and_newer_rows.truncate(newer_window_len);
    }

    let rows = older_rows
        .into_iter()
        .chain(anchor_and_newer_rows.into_iter())
        .collect::<Vec<_>>();
    let messages = rows
        .into_iter()
        .map(message_from_entity)
        .collect::<Result<Vec<_>>>()?;

    Ok(MessageWindow {
        oldest_message_id: messages.first().map(|message| message.id.clone()),
        newest_message_id: messages.last().map(|message| message.id.clone()),
        messages,
        has_older,
        has_newer,
        total_active_count,
    })
}

pub async fn list_messages_after(
    db: &DatabaseConnection,
    conversation_id: &str,
    after_message_id: &str,
    limit: u64,
) -> Result<MessageWindow> {
    let total_active_count = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .count(db)
        .await?;

    let cursor = get_message_order_cursor(db, after_message_id).await?;
    if cursor.conversation_id != conversation_id || cursor.is_active != 1 {
        return Err(AQBotError::NotFound(format!(
            "Message {}",
            after_message_id
        )));
    }

    let mut rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .filter(
            Condition::any()
                .add(messages::Column::CreatedAt.gt(cursor.created_at))
                .add(
                    Condition::all()
                        .add(messages::Column::CreatedAt.eq(cursor.created_at))
                        .add(Expr::cust("rowid").gt(cursor.row_id)),
                ),
        )
        .order_by_asc(messages::Column::CreatedAt)
        .order_by(Expr::cust("rowid"), Order::Asc)
        .limit(limit + 1)
        .all(db)
        .await?;
    let has_newer = rows.len() > limit as usize;
    if has_newer {
        rows.truncate(limit as usize);
    }
    let messages = rows
        .into_iter()
        .map(message_from_entity)
        .collect::<Result<Vec<_>>>()?;

    Ok(MessageWindow {
        oldest_message_id: messages.first().map(|message| message.id.clone()),
        newest_message_id: messages.last().map(|message| message.id.clone()),
        messages,
        has_older: true,
        has_newer,
        total_active_count,
    })
}

pub async fn list_message_summaries(
    db: &DatabaseConnection,
    conversation_id: &str,
) -> Result<Vec<MessageSummary>> {
    use sea_orm::{FromQueryResult, Statement};

    #[derive(Debug, FromQueryResult)]
    struct SummaryRow {
        id: String,
        role: String,
        content_preview: String,
        provider_id: Option<String>,
        model_id: Option<String>,
        created_at: i64,
        parent_message_id: Option<String>,
    }

    let sql = r#"
        SELECT
            id,
            role,
            substr(content, 1, 120) AS content_preview,
            provider_id,
            model_id,
            created_at,
            parent_message_id
        FROM messages
        WHERE conversation_id = ?
          AND is_active = 1
          AND role IN ('user', 'assistant')
        ORDER BY created_at ASC, rowid ASC
    "#;

    let rows = SummaryRow::find_by_statement(Statement::from_sql_and_values(
        db.get_database_backend(),
        sql,
        vec![conversation_id.into()],
    ))
    .all(db)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| MessageSummary {
            id: row.id,
            role: parse_role(&row.role),
            content_preview: row.content_preview,
            provider_id: row.provider_id,
            model_id: row.model_id,
            created_at: row.created_at,
            parent_message_id: row.parent_message_id,
        })
        .collect())
}

pub async fn create_message(
    db: &DatabaseConnection,
    conversation_id: &str,
    role: MessageRole,
    content: &str,
    attachments: &[Attachment],
    parent_message_id: Option<&str>,
    version_index: i32,
) -> Result<Message> {
    let id = gen_id();
    let now = now_ts();
    let role_s = role_str(&role);
    let attachments_json = stringify_attachment_list(attachments)?;
    let txn = db.begin().await?;

    messages::ActiveModel {
        id: Set(id.clone()),
        conversation_id: Set(conversation_id.to_string()),
        role: Set(role_s.to_string()),
        content: Set(content.to_string()),
        attachments: Set(attachments_json),
        created_at: Set(now),
        parent_message_id: Set(parent_message_id.map(|s| s.to_string())),
        version_index: Set(version_index),
        is_active: Set(1),
        ..Default::default()
    }
    .insert(&txn)
    .await?;

    let row = messages::Entity::find_by_id(&id)
        .one(&txn)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;
    let message = message_from_entity(row)?;
    txn.commit().await?;
    Ok(message)
}

pub async fn update_message_content(
    db: &DatabaseConnection,
    id: &str,
    content: &str,
) -> Result<Message> {
    let row = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;

    let mut am: messages::ActiveModel = row.into();
    am.content = Set(content.to_string());
    am.update(db).await?;

    let row = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;
    message_from_entity(row)
}

pub async fn update_message_status(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
) -> Result<Message> {
    let row = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;

    let mut am: messages::ActiveModel = row.into();
    am.status = Set(status.to_string());
    am.update(db).await?;
    get_message(db, id).await
}

/// Update token usage stats on an existing message.
pub async fn update_message_usage(
    db: &DatabaseConnection,
    id: &str,
    prompt_tokens: Option<i64>,
    completion_tokens: Option<i64>,
    cache_read_tokens: Option<i64>,
    cache_write_tokens: Option<i64>,
) -> Result<()> {
    let row = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;

    let mut am: messages::ActiveModel = row.into();
    if let Some(pt) = prompt_tokens {
        am.prompt_tokens = Set(Some(pt));
    }
    if let Some(ct) = completion_tokens {
        am.completion_tokens = Set(Some(ct));
    }
    if let Some(cr) = cache_read_tokens {
        am.cache_read_tokens = Set(Some(cr));
    }
    if let Some(cw) = cache_write_tokens {
        am.cache_write_tokens = Set(Some(cw));
    }
    am.update(db).await?;
    Ok(())
}

fn compare_version_priority(left: &messages::Model, right: &messages::Model) -> std::cmp::Ordering {
    right
        .version_index
        .cmp(&left.version_index)
        .then_with(|| right.created_at.cmp(&left.created_at))
        .then_with(|| right.id.cmp(&left.id))
}

fn select_next_active_version(
    deleted: &messages::Model,
    versions: &[messages::Model],
) -> Option<messages::Model> {
    let remaining: Vec<messages::Model> = versions
        .iter()
        .filter(|version| version.id != deleted.id)
        .cloned()
        .collect();
    if remaining.is_empty() {
        return None;
    }

    let same_model: Vec<messages::Model> = if let Some(model_id) = deleted.model_id.as_ref() {
        remaining
            .iter()
            .filter(|version| version.model_id.as_ref() == Some(model_id))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let mut candidates = if same_model.is_empty() {
        remaining
    } else {
        same_model
    };
    candidates.sort_by(compare_version_priority);
    candidates.into_iter().next()
}

pub async fn delete_message(db: &DatabaseConnection, id: &str) -> Result<()> {
    let target = messages::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", id)))?;

    let txn = db.begin().await?;

    if target.role == "assistant" && target.is_active == 1 {
        if let Some(parent_message_id) = target.parent_message_id.as_ref() {
            let sibling_versions = messages::Entity::find()
                .filter(messages::Column::ConversationId.eq(&target.conversation_id))
                .filter(messages::Column::ParentMessageId.eq(parent_message_id))
                .filter(messages::Column::Role.eq("assistant"))
                .filter(messages::Column::VersionIndex.gte(0))
                .all(&txn)
                .await?;

            if let Some(next_version) = select_next_active_version(&target, &sibling_versions) {
                let mut next_active: messages::ActiveModel = next_version.into();
                next_active.is_active = Set(1);
                next_active.update(&txn).await?;
            }
        }
    }

    // Stored files are conversation-owned, not message-owned. Keep their records
    // here because another message/version can share the same attachment ID;
    // conversation deletion performs reference-counted physical cleanup.
    let result = messages::Entity::delete_by_id(id).exec(&txn).await?;
    txn.commit().await?;

    if result.rows_affected == 0 {
        return Err(AQBotError::NotFound(format!("Message {}", id)));
    }
    Ok(())
}

/// Delete all messages in a conversation.
pub async fn clear_conversation_messages(
    db: &DatabaseConnection,
    conversation_id: &str,
) -> Result<u64> {
    let txn = db.begin().await?;
    // Retain conversation-owned stored_files until the conversation itself is
    // deleted. This avoids removing media still referenced by branches/versions.
    let result = messages::Entity::delete_many()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .exec(&txn)
        .await?;

    reset_conversation_history_metadata(&txn, conversation_id).await?;
    set_conversation_active_message_count(&txn, conversation_id, 0).await?;
    txn.commit().await?;
    Ok(result.rows_affected)
}

/// Delete the first `rounds` user-rooted rounds in a conversation.
pub async fn clear_conversation_first_rounds(
    db: &DatabaseConnection,
    conversation_id: &str,
    rounds: u64,
) -> Result<u64> {
    if rounds == 0 {
        return Ok(0);
    }

    let txn = db.begin().await?;
    let rows = ordered_conversation_rows(&txn, conversation_id).await?;
    let Some(mut deleted) = delete_first_round_rows(&txn, conversation_id, rounds, &rows).await?
    else {
        txn.commit().await?;
        return Ok(0);
    };

    deleted += delete_compression_markers(&txn, conversation_id).await?;
    reset_conversation_history_metadata(&txn, conversation_id).await?;
    let remaining_active = count_active_messages(&txn, conversation_id).await?;
    set_conversation_active_message_count(&txn, conversation_id, remaining_active).await?;
    txn.commit().await?;
    Ok(deleted)
}

async fn ordered_conversation_rows<C>(db: &C, conversation_id: &str) -> Result<Vec<messages::Model>>
where
    C: ConnectionTrait,
{
    Ok(messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .order_by_asc(messages::Column::CreatedAt)
        .order_by_asc(messages::Column::Id)
        .all(db)
        .await?)
}

async fn delete_first_round_rows<C>(
    db: &C,
    conversation_id: &str,
    rounds: u64,
    rows: &[messages::Model],
) -> Result<Option<u64>>
where
    C: ConnectionTrait,
{
    let user_roots = rows
        .iter()
        .filter(|message| message.role == "user" && message.parent_message_id.is_none())
        .collect::<Vec<_>>();
    if user_roots.is_empty() {
        return Ok(None);
    }

    if rounds as usize >= user_roots.len() {
        return Ok(Some(
            messages::Entity::delete_many()
                .filter(messages::Column::ConversationId.eq(conversation_id))
                .exec(db)
                .await?
                .rows_affected,
        ));
    }

    let delete_ids = collect_first_round_ids(rows, user_roots[rounds as usize]);
    if delete_ids.is_empty() {
        return Ok(Some(0));
    }
    Ok(Some(
        messages::Entity::delete_many()
            .filter(messages::Column::Id.is_in(delete_ids))
            .exec(db)
            .await?
            .rows_affected,
    ))
}

fn collect_first_round_ids(
    rows: &[messages::Model],
    boundary: &messages::Model,
) -> HashSet<String> {
    let mut delete_ids = rows
        .iter()
        .filter(|message| {
            message.created_at < boundary.created_at
                || (message.created_at == boundary.created_at && message.id < boundary.id)
        })
        .map(|message| message.id.clone())
        .collect::<HashSet<_>>();

    loop {
        let before = delete_ids.len();
        for message in rows {
            if message
                .parent_message_id
                .as_ref()
                .is_some_and(|parent_id| delete_ids.contains(parent_id))
            {
                delete_ids.insert(message.id.clone());
            }
        }
        if delete_ids.len() == before {
            return delete_ids;
        }
    }
}

async fn reset_conversation_history_metadata<C>(db: &C, conversation_id: &str) -> Result<()>
where
    C: ConnectionTrait,
{
    conversation_summaries::Entity::delete_many()
        .filter(conversation_summaries::Column::ConversationId.eq(conversation_id))
        .exec(db)
        .await?;
    Ok(())
}

async fn delete_compression_markers<C>(db: &C, conversation_id: &str) -> Result<u64>
where
    C: ConnectionTrait,
{
    let result = messages::Entity::delete_many()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::Content.eq(COMPRESSION_MARKER))
        .exec(db)
        .await?;
    Ok(result.rows_affected)
}

async fn count_active_messages<C>(db: &C, conversation_id: &str) -> Result<u64>
where
    C: ConnectionTrait,
{
    Ok(messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::IsActive.eq(1))
        .count(db)
        .await?)
}

async fn set_conversation_active_message_count<C>(
    db: &C,
    conversation_id: &str,
    count: u64,
) -> Result<()>
where
    C: ConnectionTrait,
{
    conversations::Entity::update_many()
        .col_expr(
            conversations::Column::MessageCount,
            Expr::value(count as i32),
        )
        .col_expr(conversations::Column::UpdatedAt, Expr::value(now_ts()))
        .filter(conversations::Column::Id.eq(conversation_id))
        .exec(db)
        .await?;
    Ok(())
}

/// Delete all messages in a conversation created after the given timestamp (inclusive).
pub async fn delete_messages_after(
    db: &DatabaseConnection,
    conversation_id: &str,
    created_at: i64,
) -> Result<u64> {
    let result = messages::Entity::delete_many()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::CreatedAt.gte(created_at))
        .exec(db)
        .await?;

    Ok(result.rows_affected)
}

pub async fn list_message_versions(
    db: &DatabaseConnection,
    conversation_id: &str,
    parent_message_id: &str,
) -> Result<Vec<Message>> {
    let rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::ParentMessageId.eq(parent_message_id))
        .filter(messages::Column::Role.eq("assistant"))
        .filter(messages::Column::VersionIndex.gte(0))
        .order_by_asc(messages::Column::VersionIndex)
        .order_by_asc(messages::Column::CreatedAt)
        .order_by_asc(messages::Column::Id)
        .all(db)
        .await?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let candidate_ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    let tool_rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::Role.eq("tool"))
        .filter(messages::Column::ParentMessageId.is_in(candidate_ids.clone()))
        .all(db)
        .await?;

    let tool_parent_ids: HashSet<String> = tool_rows
        .into_iter()
        .filter_map(|row| row.parent_message_id)
        .collect();

    rows.into_iter()
        .filter(|row| !tool_parent_ids.contains(&row.id))
        .map(message_from_entity)
        .collect()
}

pub async fn list_message_versions_batch(
    db: &DatabaseConnection,
    conversation_id: &str,
    parent_message_ids: &[String],
) -> Result<HashMap<String, Vec<Message>>> {
    let mut result = parent_message_ids
        .iter()
        .map(|id| (id.clone(), Vec::new()))
        .collect::<HashMap<_, _>>();
    if parent_message_ids.is_empty() {
        return Ok(result);
    }

    let rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::ParentMessageId.is_in(parent_message_ids.to_vec()))
        .filter(messages::Column::Role.eq("assistant"))
        .filter(messages::Column::VersionIndex.gte(0))
        .order_by_asc(messages::Column::ParentMessageId)
        .order_by_asc(messages::Column::VersionIndex)
        .order_by_asc(messages::Column::CreatedAt)
        .order_by_asc(messages::Column::Id)
        .all(db)
        .await?;

    if rows.is_empty() {
        return Ok(result);
    }

    let candidate_ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    let tool_rows = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::Role.eq("tool"))
        .filter(messages::Column::ParentMessageId.is_in(candidate_ids))
        .all(db)
        .await?;
    let tool_parent_ids: HashSet<String> = tool_rows
        .into_iter()
        .filter_map(|row| row.parent_message_id)
        .collect();

    for row in rows {
        if tool_parent_ids.contains(&row.id) {
            continue;
        }
        if let Some(parent_id) = row.parent_message_id.clone() {
            result
                .entry(parent_id)
                .or_default()
                .push(message_from_entity(row)?);
        }
    }

    Ok(result)
}

pub async fn max_assistant_version_index(
    db: &DatabaseConnection,
    conversation_id: &str,
    parent_message_id: &str,
) -> Result<Option<i32>> {
    let row = messages::Entity::find()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::ParentMessageId.eq(parent_message_id))
        .filter(messages::Column::Role.eq("assistant"))
        .filter(messages::Column::VersionIndex.gte(0))
        .order_by_desc(messages::Column::VersionIndex)
        .one(db)
        .await?;
    Ok(row.map(|message| message.version_index))
}

pub async fn mark_message_error(
    db: &DatabaseConnection,
    message_id: &str,
    error: &str,
) -> Result<()> {
    let Some(row) = messages::Entity::find_by_id(message_id).one(db).await? else {
        return Ok(());
    };
    let mut active: messages::ActiveModel = row.into();
    active.status = Set("error".to_string());
    active.content = Set(error.to_string());
    active.update(db).await?;
    Ok(())
}

pub async fn set_active_version(
    db: &DatabaseConnection,
    conversation_id: &str,
    parent_message_id: &str,
    target_message_id: &str,
) -> Result<()> {
    // Deactivate all versions for this parent
    messages::Entity::update_many()
        .filter(messages::Column::ConversationId.eq(conversation_id))
        .filter(messages::Column::ParentMessageId.eq(parent_message_id))
        .col_expr(messages::Column::IsActive, Expr::value(0))
        .exec(db)
        .await?;
    // Activate target version
    let row = messages::Entity::find_by_id(target_message_id)
        .one(db)
        .await?
        .ok_or_else(|| AQBotError::NotFound(format!("Message {}", target_message_id)))?;
    let mut am: messages::ActiveModel = row.into();
    am.is_active = Set(1);
    am.update(db).await?;
    Ok(())
}

pub async fn delete_message_group(db: &DatabaseConnection, user_message_id: &str) -> Result<u64> {
    // Delete all assistant versions for this user message
    let ai_result = messages::Entity::delete_many()
        .filter(messages::Column::ParentMessageId.eq(user_message_id))
        .exec(db)
        .await?;
    // Delete the user message itself
    messages::Entity::delete_by_id(user_message_id)
        .exec(db)
        .await?;
    Ok(ai_result.rows_affected + 1)
}

/// Create a message with role "tool" for storing tool execution results.
pub async fn create_tool_result_message(
    db: &DatabaseConnection,
    conversation_id: &str,
    tool_call_id: &str,
    content: &str,
    parent_message_id: &str,
) -> Result<()> {
    let id = crate::utils::gen_id();
    crate::entity::messages::ActiveModel {
        id: Set(id),
        conversation_id: Set(conversation_id.to_string()),
        role: Set("tool".to_string()),
        content: Set(content.to_string()),
        provider_id: Set(None),
        model_id: Set(None),
        token_count: Set(None),
        prompt_tokens: Set(None),
        completion_tokens: Set(None),
        attachments: Set("[]".to_string()),
        thinking: Set(None),
        created_at: Set(crate::utils::now_ts()),
        branch_id: Set(None),
        parent_message_id: Set(Some(parent_message_id.to_string())),
        // Tool-result scaffolding: excluded from history reload (paired with intermediate assistant).
        version_index: Set(-1),
        is_active: Set(0),
        tool_calls_json: Set(None),
        tool_call_id: Set(Some(tool_call_id.to_string())),
        status: Set("complete".to_string()),
        tokens_per_second: Set(None),
        first_token_latency_ms: Set(None),
        cache_read_tokens: Set(None),
        cache_write_tokens: Set(None),
    }
    .insert(db)
    .await?;
    Ok(())
}

/// Create an assistant message that contains tool_calls (intermediate message in tool loop).
pub async fn create_assistant_tool_call_message(
    db: &DatabaseConnection,
    conversation_id: &str,
    content: &str,
    tool_calls_json: Option<&str>,
    provider_id: &str,
    model_id: &str,
    parent_message_id: &str,
) -> Result<String> {
    let id = crate::utils::gen_id();
    crate::entity::messages::ActiveModel {
        id: Set(id.clone()),
        conversation_id: Set(conversation_id.to_string()),
        role: Set("assistant".to_string()),
        content: Set(content.to_string()),
        provider_id: Set(Some(provider_id.to_string())),
        model_id: Set(Some(model_id.to_string())),
        token_count: Set(None),
        prompt_tokens: Set(None),
        completion_tokens: Set(None),
        attachments: Set("[]".to_string()),
        thinking: Set(None),
        created_at: Set(crate::utils::now_ts()),
        branch_id: Set(None),
        parent_message_id: Set(Some(parent_message_id.to_string())),
        // Intermediate tool-call scaffolding message. Excluded from user-visible AI version pagination.
        version_index: Set(-1),
        is_active: Set(0),
        tool_calls_json: Set(tool_calls_json.map(|s| s.to_string())),
        tool_call_id: Set(None),
        status: Set("complete".to_string()),
        tokens_per_second: Set(None),
        first_token_latency_ms: Set(None),
        cache_read_tokens: Set(None),
        cache_write_tokens: Set(None),
    }
    .insert(db)
    .await?;
    Ok(id)
}

pub async fn get_conversation_stats(
    db: &DatabaseConnection,
    conversation_id: &str,
) -> Result<ConversationStats> {
    use sea_orm::{FromQueryResult, Statement};

    #[derive(Debug, FromQueryResult)]
    struct StatsRow {
        total_messages: i64,
        total_user_messages: i64,
        total_assistant_messages: i64,
        total_prompt_tokens: i64,
        total_completion_tokens: i64,
        total_cache_read_tokens: Option<i64>,
        total_cache_miss_tokens: Option<i64>,
        avg_tokens_per_second: Option<f64>,
        avg_first_token_latency_ms: Option<f64>,
        avg_response_time_ms: Option<f64>,
    }

    let sql = r#"
        SELECT
            COUNT(*) AS total_messages,
            COALESCE(SUM(CASE WHEN role = 'user' THEN 1 ELSE 0 END), 0) AS total_user_messages,
            COALESCE(SUM(CASE WHEN role = 'assistant' THEN 1 ELSE 0 END), 0) AS total_assistant_messages,
            COALESCE(SUM(prompt_tokens), 0) AS total_prompt_tokens,
            COALESCE(SUM(completion_tokens), 0) AS total_completion_tokens,
            SUM(cache_read_tokens) AS total_cache_read_tokens,
            SUM(CASE
                WHEN cache_read_tokens IS NOT NULL AND prompt_tokens IS NOT NULL
                THEN MAX(prompt_tokens - cache_read_tokens, 0)
                ELSE NULL
            END) AS total_cache_miss_tokens,
            AVG(CASE WHEN tokens_per_second IS NOT NULL AND tokens_per_second > 0 THEN tokens_per_second ELSE NULL END) AS avg_tokens_per_second,
            AVG(CASE WHEN first_token_latency_ms IS NOT NULL THEN first_token_latency_ms ELSE NULL END) AS avg_first_token_latency_ms,
            AVG(CASE
                WHEN first_token_latency_ms IS NOT NULL AND tokens_per_second IS NOT NULL AND tokens_per_second > 0 AND completion_tokens IS NOT NULL AND completion_tokens > 0
                THEN first_token_latency_ms + (completion_tokens * 1000.0 / tokens_per_second)
                ELSE NULL
            END) AS avg_response_time_ms
        FROM messages
        WHERE conversation_id = ? AND is_active = 1
    "#;

    let row = StatsRow::find_by_statement(Statement::from_sql_and_values(
        db.get_database_backend(),
        sql,
        vec![conversation_id.into()],
    ))
    .one(db)
    .await?
    .unwrap_or(StatsRow {
        total_messages: 0,
        total_user_messages: 0,
        total_assistant_messages: 0,
        total_prompt_tokens: 0,
        total_completion_tokens: 0,
        total_cache_read_tokens: None,
        total_cache_miss_tokens: None,
        avg_tokens_per_second: None,
        avg_first_token_latency_ms: None,
        avg_response_time_ms: None,
    });

    let total_prompt = row.total_prompt_tokens as u64;
    let total_completion = row.total_completion_tokens as u64;

    Ok(ConversationStats {
        total_messages: row.total_messages as u64,
        total_user_messages: row.total_user_messages as u64,
        total_assistant_messages: row.total_assistant_messages as u64,
        total_prompt_tokens: total_prompt,
        total_completion_tokens: total_completion,
        total_tokens: total_prompt + total_completion,
        total_cache_read_tokens: row.total_cache_read_tokens.map(|v| v.max(0) as u64),
        total_cache_miss_tokens: row.total_cache_miss_tokens.map(|v| v.max(0) as u64),
        avg_tokens_per_second: row.avg_tokens_per_second,
        avg_first_token_latency_ms: row.avg_first_token_latency_ms,
        avg_response_time_ms: row.avg_response_time_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::create_test_pool;
    use crate::entity::conversation_summaries;
    use crate::repo::conversation;

    fn assistant_version(
        id: &str,
        parent_id: &str,
        provider_id: &str,
        model_id: &str,
        status: &str,
        version_index: i32,
        is_active: bool,
    ) -> Message {
        Message {
            id: id.to_string(),
            conversation_id: "conversation".to_string(),
            role: MessageRole::Assistant,
            content: id.to_string(),
            provider_id: Some(provider_id.to_string()),
            model_id: Some(model_id.to_string()),
            token_count: None,
            prompt_tokens: None,
            completion_tokens: None,
            attachments: Vec::new(),
            thinking: None,
            created_at: version_index as i64,
            parent_message_id: Some(parent_id.to_string()),
            version_index,
            is_active,
            tool_calls_json: None,
            tool_call_id: None,
            status: status.to_string(),
            tokens_per_second: None,
            first_token_latency_ms: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
        }
    }

    async fn set_created_at(db: &DatabaseConnection, id: &str, created_at: i64) {
        let row = messages::Entity::find_by_id(id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        let mut am: messages::ActiveModel = row.into();
        am.created_at = Set(created_at);
        am.update(db).await.unwrap();
    }

    async fn insert_equal_timestamp_test_messages(db: &DatabaseConnection, conversation_id: &str) {
        for (id, role, content, parent_message_id, created_at) in [
            ("z-user-1", "user", "question 1", None, 100),
            (
                "a-assistant-1",
                "assistant",
                "answer 1",
                Some("z-user-1"),
                100,
            ),
            ("y-user-2", "user", "question 2", None, 101),
            (
                "b-assistant-2",
                "assistant",
                "answer 2",
                Some("y-user-2"),
                101,
            ),
        ] {
            messages::ActiveModel {
                id: Set(id.to_string()),
                conversation_id: Set(conversation_id.to_string()),
                role: Set(role.to_string()),
                content: Set(content.to_string()),
                attachments: Set("[]".to_string()),
                created_at: Set(created_at),
                parent_message_id: Set(parent_message_id.map(str::to_string)),
                version_index: Set(0),
                is_active: Set(1),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
        }
    }

    fn message_contents(messages: &[Message]) -> Vec<&str> {
        messages
            .iter()
            .map(|message| message.content.as_str())
            .collect()
    }

    #[tokio::test]
    async fn conversation_stats_aggregate_cache_tokens_only_where_reported() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Cache Stats", "model-1", "prov-1", None)
            .await
            .unwrap();

        let empty = get_conversation_stats(db, &conv.id).await.unwrap();
        assert_eq!(empty.total_cache_read_tokens, None);
        assert_eq!(empty.total_cache_miss_tokens, None);

        let cached = create_message(db, &conv.id, MessageRole::Assistant, "a", &[], None, 0)
            .await
            .unwrap();
        update_message_usage(db, &cached.id, Some(1000), Some(20), Some(800), Some(50))
            .await
            .unwrap();
        // A message without cache data contributes to input but not to hit/miss.
        let uncached = create_message(db, &conv.id, MessageRole::Assistant, "b", &[], None, 0)
            .await
            .unwrap();
        update_message_usage(db, &uncached.id, Some(300), Some(10), None, None)
            .await
            .unwrap();

        let persisted = get_message(db, &cached.id).await.unwrap();
        assert_eq!(persisted.cache_read_tokens, Some(800));
        assert_eq!(persisted.cache_write_tokens, Some(50));

        let stats = get_conversation_stats(db, &conv.id).await.unwrap();
        assert_eq!(stats.total_prompt_tokens, 1300);
        assert_eq!(stats.total_cache_read_tokens, Some(800));
        assert_eq!(stats.total_cache_miss_tokens, Some(200));
    }

    #[tokio::test]
    async fn message_reads_preserve_creation_order_for_equal_timestamps() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv =
            conversation::create_conversation(db, "Equal Timestamps", "model-1", "prov-1", None)
                .await
                .unwrap();

        insert_equal_timestamp_test_messages(db, &conv.id).await;

        let all_messages = list_messages(db, &conv.id).await.unwrap();
        let context_messages = list_messages_for_model_context(db, &conv.id).await.unwrap();
        let latest_page = list_messages_page(db, &conv.id, 2, None).await.unwrap();
        let older_page =
            list_messages_page(db, &conv.id, 2, latest_page.oldest_message_id.as_deref())
                .await
                .unwrap();
        let window = list_messages_window(db, &conv.id, "a-assistant-1", 1, 2)
            .await
            .unwrap();
        let newer = list_messages_after(db, &conv.id, "a-assistant-1", 2)
            .await
            .unwrap();
        let summaries = list_message_summaries(db, &conv.id).await.unwrap();

        assert_eq!(
            message_contents(&all_messages),
            vec!["question 1", "answer 1", "question 2", "answer 2"]
        );
        assert_eq!(
            message_contents(&context_messages),
            message_contents(&all_messages)
        );
        assert_eq!(
            message_contents(&latest_page.messages),
            vec!["question 2", "answer 2"]
        );
        assert_eq!(
            message_contents(&older_page.messages),
            vec!["question 1", "answer 1"]
        );
        assert_eq!(
            message_contents(&window.messages),
            message_contents(&all_messages)
        );
        assert_eq!(
            message_contents(&newer.messages),
            vec!["question 2", "answer 2"]
        );
        assert_eq!(
            summaries
                .iter()
                .map(|message| message.content_preview.as_str())
                .collect::<Vec<_>>(),
            vec!["question 1", "answer 1", "question 2", "answer 2"]
        );
    }

    #[tokio::test]
    async fn create_message_round_trips_attachment_metadata() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;

        let conv = conversation::create_conversation(db, "Attach Chat", "m1", "p1", None)
            .await
            .unwrap();

        let msg = create_message(
            db,
            &conv.id,
            MessageRole::User,
            "See attached",
            &[Attachment {
                id: "att-1".into(),
                file_name: "image.png".into(),
                file_type: "image/png".into(),
                file_path: "conv-1/image.png".into(),
                file_size: 3,
                data: None,
            }],
            None,
            0,
        )
        .await
        .unwrap();

        assert_eq!(msg.attachments.len(), 1);
        assert_eq!(msg.attachments[0].file_name, "image.png");
        assert_eq!(msg.attachments[0].file_type, "image/png");
        assert_eq!(msg.attachments[0].file_path, "conv-1/image.png");
        assert_eq!(msg.attachments[0].file_size, 3);
    }

    #[tokio::test]
    async fn list_message_summaries_truncates_content_preview() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;

        let conv = conversation::create_conversation(db, "Summary Chat", "m1", "p1", None)
            .await
            .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::User,
            &"x".repeat(180),
            &[],
            None,
            0,
        )
        .await
        .unwrap();

        let summaries = list_message_summaries(db, &conv.id).await.unwrap();

        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].content_preview, "x".repeat(120));
    }

    #[tokio::test]
    async fn list_messages_for_model_context_includes_inactive_tool_scaffolding_only() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;

        let conv = conversation::create_conversation(db, "Tool Chat", "model-1", "prov-1", None)
            .await
            .unwrap();

        let user_msg = create_message(db, &conv.id, MessageRole::User, "Run tool", &[], None, 0)
            .await
            .unwrap();
        let visible_reply = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Done",
            &[],
            Some(&user_msg.id),
            0,
        )
        .await
        .unwrap();
        let scaffold_id = create_assistant_tool_call_message(
            db,
            &conv.id,
            "",
            Some(r#"[{"id":"call-1","type":"function","function":{"name":"read_file","arguments":"{}"}}]"#),
            "prov-1",
            "model-1",
            &user_msg.id,
        )
        .await
        .unwrap();
        create_tool_result_message(db, &conv.id, "call-1", "tool result", &scaffold_id)
            .await
            .unwrap();

        let stale_version = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Old inactive visible reply",
            &[],
            Some(&user_msg.id),
            1,
        )
        .await
        .unwrap();
        let stale_row = messages::Entity::find_by_id(&stale_version.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        let mut stale_am: messages::ActiveModel = stale_row.into();
        stale_am.is_active = Set(0);
        stale_am.update(db).await.unwrap();

        let visible_messages = list_messages(db, &conv.id).await.unwrap();
        assert_eq!(visible_messages.len(), 2);
        assert!(visible_messages
            .iter()
            .any(|message| message.id == visible_reply.id));

        let context_messages = list_messages_for_model_context(db, &conv.id).await.unwrap();
        let ids = context_messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();

        assert!(ids.contains(&user_msg.id.as_str()));
        assert!(ids.contains(&visible_reply.id.as_str()));
        assert!(ids.contains(&scaffold_id.as_str()));
        assert!(!ids.contains(&stale_version.id.as_str()));
        assert_eq!(
            context_messages
                .iter()
                .filter(|message| message.role == MessageRole::Tool)
                .count(),
            1
        );

        let candidates = list_messages_for_model_context_candidates(db, &conv.id)
            .await
            .unwrap();
        assert!(candidates
            .iter()
            .any(|message| message.id == stale_version.id));
        assert!(candidates.iter().any(|message| message.id == scaffold_id));

        let selected = list_messages_for_continuation(
            db,
            &conv.id,
            MultiModelContinuationMode::Selected,
            "ignored-provider",
            "ignored-model",
        )
        .await
        .unwrap();
        assert_eq!(
            selected
                .iter()
                .map(|message| (&message.id, message.is_active))
                .collect::<Vec<_>>(),
            context_messages
                .iter()
                .map(|message| (&message.id, message.is_active))
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn per_model_continuation_projects_each_turn_to_the_target_model() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv =
            conversation::create_conversation(db, "Multi Model", "model-a", "provider-a", None)
                .await
                .unwrap();

        let user = create_message(db, &conv.id, MessageRole::User, "question", &[], None, 0)
            .await
            .unwrap();
        let answer_a = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "answer-a",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();
        let answer_b = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "answer-b",
            &[],
            Some(&user.id),
            1,
        )
        .await
        .unwrap();

        for (message, provider_id, model_id, is_active) in [
            (&answer_a, "provider-a", "model-a", 1),
            (&answer_b, "provider-b", "model-b", 0),
        ] {
            let row = messages::Entity::find_by_id(&message.id)
                .one(db)
                .await
                .unwrap()
                .unwrap();
            let mut am: messages::ActiveModel = row.into();
            am.provider_id = Set(Some(provider_id.to_string()));
            am.model_id = Set(Some(model_id.to_string()));
            am.is_active = Set(is_active);
            am.update(db).await.unwrap();
        }

        let projected = list_messages_for_continuation(
            db,
            &conv.id,
            crate::types::MultiModelContinuationMode::PerModel,
            "provider-b",
            "model-b",
        )
        .await
        .unwrap();

        assert!(projected
            .iter()
            .any(|message| message.id == user.id && message.is_active));
        assert!(projected
            .iter()
            .any(|message| message.id == answer_b.id && message.is_active));
        assert!(projected
            .iter()
            .any(|message| message.id == answer_a.id && !message.is_active));
    }

    #[test]
    fn per_model_selection_honors_status_priority_and_provider_identity() {
        let messages = vec![
            // Active exact beats a later complete exact version.
            assistant_version(
                "turn-1-active",
                "turn-1",
                "provider-a",
                "model",
                "partial",
                0,
                true,
            ),
            assistant_version(
                "turn-1-complete",
                "turn-1",
                "provider-a",
                "model",
                "complete",
                1,
                false,
            ),
            // Same model ID from a different provider is not an exact match.
            assistant_version(
                "turn-2-other-provider",
                "turn-2",
                "provider-b",
                "model",
                "complete",
                2,
                true,
            ),
            assistant_version(
                "turn-2-exact",
                "turn-2",
                "provider-a",
                "model",
                "complete",
                1,
                false,
            ),
            // An exact error is skipped in favor of an exact partial.
            assistant_version(
                "turn-3-error",
                "turn-3",
                "provider-a",
                "model",
                "error",
                2,
                true,
            ),
            assistant_version(
                "turn-3-partial",
                "turn-3",
                "provider-a",
                "model",
                "partial",
                1,
                false,
            ),
            // With no usable exact version, use a non-error active fallback.
            assistant_version(
                "turn-4-error",
                "turn-4",
                "provider-a",
                "model",
                "error",
                1,
                true,
            ),
            assistant_version(
                "turn-4-fallback",
                "turn-4",
                "provider-b",
                "other",
                "complete",
                0,
                true,
            ),
            // No usable exact version and only an errored fallback means none.
            assistant_version(
                "turn-5-error",
                "turn-5",
                "provider-a",
                "model",
                "error",
                1,
                true,
            ),
            assistant_version(
                "turn-5-fallback-error",
                "turn-5",
                "provider-b",
                "other",
                "error",
                0,
                true,
            ),
        ];

        let projected = project_messages_for_model_continuation(messages, "provider-a", "model");
        let active_ids = projected
            .iter()
            .filter(|message| message.is_active)
            .map(|message| message.id.as_str())
            .collect::<HashSet<_>>();

        assert_eq!(
            active_ids,
            HashSet::from([
                "turn-1-active",
                "turn-2-exact",
                "turn-3-partial",
                "turn-4-fallback",
            ])
        );
    }

    #[test]
    fn per_model_projection_drops_unreferenced_tool_scaffolding() {
        let answer_a = assistant_version(
            "answer-a",
            "turn",
            "provider-a",
            "model-a",
            "complete",
            0,
            true,
        );
        let answer_b = assistant_version(
            "answer-b",
            "turn",
            "provider-b",
            "model-b",
            "complete",
            1,
            false,
        );
        let mut scaffold_a = assistant_version(
            "scaffold-a",
            "turn",
            "provider-a",
            "model-a",
            "complete",
            -1,
            false,
        );
        scaffold_a.tool_calls_json = Some(
            r#"[{"id":"call-a","type":"function","function":{"name":"read","arguments":"{}"}}]"#
                .to_string(),
        );
        let mut tool_a = scaffold_a.clone();
        tool_a.id = "tool-a".to_string();
        tool_a.role = MessageRole::Tool;
        tool_a.parent_message_id = Some(scaffold_a.id.clone());
        tool_a.tool_calls_json = None;
        tool_a.tool_call_id = Some("call-a".to_string());

        let projected = project_messages_for_model_continuation(
            vec![answer_a, scaffold_a, tool_a, answer_b],
            "provider-b",
            "model-b",
        );

        assert!(projected
            .iter()
            .any(|message| message.id == "answer-b" && message.is_active));
        assert!(projected.iter().all(|message| message.version_index >= 0));
    }

    #[tokio::test]
    async fn delete_active_assistant_version_promotes_remaining_version() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;

        let conv = conversation::create_conversation(db, "Version Chat", "model-1", "prov-1", None)
            .await
            .unwrap();

        let user_msg = create_message(db, &conv.id, MessageRole::User, "Hello!", &[], None, 0)
            .await
            .unwrap();

        let version_a = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Reply A",
            &[],
            Some(&user_msg.id),
            0,
        )
        .await
        .unwrap();

        let version_b = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Reply B",
            &[],
            Some(&user_msg.id),
            1,
        )
        .await
        .unwrap();

        set_active_version(db, &conv.id, &user_msg.id, &version_a.id)
            .await
            .unwrap();

        delete_message(db, &version_a.id).await.unwrap();

        let visible_messages = list_messages(db, &conv.id).await.unwrap();
        assert_eq!(visible_messages.len(), 2);

        let active_reply = visible_messages
            .iter()
            .find(|message| message.role == MessageRole::Assistant)
            .expect("assistant reply should remain visible");
        assert_eq!(active_reply.id, version_b.id);
        assert!(active_reply.is_active);

        let versions = list_message_versions(db, &conv.id, &user_msg.id)
            .await
            .unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].id, version_b.id);
        assert!(versions[0].is_active);
    }

    #[tokio::test]
    async fn list_message_versions_batch_groups_versions_and_filters_tool_scaffolding() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv =
            conversation::create_conversation(db, "Batch Versions", "model-1", "prov-1", None)
                .await
                .unwrap();

        let user_a = create_message(db, &conv.id, MessageRole::User, "A", &[], None, 0)
            .await
            .unwrap();
        let user_b = create_message(db, &conv.id, MessageRole::User, "B", &[], None, 0)
            .await
            .unwrap();
        let assistant_a = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "A1",
            &[],
            Some(&user_a.id),
            0,
        )
        .await
        .unwrap();
        let assistant_b = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "B1",
            &[],
            Some(&user_b.id),
            0,
        )
        .await
        .unwrap();
        let scaffolded = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "B tool scaffold",
            &[],
            Some(&user_b.id),
            1,
        )
        .await
        .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::Tool,
            "tool output",
            &[],
            Some(&scaffolded.id),
            0,
        )
        .await
        .unwrap();

        let versions =
            list_message_versions_batch(db, &conv.id, &[user_a.id.clone(), user_b.id.clone()])
                .await
                .unwrap();

        assert_eq!(versions[&user_a.id][0].id, assistant_a.id);
        assert_eq!(versions[&user_b.id].len(), 1);
        assert_eq!(versions[&user_b.id][0].id, assistant_b.id);
    }

    #[tokio::test]
    async fn list_message_versions_orders_by_slot_then_created_at_then_id() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Slot Order", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user = create_message(db, &conv.id, MessageRole::User, "Q", &[], None, 0)
            .await
            .unwrap();
        let late_slot_two = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "C",
            &[],
            Some(&user.id),
            2,
        )
        .await
        .unwrap();
        let slot_one = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "B",
            &[],
            Some(&user.id),
            1,
        )
        .await
        .unwrap();
        let slot_zero = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "A",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();
        set_created_at(db, &late_slot_two.id, 1).await;
        set_created_at(db, &slot_one.id, 3).await;
        set_created_at(db, &slot_zero.id, 2).await;

        let versions = list_message_versions(db, &conv.id, &user.id).await.unwrap();
        assert_eq!(
            versions
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                slot_zero.id.as_str(),
                slot_one.id.as_str(),
                late_slot_two.id.as_str()
            ]
        );
        assert_eq!(
            max_assistant_version_index(db, &conv.id, &user.id)
                .await
                .unwrap(),
            Some(2)
        );
    }

    #[tokio::test]
    async fn max_assistant_version_index_includes_gaps_and_tool_scaffolds() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Max Slot", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user = create_message(db, &conv.id, MessageRole::User, "Q", &[], None, 0)
            .await
            .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "A",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();
        let scaffold = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "tool scaffold",
            &[],
            Some(&user.id),
            2,
        )
        .await
        .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::Tool,
            "tool output",
            &[],
            Some(&scaffold.id),
            0,
        )
        .await
        .unwrap();

        assert_eq!(
            max_assistant_version_index(db, &conv.id, &user.id)
                .await
                .unwrap(),
            Some(2)
        );
        assert_eq!(
            list_message_versions(db, &conv.id, &user.id)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn duplicate_assistant_version_slots_are_rejected() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Unique Slot", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user = create_message(db, &conv.id, MessageRole::User, "Q", &[], None, 0)
            .await
            .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "A",
            &[],
            Some(&user.id),
            1,
        )
        .await
        .unwrap();
        let duplicate = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "B",
            &[],
            Some(&user.id),
            1,
        )
        .await;
        assert!(duplicate.is_err());
    }

    #[tokio::test]
    async fn clear_conversation_first_rounds_keeps_later_rounds_only() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Long Chat", "model-1", "prov-1", None)
            .await
            .unwrap();

        for round in 1..=5 {
            let user = create_message(
                db,
                &conv.id,
                MessageRole::User,
                &format!("user {round}"),
                &[],
                None,
                0,
            )
            .await
            .unwrap();
            set_created_at(db, &user.id, round * 2 - 1).await;
            let assistant = create_message(
                db,
                &conv.id,
                MessageRole::Assistant,
                &format!("assistant {round}"),
                &[],
                Some(&user.id),
                0,
            )
            .await
            .unwrap();
            set_created_at(db, &assistant.id, round * 2).await;
        }

        let deleted = clear_conversation_first_rounds(db, &conv.id, 3)
            .await
            .unwrap();

        assert_eq!(deleted, 6);
        let remaining = list_messages(db, &conv.id).await.unwrap();
        assert_eq!(
            remaining
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>(),
            vec!["user 4", "assistant 4", "user 5", "assistant 5"]
        );
        assert_eq!(
            conversation::get_conversation(db, &conv.id)
                .await
                .unwrap()
                .message_count,
            4
        );
    }

    #[tokio::test]
    async fn clear_conversation_first_rounds_removes_descendants_and_compression() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Tool Chat", "model-1", "prov-1", None)
            .await
            .unwrap();

        let user = create_message(db, &conv.id, MessageRole::User, "run tool", &[], None, 0)
            .await
            .unwrap();
        set_created_at(db, &user.id, 1).await;
        let active = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "active",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();
        set_created_at(db, &active.id, 2).await;
        let inactive = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "inactive",
            &[],
            Some(&user.id),
            1,
        )
        .await
        .unwrap();
        set_created_at(db, &inactive.id, 3).await;
        let row = messages::Entity::find_by_id(&inactive.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        let mut am: messages::ActiveModel = row.into();
        am.is_active = Set(0);
        am.update(db).await.unwrap();
        let tool_parent = create_assistant_tool_call_message(
            db,
            &conv.id,
            "tool call",
            Some(r#"[{"id":"call-1","type":"function","function":{"name":"read","arguments":"{}"}}]"#),
            "prov-1",
            "model-1",
            &user.id,
        )
        .await
        .unwrap();
        set_created_at(db, &tool_parent, 4).await;
        create_tool_result_message(db, &conv.id, "call-1", "tool result", &tool_parent)
            .await
            .unwrap();
        let tool_result = messages::Entity::find()
            .filter(messages::Column::ToolCallId.eq("call-1"))
            .one(db)
            .await
            .unwrap()
            .unwrap();
        set_created_at(db, &tool_result.id, 5).await;
        create_message(
            db,
            &conv.id,
            MessageRole::System,
            "<!-- context-compressed -->",
            &[],
            None,
            0,
        )
        .await
        .unwrap();
        conversation::upsert_summary(
            db,
            &conv.id,
            "old summary",
            Some(&active.id),
            Some(12),
            Some("model-1"),
            None,
        )
        .await
        .unwrap();
        let later_user = create_message(db, &conv.id, MessageRole::User, "later", &[], None, 0)
            .await
            .unwrap();
        set_created_at(db, &later_user.id, 7).await;
        let later_reply = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "later reply",
            &[],
            Some(&later_user.id),
            0,
        )
        .await
        .unwrap();
        set_created_at(db, &later_reply.id, 8).await;

        clear_conversation_first_rounds(db, &conv.id, 1)
            .await
            .unwrap();

        let all_rows = messages::Entity::find()
            .filter(messages::Column::ConversationId.eq(&conv.id))
            .all(db)
            .await
            .unwrap();
        let ids = all_rows
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert!(!ids.contains(&user.id.as_str()));
        assert!(!ids.contains(&active.id.as_str()));
        assert!(!ids.contains(&inactive.id.as_str()));
        assert!(!ids.contains(&tool_parent.as_str()));
        assert!(ids.contains(&later_user.id.as_str()));
        assert!(all_rows
            .iter()
            .all(|message| message.content != "<!-- context-compressed -->"));
        assert!(conversation_summaries::Entity::find()
            .filter(conversation_summaries::Column::ConversationId.eq(&conv.id))
            .one(db)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn clear_conversation_first_rounds_zero_is_noop_and_large_count_clears_all() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Bounds", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user = create_message(db, &conv.id, MessageRole::User, "user", &[], None, 0)
            .await
            .unwrap();
        create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "assistant",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();

        assert_eq!(
            clear_conversation_first_rounds(db, &conv.id, 0)
                .await
                .unwrap(),
            0
        );
        assert_eq!(list_messages(db, &conv.id).await.unwrap().len(), 2);

        assert_eq!(
            clear_conversation_first_rounds(db, &conv.id, 10)
                .await
                .unwrap(),
            2
        );
        assert!(list_messages(db, &conv.id).await.unwrap().is_empty());
        assert_eq!(
            conversation::get_conversation(db, &conv.id)
                .await
                .unwrap()
                .message_count,
            0
        );
    }

    #[tokio::test]
    async fn clear_conversation_messages_resets_count_and_summary() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;
        let conv = conversation::create_conversation(db, "Clear All", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user = create_message(db, &conv.id, MessageRole::User, "user", &[], None, 0)
            .await
            .unwrap();
        let assistant = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "assistant",
            &[],
            Some(&user.id),
            0,
        )
        .await
        .unwrap();
        set_conversation_active_message_count(db, &conv.id, 2)
            .await
            .unwrap();
        conversation::upsert_summary(
            db,
            &conv.id,
            "summary",
            Some(&assistant.id),
            Some(5),
            Some("model-1"),
            None,
        )
        .await
        .unwrap();

        assert_eq!(clear_conversation_messages(db, &conv.id).await.unwrap(), 2);

        assert!(list_messages(db, &conv.id).await.unwrap().is_empty());
        assert_eq!(
            conversation::get_conversation(db, &conv.id)
                .await
                .unwrap()
                .message_count,
            0
        );
        assert!(conversation_summaries::Entity::find()
            .filter(conversation_summaries::Column::ConversationId.eq(&conv.id))
            .one(db)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn stale_partial_assistant_messages_are_marked_error_on_startup() {
        let h = create_test_pool().await.unwrap();
        let db = &h.conn;

        let conv = conversation::create_conversation(db, "Crash Chat", "model-1", "prov-1", None)
            .await
            .unwrap();
        let user_msg = create_message(db, &conv.id, MessageRole::User, "Call MCP", &[], None, 0)
            .await
            .unwrap();
        let active_partial = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            ":::mcp {\"name\":\"server\",\"tool\":\"fetch\"}\n",
            &[],
            Some(&user_msg.id),
            0,
        )
        .await
        .unwrap();
        let complete = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Done",
            &[],
            Some(&user_msg.id),
            1,
        )
        .await
        .unwrap();
        let inactive_partial = create_message(
            db,
            &conv.id,
            MessageRole::Assistant,
            "Old partial",
            &[],
            Some(&user_msg.id),
            2,
        )
        .await
        .unwrap();

        for (id, status, is_active) in [
            (&active_partial.id, "partial", 1),
            (&complete.id, "complete", 1),
            (&inactive_partial.id, "partial", 0),
        ] {
            let row = messages::Entity::find_by_id(id)
                .one(db)
                .await
                .unwrap()
                .unwrap();
            let mut am: messages::ActiveModel = row.into();
            am.status = Set(status.to_string());
            am.is_active = Set(is_active);
            am.update(db).await.unwrap();
        }

        let changed = mark_stale_partial_assistant_messages_failed(db)
            .await
            .unwrap();

        assert_eq!(changed, 1);
        let active = messages::Entity::find_by_id(&active_partial.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.status, "error");
        assert!(active
            .content
            .contains("AQBot was closed while this response was running"));

        let still_complete = messages::Entity::find_by_id(&complete.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(still_complete.status, "complete");
        assert_eq!(still_complete.content, "Done");

        let still_inactive_partial = messages::Entity::find_by_id(&inactive_partial.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(still_inactive_partial.status, "partial");
        assert_eq!(still_inactive_partial.content, "Old partial");
    }
}

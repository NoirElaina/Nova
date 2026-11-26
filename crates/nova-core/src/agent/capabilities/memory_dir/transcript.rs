//! Stage 1 输入构造器：从 Nova `session_events` 提取高信号对话证据并裁剪到 70% 上下文预算。

use crate::agent::session::{self, SessionEvent};
use crate::core::Core;
use crate::provider::token_counter::truncate_to_token_budget;
use crate::provider::types::{Content, ContentBlock, Message};
use nova_protocol::redact::redact_secrets;

const STAGE_ONE_CONTEXT_WINDOW_PERCENT: i64 = 70;
const STAGE_ONE_MIN_TOKEN_BUDGET: i64 = 4_000;
const STAGE_ONE_MAX_TOKEN_BUDGET: i64 = 120_000;
const TOOL_PREVIEW_CHARS: usize = 600;

#[derive(Debug, Clone)]
pub struct ExtractedRolloutInput {
    pub rendered_contents: String,
    pub cwd: String,
    pub git_branch: Option<String>,
}

fn extract_clean_message_text(message: &Message, include_tool_calls: bool) -> Vec<String> {
    let mut parts = Vec::new();
    match &message.content {
        Content::Text(t) => {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
        Content::Blocks(blocks) => {
            for block in blocks {
                match block {
                    ContentBlock::Text { text } => {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            parts.push(trimmed.to_string());
                        }
                    }
                    ContentBlock::ToolUse { name, input, .. } if include_tool_calls => {
                        let preview = trim_chars(&input.to_string(), 240);
                        parts.push(format!("[tool_use: {} {}]", name, preview));
                    }
                    ContentBlock::ToolResult {
                        content, is_error, ..
                    } if include_tool_calls => {
                        let body = content
                            .iter()
                            .filter_map(|c| match c {
                                ContentBlock::Text { text } => Some(text.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !body.trim().is_empty() {
                            let tag = if *is_error { "tool_error" } else { "tool_result" };
                            parts.push(format!("[{}: {}]", tag, trim_chars(body.trim(), TOOL_PREVIEW_CHARS)));
                        }
                    }
                    // 跳过 Thinking 内部推理草稿与 Image 二进制避免噪声与上下文爆炸
                    _ => {}
                }
            }
        }
    }
    parts
}

fn trim_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let mut out: String = input.chars().take(max_chars).collect();
    out.push_str("...[truncated]");
    out
}

/// 从 `session_events` 构造供 Stage 1 LLM 分析的对话文本。
/// 返回 `None` 表示该会话无实质用户/助手对话（例如纯空会话），可直接跳过。
pub async fn build_rollout_input_from_history(
    core: &Core,
    conversation_id: &str,
    workspace_path: Option<&str>,
    model_context_window: u32,
) -> Result<Option<ExtractedRolloutInput>, String> {
    let events = session::load_events(core, conversation_id).await?;
    if events.is_empty() {
        return Ok(None);
    }

    let mut items = Vec::new();
    let mut has_user_or_assistant = false;

    for stored in events {
        match stored.event {
            SessionEvent::UserMessage { message, .. } => {
                for line in extract_clean_message_text(&message, false) {
                    has_user_or_assistant = true;
                    items.push(format!("[Human User]\n{}", line));
                }
            }
            SessionEvent::AssistantMessage { message, .. } => {
                for line in extract_clean_message_text(&message, true) {
                    has_user_or_assistant = true;
                    items.push(format!("[Assistant]\n{}", line));
                }
            }
            SessionEvent::ContextMessage { message } => {
                for line in extract_clean_message_text(&message, true) {
                    items.push(format!("[Context]\n{}", line));
                }
            }
            SessionEvent::CompactBoundary { summary, .. } => {
                if !summary.trim().is_empty() {
                    items.push(format!("[Compacted Earlier Session Summary]\n{}", summary.trim()));
                }
            }
            SessionEvent::ToolResult {
                tool_name,
                output,
                is_error,
                ..
            } => {
                if !output.trim().is_empty() {
                    let kind = if is_error { "error" } else { "ok" };
                    items.push(format!(
                        "[Tool Result ({} / {})]\n{}",
                        tool_name,
                        kind,
                        trim_chars(output.trim(), TOOL_PREVIEW_CHARS)
                    ));
                }
            }
            // WireRequest / WireResponse / TurnStart / TurnEnd / TitleChanged / ToolCall 不重复噪音
            _ => {}
        }
    }

    if !has_user_or_assistant || items.is_empty() {
        return Ok(None);
    }

    let combined = redact_secrets(&items.join("\n\n"));
    let budget = ((model_context_window as i64) * STAGE_ONE_CONTEXT_WINDOW_PERCENT / 100)
        .clamp(STAGE_ONE_MIN_TOKEN_BUDGET, STAGE_ONE_MAX_TOKEN_BUDGET);
    let bounded = truncate_to_token_budget(&combined, budget);

    let cwd = workspace_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "unknown".to_string());
    let git_branch = workspace_path
        .filter(|p| !p.trim().is_empty())
        .and_then(|p| crate::services::git_ops::current_branch(std::path::Path::new(p)));

    Ok(Some(ExtractedRolloutInput {
        rendered_contents: bounded,
        cwd,
        git_branch,
    }))
}

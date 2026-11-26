use crate::core::Core;

use crate::provider::{ProviderPromptEstimate, ProviderTurnError};
use crate::agent::tools;
use crate::provider::types::{AgentMode, Content, ContentBlock, ImageSource, Message, Role, Tool};
use crate::agent::utils::model_context;
use crate::agent::utils::system_prompt::load_system_prompt;
use crate::provider::token_counter;

use super::types::{
    AnthropicContentBlock, AnthropicImageSource, AnthropicMessage, AnthropicMessageContent,
    AnthropicRequest, AnthropicSystemBlock, AnthropicThinking, AnthropicTool, CacheControl,
};

pub(crate) struct BuiltAnthropicRequest {
    pub request: AnthropicRequest,
    pub estimate: ProviderPromptEstimate,
}

fn clamp_i64_to_u32(value: i64) -> u32 {
    if value <= 0 {
        0
    } else if value >= u32::MAX as i64 {
        u32::MAX
    } else {
        value as u32
    }
}

fn nova_role_to_anthropic_role(role: &Role) -> String {
    match role {
        Role::User => "user".to_string(),
        Role::Assistant => "assistant".to_string(),
    }
}

fn nova_image_source_to_anthropic(source: &ImageSource) -> AnthropicImageSource {
    AnthropicImageSource {
        source_type: source.source_type.clone(),
        media_type: source.media_type.clone(),
        data: source.data.clone(),
    }
}

fn nova_block_to_anthropic_block(
    block: &ContentBlock,
) -> Result<AnthropicContentBlock, ProviderTurnError> {
    match block {
        ContentBlock::Text { text } => Ok(AnthropicContentBlock::Text {
            text: text.clone(),
            cache_control: None,
        }),
        ContentBlock::Thinking {
            thinking,
            signature,
        } => Ok(AnthropicContentBlock::Thinking {
            thinking: thinking.clone(),
            signature: signature.clone(),
        }),
        ContentBlock::Image { source } => Ok(AnthropicContentBlock::Image {
            source: nova_image_source_to_anthropic(source),
        }),
        ContentBlock::ToolUse { id, name, input } => Ok(AnthropicContentBlock::ToolUse {
            id: id.clone(),
            name: name.clone(),
            input: input.clone(),
        }),
        ContentBlock::ToolResult {
            tool_use_id,
            is_error,
            content,
        } => Ok(AnthropicContentBlock::ToolResult {
            tool_use_id: tool_use_id.clone(),
            is_error: *is_error,
            content: nova_tool_result_content_to_anthropic(content)?,
            cache_control: None,
        }),
    }
}

fn nova_tool_result_content_to_anthropic(
    blocks: &[ContentBlock],
) -> Result<Vec<AnthropicContentBlock>, ProviderTurnError> {
    blocks
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => Ok(AnthropicContentBlock::Text {
                text: text.clone(),
                cache_control: None,
            }),
            ContentBlock::Image { source } => Ok(AnthropicContentBlock::Image {
                source: nova_image_source_to_anthropic(source),
            }),
            ContentBlock::Thinking { .. }
            | ContentBlock::ToolUse { .. }
            | ContentBlock::ToolResult { .. } => Err(ProviderTurnError::new(
                "Anthropic tool_result content only supports text and image blocks".to_string(),
            )),
        })
        .collect()
}

fn nova_content_to_anthropic_content(
    content: &Content,
) -> Result<AnthropicMessageContent, ProviderTurnError> {
    match content {
        Content::Text(text) => Ok(AnthropicMessageContent::Text(text.clone())),
        Content::Blocks(blocks) => blocks
            .iter()
            // 被流中断截断的半截 thinking 块签名残缺（甚至为空），
            // Anthropic 系端点会校验回传 thinking 块的 signature，直接剔除；
            // 事件日志与 UI 展示不受影响，仅重发侧丢弃。
            .filter(|block| {
                !matches!(
                    block,
                    ContentBlock::Thinking { signature, .. } if signature.trim().is_empty()
                )
            })
            .map(nova_block_to_anthropic_block)
            .collect::<Result<Vec<_>, _>>()
            .map(AnthropicMessageContent::Blocks),
    }
}

fn nova_messages_to_anthropic_messages(
    messages: &[Message],
) -> Result<Vec<AnthropicMessage>, ProviderTurnError> {
    let raw: Vec<AnthropicMessage> = messages
        .iter()
        .map(|message| -> Result<AnthropicMessage, ProviderTurnError> {
            Ok(AnthropicMessage {
                role: nova_role_to_anthropic_role(&message.role),
                content: nova_content_to_anthropic_content(&message.content)?,
            })
        })
        .collect::<Result<Vec<AnthropicMessage>, ProviderTurnError>>()?
        // 剔除 signature 后可能剩下空块列表的消息（如纯 thinking 半截回复），
        // 空 content 对 Anthropic 系端点是非法报文。
        .into_iter()
        .filter(|message| match &message.content {
            AnthropicMessageContent::Blocks(blocks) => !blocks.is_empty(),
            AnthropicMessageContent::Text(_) => true,
        })
        .collect();

    Ok(normalize_anthropic_messages(raw))
}

/// 对消息序列执行 Anthropic 协议严格规范化自愈：
/// 1. 确保每一个 `tool_use` 在下一条消息中都有对应的 `tool_result`，
///    若被中断/取消/异常导致缺失，自动合成一个错误 `tool_result` 补齐，杜绝 400 Bad Request；
/// 2. 合并连续的同角色消息（Anthropic 强制要求 user 与 assistant 交替）；
/// 3. 保证首条消息必须为 user。
fn normalize_anthropic_messages(raw: Vec<AnthropicMessage>) -> Vec<AnthropicMessage> {
    if raw.is_empty() {
        return raw;
    }

    let mut out: Vec<AnthropicMessage> = Vec::with_capacity(raw.len() + 2);
    let mut i = 0;

    while i < raw.len() {
        let msg = raw[i].clone();

        if msg.role == "assistant" {
            let mut expected_tool_ids = Vec::new();
            if let AnthropicMessageContent::Blocks(blocks) = &msg.content {
                for b in blocks {
                    if let AnthropicContentBlock::ToolUse { id, .. } = b {
                        expected_tool_ids.push(id.clone());
                    }
                }
            }

            out.push(msg);

            if !expected_tool_ids.is_empty() {
                let mut answered_ids = std::collections::HashSet::new();
                let next_is_user = if i + 1 < raw.len() && raw[i + 1].role == "user" {
                    if let AnthropicMessageContent::Blocks(next_blocks) = &raw[i + 1].content {
                        for b in next_blocks {
                            if let AnthropicContentBlock::ToolResult { tool_use_id, .. } = b {
                                answered_ids.insert(tool_use_id.clone());
                            }
                        }
                    }
                    true
                } else {
                    false
                };

                let missing_ids: Vec<String> = expected_tool_ids
                    .into_iter()
                    .filter(|id| !answered_ids.contains(id))
                    .collect();

                if !missing_ids.is_empty() {
                    let patch_blocks: Vec<AnthropicContentBlock> = missing_ids
                        .into_iter()
                        .map(|id| AnthropicContentBlock::ToolResult {
                            tool_use_id: id,
                            is_error: true,
                            content: vec![AnthropicContentBlock::Text {
                                text: "工具执行被中断、取消或未记录结果。".to_string(),
                                cache_control: None,
                            }],
                            cache_control: None,
                        })
                        .collect();

                    if next_is_user {
                        let mut next_msg = raw[i + 1].clone();
                        match &mut next_msg.content {
                            AnthropicMessageContent::Blocks(b) => {
                                let mut new_blocks = patch_blocks;
                                new_blocks.append(b);
                                *b = new_blocks;
                            }
                            AnthropicMessageContent::Text(t) => {
                                let text_block = AnthropicContentBlock::Text {
                                    text: std::mem::take(t),
                                    cache_control: None,
                                };
                                let mut new_blocks = patch_blocks;
                                new_blocks.push(text_block);
                                next_msg.content = AnthropicMessageContent::Blocks(new_blocks);
                            }
                        }
                        out.push(next_msg);
                        i += 2;
                        continue;
                    } else {
                        out.push(AnthropicMessage {
                            role: "user".to_string(),
                            content: AnthropicMessageContent::Blocks(patch_blocks),
                        });
                    }
                }
            }
            i += 1;
        } else {
            out.push(msg);
            i += 1;
        }
    }

    // 合并相邻同角色消息
    let mut merged: Vec<AnthropicMessage> = Vec::with_capacity(out.len());
    for msg in out {
        if let Some(last) = merged.last_mut() {
            if last.role == msg.role {
                let mut blocks_a = match std::mem::replace(&mut last.content, AnthropicMessageContent::Blocks(Vec::new())) {
                    AnthropicMessageContent::Blocks(b) => b,
                    AnthropicMessageContent::Text(t) => vec![AnthropicContentBlock::Text { text: t, cache_control: None }],
                };
                let blocks_b = match msg.content {
                    AnthropicMessageContent::Blocks(b) => b,
                    AnthropicMessageContent::Text(t) => vec![AnthropicContentBlock::Text { text: t, cache_control: None }],
                };
                blocks_a.extend(blocks_b);
                last.content = AnthropicMessageContent::Blocks(blocks_a);
                continue;
            }
        }
        merged.push(msg);
    }

    // 确保首条消息必须是 user
    if let Some(first) = merged.first() {
        if first.role == "assistant" {
            merged.insert(0, AnthropicMessage {
                role: "user".to_string(),
                content: AnthropicMessageContent::Text("继续".to_string()),
            });
        }
    }

    merged
}

fn nova_tools_to_anthropic_tools(tools: Vec<Tool>) -> Vec<AnthropicTool> {
    let count = tools.len();
    tools
        .into_iter()
        .enumerate()
        .map(|(index, tool)| AnthropicTool {
            name: tool.name,
            description: tool.description,
            input_schema: tool.input_schema,
            // 最后一个工具挂 ephemeral：把 system + 完整工具定义纳入缓存前缀。
            // 工具描述很长（几 K token），不缓存则每轮全价重算。
            cache_control: if index + 1 == count {
                Some(CacheControl::ephemeral())
            } else {
                None
            },
        })
        .collect()
}

/// 消息历史增量缓存断点：给最后一条消息的最后一个可标记块（Text/ToolResult）挂 ephemeral。
/// 每轮请求重建消息数组，断点总是落在当前最后一条消息上——
/// 上一轮创建的缓存前缀（system + tools + 旧消息）本轮命中，仅新增部分走 cache_creation。
/// 与 system、tools 两处断点合计 3 个，低于 Anthropic 的 4 个上限。
fn mark_last_message_cacheable(messages: &mut [AnthropicMessage]) {
    let Some(last) = messages.last_mut() else {
        return;
    };
    match &mut last.content {
        AnthropicMessageContent::Text(text) => {
            let text = std::mem::take(text);
            last.content = AnthropicMessageContent::Blocks(vec![AnthropicContentBlock::Text {
                text,
                cache_control: Some(CacheControl::ephemeral()),
            }]);
        }
        AnthropicMessageContent::Blocks(blocks) => {
            for block in blocks.iter_mut().rev() {
                match block {
                    AnthropicContentBlock::Text { cache_control, .. }
                    | AnthropicContentBlock::ToolResult { cache_control, .. } => {
                        *cache_control = Some(CacheControl::ephemeral());
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

fn anthropic_stop_sequences(profile: &crate::services::settings::ProviderProfile) -> Vec<String> {
    profile.stop_sequences.clone()
}

/// thinking 预算解析。
/// - 未配置（None）→ 视为"不限"：取 API 允许的最大值 max_tokens-1，模型想多长想多长。
///   budget 只是上限不是目标，模型思考完会自行停止，不会每次都花满。
/// - 显式配置了值 → 仍尊重用户设置，但夹到 [1024, max_tokens-1]，
///   超出上限不再报错（旧行为是整个请求失败）。
/// - max_tokens 本身过小（<= 1024）时无法满足 API 下限，静默关闭 thinking。
fn anthropic_thinking(
    profile: &crate::services::settings::ProviderProfile,
    max_tokens: u32,
) -> Result<Option<AnthropicThinking>, ProviderTurnError> {
    if !profile.anthropic_thinking_enabled {
        return Ok(None);
    }

    // Anthropic 硬性要求：1024 <= budget_tokens < max_tokens。
    let hard_max = max_tokens.saturating_sub(1);
    if hard_max < 1024 {
        return Ok(None);
    }

    let budget_tokens = match profile.anthropic_thinking_budget_tokens {
        None => hard_max,
        Some(budget) => budget.clamp(1024, hard_max),
    };

    Ok(Some(AnthropicThinking {
        thinking_type: "enabled".to_string(),
        budget_tokens,
    }))
}

pub(crate) fn build_request(
    core: &Core,
    messages: &[Message],
    agent_mode: AgentMode,
    conversation_id: Option<&str>,
) -> Result<BuiltAnthropicRequest, ProviderTurnError> {
    let settings =
        crate::services::settings::load_settings(core).map_err(ProviderTurnError::new)?;
    let profile = settings.active_provider_profile();
    let effective_model =
        crate::provider::client::effective_model_for_conversation(&settings, conversation_id);
    let nova_tools = tools::get_available_tools_for_agent(core, conversation_id);
    let tool_count = nova_tools.len();
    // 子代理与记忆整理会话钳制输出上限：报告/摘要撑死几千 token，模型库的大值
    //（如 DeepSeek 384K）会白白预占窗口，消息稍大就 400。
    let max_tokens = if crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id)
        || crate::agent::capabilities::memory_dir::is_consolidation_conversation(conversation_id)
    {
        model_context::get_max_output_tokens(&effective_model).min(16_384)
    } else {
        model_context::get_max_output_tokens(&effective_model)
    };

    let mut messages = nova_messages_to_anthropic_messages(messages)?;
    mark_last_message_cacheable(&mut messages);

    let request = AnthropicRequest {
        model: effective_model,
        max_tokens,
        system: Some(vec![AnthropicSystemBlock {
            block_type: "text",
            text: load_system_prompt(core, agent_mode, conversation_id)?,
            cache_control: Some(CacheControl::ephemeral()),
        }]),
        thinking: anthropic_thinking(&profile, max_tokens)?,
        messages,
        tools: nova_tools_to_anthropic_tools(nova_tools),
        stop_sequences: anthropic_stop_sequences(&profile),
        stream: true,
    };

    let input_tokens = token_counter::estimate_tokens_for_serializable(&request)
        .map(clamp_i64_to_u32)
        .map_err(ProviderTurnError::new)?;

    Ok(BuiltAnthropicRequest {
        request,
        estimate: ProviderPromptEstimate {
            input_tokens,
            source: "anthropic_request",
            tool_count,
        },
    })
}

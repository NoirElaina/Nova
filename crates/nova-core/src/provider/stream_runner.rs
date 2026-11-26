// 所有 provider 共用的流式 SSE 运行器。
//
// 架构：
//   - `StreamParser` trait：每个 provider 实现，只负责"把一行 SSE data 解析成 Delta 列表"
//   - `Delta` enum：统一的语义事件，与具体协议无关
//   - `run_streaming`：共享的 SSE 缓冲循环 + emit + 工具执行 + ProviderTurnResult 组装
//
// 添加新 provider 只需实现 `StreamParser`，不需要写任何 SSE 循环或 emit 代码。

use futures_util::StreamExt;
use crate::core::Core;
use tokio_util::sync::CancellationToken;

use super::sse_utils::{extract_sse_data, find_sse_event_delimiter, truncate_for_log};
use crate::provider::{ProviderTurnError, ProviderTurnResult};
use crate::agent::tools;
use crate::provider::types::{ChatMessageEvent, ContentBlock, Message, Role};
use crate::agent::utils::error_event::emit_backend_error;
use crate::provider::pricing::{self, TokenUsageBreakdown, TurnCostBreakdown};

/// 分支/子代理流式事件的类型化发射口。
/// 分支问答会话（`:branch:` 派生 ID）与子代理会话（`:sub:` 派生 ID）的流式增量
/// 必须包装父/子路由信息，避免前端把派生会话流事件当成主会话数据源。
fn emit_stream_event(
    core: &Core,
    conversation_id: Option<&str>,
    event: ChatMessageEvent,
) -> Result<(), String> {
    if crate::agent::orchestration::branch::is_branch_conversation(conversation_id) {
        let id = conversation_id.unwrap_or("");
        core.emit(crate::events::NovaEvent::BranchStream {
            parent_conversation_id: crate::agent::orchestration::branch::parent_conversation_id(id).to_string(),
            branch_id: crate::agent::orchestration::branch::branch_id_from_scope(id).to_string(),
            event,
        });
        return Ok(());
    }
    if crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id) {
        let id = conversation_id.unwrap_or("");
        core.emit(crate::events::NovaEvent::SubagentStream {
            parent_conversation_id: crate::agent::orchestration::subagent::parent_conversation_id(id).to_string(),
            sub_id: id.to_string(),
            event,
        });
        return Ok(());
    }
    Ok(())
}

// ─────────────────────────────────────────────
// Delta — 协议无关的流语义事件
// ─────────────────────────────────────────────

/// 一个已完成的工具调用，包含解析后的输入 JSON。
#[derive(Debug)]
pub struct ReadyToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

/// 流式解析过程中产生的语义事件。
/// parser 的 `parse_event` / `flush` 返回此 enum 的列表，runner 负责处理。
#[derive(Debug)]
pub enum Delta {
    /// 文本内容增量。
    Text(String),
    /// 推理/思考增量（reasoning_content / thinking delta）。
    Reasoning(String),
    /// 工具调用开始（首次出现工具名）。
    ToolStart { id: Option<String>, name: String },
    /// 工具参数 JSON 增量。
    ToolArgsDelta { id: Option<String>, args: String },
    /// 一批已完整累积的工具调用，parser 决定何时 emit（触发执行）。
    ToolsReady(Vec<ReadyToolCall>),
    /// Token 用量更新。
    Usage {
        input: Option<u32>,
        output: Option<u32>,
        cache_read: Option<u32>,
        cache_creation: Option<u32>,
    },
    /// 流结束信号，附带可选 stop_reason。
    Stop { reason: Option<String> },
    /// 完整的 Anthropic thinking/reasoning 块（写入 output_blocks 供多轮上下文传递）。
    ThinkingBlock { thinking: String, signature: String },
    /// 流内发生错误，附带错误消息（runner 会上报并返回 Err）。
    Error(String),
    /// 非致命警告（如未识别的事件类型被容忍忽略）：不阻断回合，
    /// runner 会通过 backend-warning 通道通知前端，确保丢弃的信息对用户可见。
    StreamWarning(String),
}

// ─────────────────────────────────────────────
// StreamParser trait
// ─────────────────────────────────────────────

/// provider 协议适配层。每个 provider 实现此 trait，只需关注：
/// 1. 如何把一行 SSE `data:` 内容解析为若干 `Delta`
/// 2. 流结束后是否有需要清理的残余状态
pub trait StreamParser: Send {
    /// 解析一行 SSE data 字符串，返回零个或多个语义事件。
    /// 返回 `Err(msg)` 时 runner 会上报错误并中止。
    fn parse_event(&mut self, data: &str) -> Result<Vec<Delta>, String>;

    /// 流结束（bytes stream 耗尽）后调用，用于 flush 残余状态。
    /// 例如 openai 的 pending_tool_calls 如果未经 finish_reason 触发，可在此处理。
    fn flush(&mut self) -> Vec<Delta> {
        Vec::new()
    }

    /// provider 标识字符串，用于错误日志。
    fn provider_name(&self) -> &'static str;
}

// ─────────────────────────────────────────────
// AssistantOutputBuilder — 保持 assistant 内容块的流式顺序
// ─────────────────────────────────────────────

/// 维护流式 assistant 输出的内部顺序。
///
/// 文本 delta 先进入 pending buffer；任何结构块入队前都会先 flush pending 文本，
/// 保证最终 snapshot 与模型实际输出顺序一致。
#[derive(Debug, Default)]
struct AssistantOutputBuilder {
    pending_reasoning: String,
    pending_text: String,
    full_text: String,
    blocks: Vec<ContentBlock>,
}

impl AssistantOutputBuilder {
    fn append_reasoning(&mut self, text: &str) {
        self.flush_pending_text();
        self.pending_reasoning.push_str(text);
    }

    fn append_text(&mut self, text: &str) {
        self.flush_pending_reasoning();
        self.pending_text.push_str(text);
        self.full_text.push_str(text);
    }

    fn push_tool_use(&mut self, id: String, name: String, input: serde_json::Value) {
        self.flush_pending_reasoning();
        self.flush_pending_text();
        self.push_block(ContentBlock::ToolUse { id, name, input });
    }

    fn push_thinking(&mut self, thinking: String, signature: String) {
        self.flush_pending_reasoning();
        self.flush_pending_text();
        self.push_block(ContentBlock::Thinking {
            thinking,
            signature,
        });
    }

    fn full_text(&self) -> &str {
        &self.full_text
    }

    fn has_content(&self) -> bool {
        !self.full_text.is_empty()
            || !self.pending_reasoning.is_empty()
            || !self.pending_text.is_empty()
            || !self.blocks.is_empty()
    }

    fn take_blocks(&mut self) -> Vec<ContentBlock> {
        self.flush_pending_reasoning();
        self.flush_pending_text();
        std::mem::take(&mut self.blocks)
    }

    fn push_block(&mut self, block: ContentBlock) {
        self.flush_pending_reasoning();
        self.flush_pending_text();
        self.blocks.push(block);
    }

    fn flush_pending_reasoning(&mut self) {
        if self.pending_reasoning.is_empty() {
            return;
        }
        let thinking = std::mem::take(&mut self.pending_reasoning);
        self.blocks.push(ContentBlock::Thinking {
            thinking,
            signature: String::new(),
        });
    }

    fn flush_pending_text(&mut self) {
        if self.pending_text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.pending_text);
        self.blocks.push(ContentBlock::Text { text });
    }
}

// ─────────────────────────────────────────────
// run_streaming — 共享 SSE 循环
// ─────────────────────────────────────────────

/// 运行 SSE 流式响应处理循环。
///
// 负责：
// - SSE 字节缓冲 + 事件分帧 + UTF-8 解码
// - 取消检查
// - 调用 `parser.parse_event` 解析每个 data 行
// - 将 Delta 转换为前端 `chat-stream` 事件（emit）
// - 执行工具调用（`ToolsReady` delta 触发）
// - 组装并返回 `ProviderTurnResult`
/// 流式响应空闲超时：连续该时长未收到任何数据即判定连接挂起。
const STREAM_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

pub async fn run_streaming<P: StreamParser>(
    parser: &mut P,
    core: &Core,
    response: reqwest::Response,
    conversation_id: Option<&str>,
    model: &str,
    cancel_token: CancellationToken,
) -> Result<ProviderTurnResult, ProviderTurnError> {
    let provider = parser.provider_name();
    let mut stream = response.bytes_stream();
    let mut sse_buffer: Vec<u8> = Vec::new();

    // assistant 输出块构建器：统一维护 Text / ToolUse / Thinking 的流式顺序。
    let mut assistant_output = AssistantOutputBuilder::default();
    // 记忆引用流式过滤器：对主会话静默吞掉 `<nova-mem-citation>...</nova-mem-citation>`，避免裸标签流入气泡。
    let mut citation_filter =
        crate::agent::capabilities::memory_dir::citations::CitationStreamFilter::new();
    let mut accumulated_tool_calls: Vec<tools::ToolCallRequest> = Vec::new();
    // 是否已经向前端发过 stop 事件。
    let mut emitted_stop = false;
    // 流内最近一次 stop_reason。
    let mut last_stop_reason: Option<String> = None;
    // token 用量。
    let mut current_input_tokens: Option<u32> = None;
    let mut current_output_tokens: Option<u32> = None;
    let mut current_cache_read_tokens: Option<u32> = None;
    let mut current_cache_creation_tokens: Option<u32> = None;

    // ── 主循环 ──────────────────────────────────────────────────────
    loop {
        // 取消信号即时响应：token.cancelled() 在 request_cancel 调用 token.cancel() 后立刻返回，
        // 无需轮询等待。
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            // 空闲看门狗：服务端既不发数据也不关连接时，不能让 turn 无限等待。
            // 每两个 chunk 之间重新计时，所以长回答不会误伤。
            _ = tokio::time::sleep(STREAM_IDLE_TIMEOUT) => {
                return Err(ProviderTurnError::new(format!(
                    "模型响应超时：连续 {} 秒未收到任何数据，连接可能已挂起",
                    STREAM_IDLE_TIMEOUT.as_secs()
                )));
            }
            _ = cancel_token.cancelled() => {
                tracing::info!(
                    provider = provider,
                    model = model,
                    "Provider SSE stream cancelled mid-response"
                );
                // 把已流式输出的部分内容封装成 partial assistant 消息返回，
                // 确保事件日志与 UI 历史保持一致。
                let partial_messages = build_partial_with_parser_flush(
                    parser,
                    &mut assistant_output,
                );
                return Ok(ProviderTurnResult {
                    messages: partial_messages,
                    tool_calls: accumulated_tool_calls,
                    stop_reason: Some("cancelled".into()),
                    input_tokens: current_input_tokens,
                    output_tokens: current_output_tokens,
                    cache_read_tokens: current_cache_read_tokens,
                    cache_creation_tokens: current_cache_creation_tokens,
                    cost: current_turn_cost(
                        provider,
                        model,
                        current_input_tokens,
                        current_output_tokens,
                        current_cache_read_tokens,
                        current_cache_creation_tokens,
                    ),
                    prevent_continuation: false,
                });
            }
        };

        // 流结束。
        let Some(chunk) = next_chunk else {
            break;
        };

        // 读取字节 chunk，失败时上报并返回错误。
        let bytes = match chunk {
            Ok(v) => v,
            Err(e) => {
                let err_str = e.to_string();

                // 容错机制：仅当**已经收到收尾事件**（stop_reason 已确定）后，
                // 对端/代理粗暴切断才可视为流自然终止。
                // 若连 stop 都没见到就断，说明这是一次被截断的响应：
                // 工具调用 JSON 可能半截、回答可能缺尾，必须如实报错而不是假装成功。
                if should_treat_eof_as_graceful(
                    &err_str,
                    assistant_output.has_content(),
                    last_stop_reason.as_deref(),
                ) {
                    tracing::warn!(
                        provider = %provider,
                        error = %err_str,
                        "Stream socket closed with decode/EOF/wsarecv after content received; treating as graceful stream termination"
                    );
                    break;
                }

                let msg = format!("{} stream chunk error: {}", provider, e);
                emit_backend_error(
                    core,
                    &format!("llm.providers.{}", provider),
                    msg.clone(),
                    Some("stream.chunk"),
                );
                return Err(ProviderTurnError::with_partial(
                    msg,
                    build_partial_with_parser_flush(
                        parser,
                        &mut assistant_output,
                    ),
                ));
            }
        };
        sse_buffer.extend_from_slice(&bytes);

        // 在缓冲区内消费所有完整 SSE 事件。
        while let Some((event_end, delimiter_len)) = find_sse_event_delimiter(&sse_buffer) {
            let event_bytes = sse_buffer[..event_end].to_vec();
            sse_buffer.drain(..event_end + delimiter_len);

            // UTF-8 解码失败时上报并中止。
            let event_raw = match String::from_utf8(event_bytes) {
                Ok(s) => s,
                Err(e) => {
                    let preview = String::from_utf8_lossy(e.as_bytes()).into_owned();
                    let msg = format!(
                        "{} stream returned non-UTF-8 SSE event. Preview: {}",
                        provider,
                        truncate_for_log(&preview, 800)
                    );
                    emit_backend_error(
                        core,
                        &format!("llm.providers.{}", provider),
                        msg.clone(),
                        Some("stream.utf8"),
                    );
                    return Err(ProviderTurnError::with_partial(
                        msg,
                        build_partial_with_parser_flush(
                            parser,
                            &mut assistant_output,
                        ),
                    ));
                }
            };

            let data = extract_sse_data(&event_raw);
            if data.is_empty() || data == "[DONE]" {
                continue;
            }

            // 调用 provider parser 解析 data 行 → Delta 列表。
            let deltas = match parser.parse_event(&data) {
                Ok(d) => d,
                Err(e) => {
                    emit_backend_error(
                        core,
                        &format!("llm.providers.{}", provider),
                        e.clone(),
                        Some("stream.parse"),
                    );
                    return Err(ProviderTurnError::with_partial(
                        e,
                        build_partial_with_parser_flush(
                            parser,
                            &mut assistant_output,
                        ),
                    ));
                }
            };

            // 处理每个 Delta。
            for delta in deltas {
                if let Err(e) = process_delta(
                    delta,
                    core,
                    conversation_id,
                    provider,
                    &mut assistant_output,
                    &mut citation_filter,
                    &mut accumulated_tool_calls,
                    &mut emitted_stop,
                    &mut last_stop_reason,
                    &mut current_input_tokens,
                    &mut current_output_tokens,
                    &mut current_cache_read_tokens,
                    &mut current_cache_creation_tokens,
                )
                .await
                {
                    return Err(ProviderTurnError::with_partial(
                        e,
                        build_partial_with_parser_flush(
                            parser,
                            &mut assistant_output,
                        ),
                    ));
                }
            }
        }
    }

    // 流结束后 flush parser 残余状态。
    let flush_deltas = parser.flush();
    for delta in flush_deltas {
        if let Err(e) = process_delta(
            delta,
            core,
            conversation_id,
            provider,
            &mut assistant_output,
            &mut citation_filter,
            &mut accumulated_tool_calls,
            &mut emitted_stop,
            &mut last_stop_reason,
            &mut current_input_tokens,
            &mut current_output_tokens,
            &mut current_cache_read_tokens,
            &mut current_cache_creation_tokens,
        )
        .await
        {
            return Err(ProviderTurnError::with_partial(
                e,
                build_partial_cancelled_messages(
                    &mut assistant_output,
                ),
            ));
        }
    }

    // 检查缓冲区是否有未消费的残余字节（不应出现）。
    if !sse_buffer.iter().all(u8::is_ascii_whitespace) {
        let preview = String::from_utf8_lossy(&sse_buffer).into_owned();
        let msg = format!(
            "{} stream ended with incomplete SSE event buffered. pending_bytes={}, preview={}",
            provider,
            sse_buffer.len(),
            truncate_for_log(&preview, 800)
        );
        emit_backend_error(
            core,
            &format!("llm.providers.{}", provider),
            msg.clone(),
            Some("stream.incomplete_event"),
        );
        return Err(ProviderTurnError::with_partial(
            msg,
            build_partial_with_parser_flush(
                parser,
                &mut assistant_output,
            ),
        ));
    }

    // 流结束后 flush citation 缓冲中非引用残余文本。
    let citation_tail = citation_filter.finish();
    if !citation_tail.is_empty()
        && !crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
        && !crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id)
        && !crate::agent::capabilities::memory_dir::is_consolidation_conversation(conversation_id)
    {
        core.emit_agent(crate::agent::events::AgentDomainEvent::TextDelta {
            turn_id: conversation_id.unwrap_or_default().to_string(),
            delta: citation_tail,
            trace_id: conversation_id.and_then(|cid| core.active_trace_id(Some(cid), None)),
        });
    }

    // 将剩余 pending 文本按顺序写入输出块。
    let output_blocks = assistant_output.take_blocks();

    // 若流内未发 stop，这里补发一次（仅用于子代理与分支会话）。
    if !emitted_stop
        && (crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
            || crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id))
    {
        emit_stream_event(
            core,
            conversation_id,
            ChatMessageEvent {
                r#type: "stop".into(),
                text: None,
                tool_use_id: None,
                tool_use_name: None,
                tool_use_input: None,
                tool_result: None,
                tool_is_error: None,
                token_usage: current_output_tokens,
                stop_reason: last_stop_reason.clone(),
                turn_state: Some("intermediate".into()),
                conversation_id: conversation_id.map(str::to_string),
            },
        )
        .ok();
    }

    let output_blocks_empty = output_blocks.is_empty();

    // 组装 assistant 消息。
    let result_messages = vec![Message {
        role: Role::Assistant,
        content: crate::provider::types::Content::Blocks(output_blocks),
    }];

    let final_stop_reason = last_stop_reason;

    // wire 级响应写入脱敏环形缓冲区，并在非空时落库到会话事件日志。
    let trace_meta = conversation_id.and_then(|cid| core.active_trace_for_conversation(cid));
    let active_turn_id = trace_meta.as_ref().map(|(tid, _)| tid.clone());
    let active_trace_id = trace_meta.as_ref().map(|(_, tr)| tr.clone());
    let body = serde_json::json!({
        "content": serde_json::to_value(&result_messages[0].content)
            .unwrap_or(serde_json::Value::Null),
        "text": assistant_output.full_text(),
        "stop_reason": final_stop_reason,
        "input_tokens": current_input_tokens,
        "output_tokens": current_output_tokens,
    });
    let scrubbed_body = nova_protocol::redact::redact_json_value(&body);
    core.record_redacted_wire(crate::core::RedactedWireRecord {
        timestamp_ms: chrono::Utc::now().timestamp_millis(),
        trace_id: active_trace_id.clone(),
        conversation_id: conversation_id.map(str::to_string),
        turn_id: active_turn_id.clone(),
        provider: provider.to_string(),
        model: model.to_string(),
        direction: crate::core::WireDirection::Response,
        url: None,
        status: Some(200),
        payload: scrubbed_body.clone(),
    });
    if !output_blocks_empty {
        if let Some(conv_id) = conversation_id {
            let event = crate::agent::session::SessionEvent::WireResponse {
                body: scrubbed_body,
                trace_id: active_trace_id,
            };
            if let Err(error) = crate::agent::session::append_event(
                core,
                conv_id,
                active_turn_id.as_deref(),
                &event,
            )
            .await
            {
                tracing::warn!(error = %error, "wire_response event append failed");
            }
        }
    }

    if output_blocks_empty && accumulated_tool_calls.is_empty() {
        let msg = format!(
            "{} provider returned empty assistant message. stop_reason={:?}, input_tokens={:?}, output_tokens={:?}",
            provider, final_stop_reason, current_input_tokens, current_output_tokens
        );
        emit_backend_error(
            core,
            &format!("llm.providers.{}", provider),
            msg.clone(),
            Some("stream.empty_assistant"),
        );
        return Err(ProviderTurnError::new(msg));
    }

    Ok(ProviderTurnResult {
        messages: result_messages,
        tool_calls: accumulated_tool_calls,
        stop_reason: final_stop_reason,
        input_tokens: current_input_tokens,
        output_tokens: current_output_tokens,
        cache_read_tokens: current_cache_read_tokens,
        cache_creation_tokens: current_cache_creation_tokens,
        cost: current_turn_cost(
            provider,
            model,
            current_input_tokens,
            current_output_tokens,
            current_cache_read_tokens,
            current_cache_creation_tokens,
        ),
        prevent_continuation: false,
    })
}

// ─────────────────────────────────────────────
// build_partial_cancelled_messages — 取消时组装已输出的部分 assistant 消息
// ─────────────────────────────────────────────

/// 中断（取消或错误）时将已积累的流式输出打包成消息列表返回，
/// 写入会话事件日志，使下轮重建的上下文与前端已见内容一致。
/// 中断（取消或错误）时将已积累的流式输出打包成消息列表返回，
/// 写入会话事件日志，使下轮重建的上下文与前端已见内容一致。
fn build_partial_cancelled_messages(
    assistant_output: &mut AssistantOutputBuilder,
) -> Vec<Message> {
    let output_blocks = assistant_output.take_blocks();
    if output_blocks.is_empty() {
        return Vec::new();
    }
    vec![Message {
        role: Role::Assistant,
        content: crate::provider::types::Content::Blocks(output_blocks),
    }]
}

/// 早退路径（取消/出错）组装 partial 消息的统一入口：
/// 相比 build_partial_cancelled_messages，先 flush parser 的残余状态——
/// 已流出但尚未收到收尾事件（如 content_block_stop）的 thinking/文本
/// 会在这里被原样提交，确保用户已经看到的半截思考不丢。
fn build_partial_with_parser_flush<P: StreamParser>(
    parser: &mut P,
    assistant_output: &mut AssistantOutputBuilder,
) -> Vec<Message> {
    for delta in parser.flush() {
        match delta {
            Delta::Text(text) => assistant_output.append_text(&text),
            Delta::ThinkingBlock { thinking, signature } => {
                assistant_output.push_thinking(thinking, signature);
            }
            _ => {}
        }
    }
    build_partial_cancelled_messages(assistant_output)
}

// ─────────────────────────────────────────────
// process_delta — 处理单个 Delta
// ─────────────────────────────────────────────

/// 处理一个 `Delta`：更新状态、emit 前端事件、收集待执行的工具调用。
#[allow(clippy::too_many_arguments)]
async fn process_delta(
    delta: Delta,
    core: &Core,
    conversation_id: Option<&str>,
    provider: &str,
    assistant_output: &mut AssistantOutputBuilder,
    citation_filter: &mut crate::agent::capabilities::memory_dir::citations::CitationStreamFilter,
    accumulated_tool_calls: &mut Vec<tools::ToolCallRequest>,
    emitted_stop: &mut bool,
    last_stop_reason: &mut Option<String>,
    current_input_tokens: &mut Option<u32>,
    current_output_tokens: &mut Option<u32>,
    current_cache_read_tokens: &mut Option<u32>,
    current_cache_creation_tokens: &mut Option<u32>,
) -> Result<(), String> {
    let is_consolidation =
        crate::agent::capabilities::memory_dir::is_consolidation_conversation(conversation_id);
    match delta {
        Delta::Text(text) => {
            assistant_output.append_text(&text);
            if is_consolidation {
                return Ok(());
            }
            let is_branch_or_sub = crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
                || crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id);
            if !is_branch_or_sub {
                let visible = citation_filter.push(&text);
                if !visible.is_empty() {
                    core.emit_agent(crate::agent::events::AgentDomainEvent::TextDelta {
                            turn_id: conversation_id.unwrap_or_default().to_string(),
                            delta: visible,
                            trace_id: conversation_id
                                .and_then(|cid| core.active_trace_id(Some(cid), None)),
                        },
                    );
                }
            } else {
                emit_stream_event(
                    core,
                    conversation_id,
                    ChatMessageEvent {
                        r#type: "text".into(),
                        text: Some(text),
                        tool_use_id: None,
                        tool_use_name: None,
                        tool_use_input: None,
                        tool_result: None,
                        tool_is_error: None,
                        token_usage: None,
                        stop_reason: None,
                        turn_state: Some("streaming_text".into()),
                        conversation_id: conversation_id.map(str::to_string),
                    },
                )
                .ok();
            }
        }

        Delta::Reasoning(text) => {
            assistant_output.append_reasoning(&text);
            if is_consolidation {
                return Ok(());
            }
            let is_branch_or_sub = crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
                || crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id);
            if !is_branch_or_sub {
                core.emit_agent(crate::agent::events::AgentDomainEvent::ThinkingDelta {
                        turn_id: conversation_id.unwrap_or_default().to_string(),
                        delta: text.clone(),
                        trace_id: conversation_id
                            .and_then(|cid| core.active_trace_id(Some(cid), None)),
                    },
                );
            } else {
                emit_stream_event(
                    core,
                    conversation_id,
                    ChatMessageEvent {
                        r#type: "reasoning".into(),
                        text: Some(text),
                        tool_use_id: None,
                        tool_use_name: None,
                        tool_use_input: None,
                        tool_result: None,
                        tool_is_error: None,
                        token_usage: None,
                        stop_reason: None,
                        turn_state: Some("streaming_reasoning".into()),
                        conversation_id: conversation_id.map(str::to_string),
                    },
                )
                .ok();
            }
        }

        Delta::ToolStart { id, name } => {
            if crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
                || crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id)
            {
                emit_stream_event(
                    core,
                    conversation_id,
                    ChatMessageEvent {
                        r#type: "tool-use-start".into(),
                        text: None,
                        tool_use_id: id,
                        tool_use_name: Some(name),
                        tool_use_input: None,
                        tool_result: None,
                        tool_is_error: None,
                        token_usage: None,
                        stop_reason: None,
                        turn_state: Some("tool_running".into()),
                        conversation_id: conversation_id.map(str::to_string),
                    },
                )
                .ok();
            }
        }

        Delta::ToolArgsDelta { id, args } => {
            if crate::agent::orchestration::branch::is_branch_conversation(conversation_id)
                || crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id)
            {
                emit_stream_event(
                    core,
                    conversation_id,
                    ChatMessageEvent {
                        r#type: "tool-json-delta".into(),
                        text: None,
                        tool_use_id: id,
                        tool_use_name: None,
                        tool_use_input: Some(args),
                        tool_result: None,
                        tool_is_error: None,
                        token_usage: None,
                        stop_reason: None,
                        turn_state: Some("tool_input_streaming".into()),
                        conversation_id: conversation_id.map(str::to_string),
                    },
                )
                .ok();
            }
        }

        Delta::ToolsReady(ready_calls) => {
            for call in ready_calls {
                assistant_output.push_tool_use(
                    call.id.clone(),
                    call.name.clone(),
                    call.input.clone(),
                );
                accumulated_tool_calls.push(tools::ToolCallRequest {
                    id: call.id,
                    name: call.name,
                    input: call.input,
                });
            }
        }

        Delta::Usage {
            input,
            output,
            cache_read,
            cache_creation,
        } => {
            if let Some(v) = input {
                *current_input_tokens = Some(v);
            }
            if let Some(v) = output {
                *current_output_tokens = Some(v);
            }
            if let Some(v) = cache_read {
                *current_cache_read_tokens = Some(v);
            }
            if let Some(v) = cache_creation {
                *current_cache_creation_tokens = Some(v);
            }
        }

        Delta::Stop { reason } => {
            if reason.is_some() {
                *last_stop_reason = reason.clone();
            }
            *emitted_stop = true;
            emit_stream_event(
                core,
                conversation_id,
                ChatMessageEvent {
                    r#type: "stop".into(),
                    text: None,
                    tool_use_id: None,
                    tool_use_name: None,
                    tool_use_input: None,
                    tool_result: None,
                    tool_is_error: None,
                    token_usage: *current_output_tokens,
                    stop_reason: reason,
                    turn_state: Some("intermediate".into()),
                    conversation_id: conversation_id.map(str::to_string),
                },
            )
            .ok();
        }

        Delta::ThinkingBlock {
            thinking,
            signature,
        } => {
            assistant_output.push_thinking(thinking, signature);
        }

        Delta::Error(msg) => {
            emit_backend_error(
                core,
                &format!("llm.providers.{}", provider),
                msg.clone(),
                Some("stream.provider_error"),
            );
            return Err(msg);
        }

        Delta::StreamWarning(msg) => {
            crate::agent::utils::error_event::emit_backend_warning(
                core,
                &format!("llm.providers.{}", provider),
                msg.clone(),
                Some("stream.warning"),
            );
        }
    }
    Ok(())
}

fn current_turn_cost(
    provider: &str,
    model: &str,
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    cache_read_tokens: Option<u32>,
    cache_creation_tokens: Option<u32>,
) -> Option<TurnCostBreakdown> {
    if model.trim().is_empty() {
        return None;
    }
    let usage = TokenUsageBreakdown {
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_creation_tokens,
    };
    pricing::calculate_for_model(
        model,
        &usage,
        pricing::cache_billing_for_provider(provider),
    )
}

/// 工具结果是否表示需要用户输入（type == "needs_user_input"）。
pub fn is_needs_user_input_payload(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("type")
                .and_then(|t| t.as_str())
                .map(|s| s == "needs_user_input")
        })
        .unwrap_or(false)
}

pub(crate) fn should_treat_eof_as_graceful(
    err_str: &str,
    has_content: bool,
    last_stop_reason: Option<&str>,
) -> bool {
    crate::provider::is_disconnect_error_message(err_str)
        && has_content
        && last_stop_reason.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eof_before_stop_reason_never_succeeds() {
        assert!(!should_treat_eof_as_graceful("unexpected EOF", true, None));
        assert!(!should_treat_eof_as_graceful("wsarecv: 10054", false, Some("end_turn")));
        assert!(should_treat_eof_as_graceful(
            "error decoding response body",
            true,
            Some("end_turn"),
        ));
        assert!(!should_treat_eof_as_graceful(
            "HTTP 401 unauthorized",
            true,
            Some("end_turn"),
        ));
    }
}

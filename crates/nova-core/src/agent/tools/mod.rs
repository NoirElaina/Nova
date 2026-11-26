mod ask_user_question_tool;
mod board_tool;
mod browser_tool;
mod config_tool;
mod edit_tool;
mod glob_tool;
pub(crate) mod grep_tool;
mod list_mcp_resources_tool;
mod load_tool_tool;
mod mcp_auth_tool;
mod memory_tools;
mod multi_edit_tool;
mod read_mcp_resource_tool;
mod read_tool;
mod skill_tool;
mod spawn_agent_tool;
mod task_tool;
mod todo_write_tool;
mod unified_exec_tool;
mod web_fetch_tool;
mod web_search_tool;
mod write_plan_tool;
mod write_tool;

pub mod apply_patch;
pub mod orchestrator;
pub mod registry;
pub mod shared;

pub use orchestrator::{ToolExecutionContext, ToolOrchestrator};

#[allow(unused_imports)]
pub(crate) use registry::{CustomToolHandler, ToolRegistry};
pub(crate) use registry::global_tool_registry;

pub(crate) fn builtin_tool_registrations() -> Vec<ToolRegistration> {
    let mut tools = Vec::with_capacity(32);
    tools.push(apply_patch::tool::registration());
    tools.extend(ask_user_question_tool::registrations());
    tools.extend(board_tool::registrations());
    tools.extend(browser_tool::registrations());
    tools.extend(config_tool::registrations());
    tools.extend(edit_tool::registrations());
    tools.extend(glob_tool::registrations());
    tools.extend(grep_tool::registrations());
    tools.extend(list_mcp_resources_tool::registrations());
    tools.extend(load_tool_tool::registrations());
    tools.extend(mcp_auth_tool::registrations());
    tools.extend(memory_tools::registrations());
    tools.extend(multi_edit_tool::registrations());
    tools.extend(read_mcp_resource_tool::registrations());
    tools.extend(read_tool::registrations());
    tools.extend(skill_tool::registrations());
    tools.extend(spawn_agent_tool::registrations());
    tools.extend(task_tool::registrations());
    tools.extend(todo_write_tool::registrations());
    tools.extend(unified_exec_tool::registrations());
    tools.extend(web_fetch_tool::registrations());
    tools.extend(web_search_tool::registrations());
    tools.extend(write_plan_tool::registrations());
    tools.extend(write_tool::registrations());
    tools
}

use crate::provider::types::{Message, Tool};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use crate::core::Core;

pub(crate) type ToolExecResult = Result<ToolOutcome, ToolFailure>;
pub(crate) type AppExecuteFuture = Pin<Box<dyn Future<Output = ToolExecResult> + Send>>;
pub(crate) type AppExecuteFn = fn(Core, Option<String>, Value) -> AppExecuteFuture;
pub(crate) type PermissionFn = fn(&Value) -> Option<ToolPermissionDescriptor>;

#[derive(Debug, Clone)]
pub(crate) struct ToolOutcome {
    pub output: String,
    pub additional_messages: Vec<Message>,
    pub prevent_continuation: bool,
    pub stop_reason: Option<String>,
}

impl ToolOutcome {
    pub(crate) fn text(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            additional_messages: Vec::new(),
            prevent_continuation: false,
            stop_reason: None,
        }
    }

    pub(crate) fn json(value: Value) -> Self {
        Self::text(value.to_string())
    }

    pub(crate) fn with_additional_messages(mut self, messages: Vec<Message>) -> Self {
        self.additional_messages = messages;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolFailureKind {
    Execution,
    InvalidInput,
    PermissionDenied,
    UnknownTool,
    Cancelled,
    Mcp,
    Hook,
}

#[derive(Debug, Clone)]
pub(crate) struct ToolFailure {
    pub message: String,
    pub kind: ToolFailureKind,
    pub additional_messages: Vec<Message>,
    pub prevent_continuation: bool,
    pub stop_reason: Option<String>,
    pub suppress_backend_error: bool,
}

impl ToolFailure {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: ToolFailureKind::Execution,
            additional_messages: Vec::new(),
            prevent_continuation: false,
            stop_reason: None,
            suppress_backend_error: false,
        }
    }

    pub(crate) fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(message).with_kind(ToolFailureKind::InvalidInput)
    }

    pub(crate) fn permission_denied(message: impl Into<String>) -> Self {
        Self::new(message).with_kind(ToolFailureKind::PermissionDenied)
    }

    pub(crate) fn unknown_tool(message: impl Into<String>) -> Self {
        Self::new(message).with_kind(ToolFailureKind::UnknownTool)
    }

    pub(crate) fn cancelled(message: impl Into<String>) -> Self {
        Self::new(message)
            .with_kind(ToolFailureKind::Cancelled)
            .suppress_backend_error()
    }

    pub(crate) fn mcp(message: impl std::fmt::Display) -> Self {
        Self::new(message.to_string()).with_kind(ToolFailureKind::Mcp)
    }

    pub(crate) fn hook(message: impl Into<String>) -> Self {
        Self::new(message).with_kind(ToolFailureKind::Hook)
    }

    pub(crate) fn with_kind(mut self, kind: ToolFailureKind) -> Self {
        self.kind = kind;
        self
    }

    pub(crate) fn suppress_backend_error(mut self) -> Self {
        self.suppress_backend_error = true;
        self
    }

    pub(crate) fn to_nova_core_error(&self, tool: &str) -> crate::NovaCoreError {
        match self.kind {
            ToolFailureKind::InvalidInput => {
                crate::NovaCoreError::InvalidInput(self.message.clone())
            }
            ToolFailureKind::PermissionDenied => {
                crate::NovaCoreError::PermissionDenied(self.message.clone())
            }
            ToolFailureKind::UnknownTool => {
                crate::NovaCoreError::NotFound(format!("Unknown tool '{}': {}", tool, self.message))
            }
            ToolFailureKind::Cancelled => crate::NovaCoreError::Cancelled,
            ToolFailureKind::Mcp => crate::NovaCoreError::mcp(tool, self.message.clone()),
            ToolFailureKind::Execution | ToolFailureKind::Hook => crate::NovaCoreError::ToolFailed {
                tool: tool.to_string(),
                message: self.message.clone(),
            },
        }
    }
}

impl From<String> for ToolFailure {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for ToolFailure {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ToolPermissionDescriptor {
    // signature: 当前敏感操作的稳定签名，用于会话内权限复用、去重与持久化规则匹配。
    pub signature: String,
    // preview: 展示给用户看的简短操作摘要。
    pub preview: String,
    // warning: 风险提示文案；为空表示仅记录该操作，不额外提示风险。
    pub warning: Option<String>,
    // risk: 操作风险级别（事实描述），是否审批由审批策略裁决。
    pub risk: crate::agent::permissions::RiskLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolDisclosure {
    /// 高频核心工具：始终在工具清单里。
    Core,
    /// 低频工具：不进默认清单，由模型通过 LoadTool 按需加载。
    Deferred,
}

#[derive(Clone, Copy)]
pub(crate) struct ToolRegistration {
    // tool: 暴露给模型看的静态定义（name/description/schema）。
    tool: fn() -> Tool,
    // execute_with_app: 唯一执行入口，始终携带 Core / conversation_id / workspace context。
    execute_with_app: AppExecuteFn,
    // permission: 工具自己的权限描述函数；内置工具不再走按名字兜底。
    permission: Option<PermissionFn>,
    // read_only: 只读工具可进入批量并发执行队列。
    read_only: bool,
    // disclosure: 渐进式披露分级（Core 始终可见 / Deferred 按需加载）。
    disclosure: ToolDisclosure,
}

pub(crate) const fn app_tool(
    tool: fn() -> Tool,
    execute_with_app: AppExecuteFn,
    read_only: bool,
    permission: Option<PermissionFn>,
    disclosure: ToolDisclosure,
) -> ToolRegistration {
    ToolRegistration {
        tool,
        execute_with_app,
        permission,
        read_only,
        disclosure,
    }
}

#[derive(Debug, Clone)]
pub struct ToolCallRequest {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone)]
pub struct ToolCallResult {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub output: String,
    pub is_error: bool,
    pub additional_messages: Vec<crate::provider::types::Message>,
    pub prevent_continuation: bool,
    pub stop_reason: Option<String>,
}

fn find_tool_definition(name: &str) -> Option<Tool> {
    global_tool_registry()
        .get_definition(name)
        .or_else(|| crate::agent::capabilities::mcp_tools::find_cached_mcp_tool(name))
}

fn find_registered_tool(name: &str) -> Option<registry::ToolEntry> {
    global_tool_registry().get(name)
}

fn validate_tool_input(name: &str, input: &Value) -> Result<(), String> {
    if let Some(tool) = find_tool_definition(name) {
        let validator = jsonschema::validator_for(&tool.input_schema)
            .map_err(|error| format!("Tool schema validation failed for '{}': {}", name, error))?;
        let errors: Vec<_> = validator.iter_errors(input).collect();
        if errors.is_empty() {
            return Ok(());
        }

        let detail = errors
            .iter()
            .map(|error| {
                let instance_path = error.instance_path().to_string();
                let path = if instance_path.is_empty() {
                    name.to_string()
                } else {
                    format!("{}{}", name, instance_path)
                };
                format!("{}: {}", path, error)
            })
            .collect::<Vec<_>>()
            .join("; ");

        return Err(format!(
            "Input validation failed for '{}': {}",
            name, detail
        ));
    }

    Ok(())
}

pub(crate) fn is_read_only_tool(name: &str) -> bool {
    if let Some(read_only) = global_tool_registry().is_read_only(name) {
        return read_only;
    }

    if let Some(read_only) = crate::agent::capabilities::mcp_tools::dynamic_tool_read_only(name) {
        return read_only;
    }

    false
}

fn max_tool_use_concurrency() -> usize {
    std::env::var("NOVA_MAX_TOOL_USE_CONCURRENCY")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(10)
}

fn cancelled_result_from_call(call: ToolCallRequest, reason: &str) -> ToolCallResult {
    ToolCallResult {
        id: call.id,
        name: call.name,
        input: call.input,
        output: reason.to_string(),
        is_error: true,
        additional_messages: Vec::new(),
        prevent_continuation: false,
        stop_reason: None,
    }
}

fn merge_controls(
    additional_messages: &mut Vec<Message>,
    prevent_continuation: &mut bool,
    stop_reason: &mut Option<String>,
    messages: Vec<Message>,
    should_prevent: bool,
    reason: Option<String>,
) {
    additional_messages.extend(messages);
    if should_prevent {
        *prevent_continuation = true;
        if stop_reason.is_none() {
            *stop_reason = reason;
        }
    }
}

fn emit_tool_failure(core: &Core, name: &str, failure: &ToolFailure) {
    if failure.suppress_backend_error || failure.kind == ToolFailureKind::Cancelled {
        return;
    }

    let structured = failure.to_nova_core_error(name);
    tracing::warn!(
        tool = %name,
        rpc_code = structured.json_rpc_code(),
        error_info = ?structured.to_nova_error_info(),
        "Tool execution failed"
    );

    crate::agent::utils::error_event::emit_backend_error(
        core,
        "tool.execute",
        format!("工具 {} 执行失败：{}", name, failure.message),
        Some(name),
    );
}

#[allow(clippy::too_many_arguments)]
async fn finalize_failure_result(
    core: &Core,
    conversation_id: Option<&str>,
    id: String,
    name: String,
    input: Value,
    mut failure: ToolFailure,
    mut additional_messages: Vec<Message>,
    mut prevent_continuation: bool,
    mut stop_reason: Option<String>,
) -> ToolCallResult {
    merge_controls(
        &mut additional_messages,
        &mut prevent_continuation,
        &mut stop_reason,
        failure.additional_messages.clone(),
        failure.prevent_continuation,
        failure.stop_reason.clone(),
    );

    let failure_hook = crate::agent::lifecycle::hooks::run_post_tool_use_failure_hooks(
        core,
        &name,
        &input,
        &failure.message,
        conversation_id,
    )
    .await;
    merge_controls(
        &mut additional_messages,
        &mut prevent_continuation,
        &mut stop_reason,
        failure_hook.additional_messages,
        failure_hook.prevent_continuation,
        failure_hook.stop_reason,
    );
    if let Some(err) = failure_hook.override_error {
        failure = ToolFailure::hook(err);
    }

    emit_tool_failure(core, &name, &failure);

    ToolCallResult {
        id,
        name,
        input,
        output: failure.message,
        is_error: true,
        additional_messages,
        prevent_continuation,
        stop_reason,
    }
}

pub(crate) async fn execute_single_tool_call(
    core: &Core,
    conversation_id: Option<&str>,
    call: ToolCallRequest,
) -> ToolCallResult {
    let ToolCallRequest { id, name, input } = call;
    let mut additional_messages = Vec::new();
    let mut prevent_continuation = false;
    let mut stop_reason: Option<String> = None;

    // 子智能体生命周期挂钩（SubagentStart/SubagentStop）由 TaskTool 在
    // 子代理真正启动/返回时自行触发，不在通用执行链里按工具角色猜测。
    let pre_hook =
        crate::agent::lifecycle::hooks::run_pre_tool_use_hooks(core, &name, &input, conversation_id)
            .await;
    additional_messages.extend(pre_hook.additional_messages);
    if pre_hook.prevent_continuation {
        prevent_continuation = true;
        stop_reason = pre_hook.stop_reason.clone();
    }

    if let Some(err) = pre_hook.override_error {
        return finalize_failure_result(
            core,
            conversation_id,
            id,
            name,
            input,
            ToolFailure::hook(err),
            additional_messages,
            prevent_continuation,
            stop_reason,
        )
        .await;
    }

    if let Err(e) = validate_tool_input(&name, &input) {
        return finalize_failure_result(
            core,
            conversation_id,
            id,
            name,
            input,
            ToolFailure::invalid_input(e),
            additional_messages,
            prevent_continuation,
            stop_reason,
        )
        .await;
    }

    let cancel_token = crate::agent::cancellation::get_token(conversation_id);
    let outcome = tokio::select! {
        biased;
        _ = cancel_token.cancelled() => {
            return finalize_failure_result(
                core,
                conversation_id,
                id,
                name,
                input,
                ToolFailure::cancelled("Tool execution cancelled"),
                additional_messages,
                true,
                Some("cancelled".into()),
            )
            .await;
        }
        res = execute_tool_with_app(core, conversation_id, &name, input.clone()) => match res {
            Ok(outcome) => outcome,
            Err(failure) => {
                return finalize_failure_result(
                    core,
                    conversation_id,
                    id,
                    name,
                    input,
                    failure,
                    additional_messages,
                    prevent_continuation,
                    stop_reason,
                )
                .await;
            }
        }
    };

    let tool_output = outcome.output;
    merge_controls(
        &mut additional_messages,
        &mut prevent_continuation,
        &mut stop_reason,
        outcome.additional_messages,
        outcome.prevent_continuation,
        outcome.stop_reason,
    );

    let post_hook = crate::agent::lifecycle::hooks::run_post_tool_use_hooks(
        core,
        &name,
        &input,
        &tool_output,
        conversation_id,
    )
    .await;
    merge_controls(
        &mut additional_messages,
        &mut prevent_continuation,
        &mut stop_reason,
        post_hook.additional_messages,
        post_hook.prevent_continuation,
        post_hook.stop_reason,
    );
    if let Some(err) = post_hook.override_error {
        return finalize_failure_result(
            core,
            conversation_id,
            id,
            name,
            input,
            ToolFailure::hook(err),
            additional_messages,
            prevent_continuation,
            stop_reason,
        )
        .await;
    }

    ToolCallResult {
        id,
        name,
        input,
        is_error: false,
        output: tool_output,
        additional_messages,
        prevent_continuation,
        stop_reason,
    }
}


pub(crate) fn permission_descriptor_for_tool(
    name: &str,
    input: &Value,
) -> Option<ToolPermissionDescriptor> {
    global_tool_registry().permission_descriptor(name, input)
}

// 取当前注册工具列表，用于在 LLM 提示里传给模型，告诉模型可调用哪些功能。
pub fn get_available_tools() -> Vec<Tool> {
    global_tool_registry().list_all_tools()
}

/// 所有声明为 Deferred 的内置工具定义（LoadTool 目录与按需加载用）。
pub(crate) fn deferred_tool_definitions() -> Vec<Tool> {
    global_tool_registry()
        .list_all_tools()
        .into_iter()
        .filter(|tool| {
            global_tool_registry().disclosure(&tool.name) == Some(ToolDisclosure::Deferred)
        })
        .collect()
}

/// 按名字查披露分级（未注册工具返回 None）。
fn disclosure_for_tool(name: &str) -> Option<ToolDisclosure> {
    global_tool_registry().disclosure(name)
}

/// 渐进披露入口工具名（系统提示词与目录过滤共用）。
pub(crate) const LOAD_TOOL_NAME: &str = "LoadTool";

/// 按会话挂载的智能体套件过滤后的工具列表。
/// 会话未挂载 bundle 或 bundle 工具清单为 null 时等价于全部工具；
/// provider adapter 一律走这里。
/// 子代理会话（`:sub:` 派生 ID）：只暴露只读白名单，不含 MCP/Task，
/// 防止子代理获得任何修改能力或递归派生。
/// 渐进式披露开启时：内置工具仅保留 Core + 本会话已加载的 Deferred；
/// MCP 工具不参与披露，全量保留。
pub fn get_available_tools_for_agent(core: &Core, conversation_id: Option<&str>) -> Vec<Tool> {
    // 分支问答会话（`:branch:` 派生 ID）：不暴露任何工具，纯文本问答，
    // 防止分支获得工作区修改能力。
    if crate::agent::orchestration::branch::is_branch_conversation(conversation_id) {
        return Vec::new();
    }

    if crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id) {
        return get_available_tools()
            .into_iter()
            .filter(|tool| {
                crate::agent::orchestration::subagent::SUBAGENT_ALLOWED_TOOLS
                    .contains(&tool.name.as_str())
            })
            .collect();
    }

    // Phase 2 记忆整合会话：仅暴露工作区文件读写工具（配合执行期 memory_root 路径围栏，禁止联网/Shell/MCP）。
    if crate::agent::capabilities::memory_dir::is_consolidation_conversation(conversation_id) {
        return get_available_tools()
            .into_iter()
            .filter(|tool| {
                crate::agent::capabilities::memory_dir::CONSOLIDATE_ALLOWED_TOOLS
                    .contains(&tool.name.as_str())
            })
            .collect();
    }

    let memory_enabled = crate::services::settings::load_settings(core)
        .map(|s| s.memory_enabled)
        .unwrap_or(true);
    let builtin: Vec<Tool> = get_available_tools()
        .into_iter()
        .filter(|tool| {
            memory_enabled || !nova_protocol::misc::DEFAULT_ONLY_TOOLS.contains(&tool.name.as_str())
        })
        .collect();

    // 智能体套件过滤：内置工具口径。
    let bundle_filtered: Vec<Tool> = match crate::agent::capabilities::agent_bundles::active_bundle(core, conversation_id) {
        None => builtin,
        Some(bundle) => builtin
            .into_iter()
            .filter(|tool| bundle.is_tool_enabled(&tool.name))
            .collect(),
    };

    // 披露开关关闭：全量暴露（与重构前行为一致），并隐藏孤立的 LoadTool。
    let disclosure_enabled = crate::services::settings::load_settings(core)
        .map(|settings| settings.progressive_tool_disclosure)
        .unwrap_or(true);
    let mut final_tools: Vec<Tool> = if !disclosure_enabled {
        bundle_filtered
            .into_iter()
            .filter(|tool| tool.name != LOAD_TOOL_NAME)
            .collect()
    } else {
        let disclosed = crate::agent::capabilities::tool_disclosure::disclosed_tools(core, conversation_id);
        bundle_filtered
            .into_iter()
            .filter(|tool| {
                match disclosure_for_tool(&tool.name) {
                    // 内置工具：Core 始终可见，Deferred 需本会话已加载。
                    Some(ToolDisclosure::Core) => true,
                    Some(ToolDisclosure::Deferred) => disclosed.contains(&tool.name),
                    // 非内置（MCP 动态）：不参与披露。
                    None => true,
                }
            })
            .collect()
    };

    // 动态注入 MCP 工具：
    // MCP 工具不参与渐进式披露，全量对主代理暴露（子代理白名单在上方拦截）。
    // 若当前会话挂载了 AgentBundle，按 enabled_mcp_servers 过滤。
    let active_bundle = crate::agent::capabilities::agent_bundles::active_bundle(core, conversation_id);
    let mcp_tools = crate::agent::capabilities::mcp_tools::cached_mcp_tools()
        .into_iter()
        .filter(|tool| {
            match crate::agent::capabilities::mcp_tools::parse_mcp_tool_name(&tool.name) {
                Some((server, _)) => match &active_bundle {
                    Some(b) => b.is_mcp_server_enabled(&server),
                    None => true,
                },
                None => true,
            }
        });
    final_tools.extend(mcp_tools);
    final_tools
}

// 在带 Core 的环境中执行工具，附带权限校验和 MCP 代理能力。
pub(crate) async fn execute_tool_with_app(
    core: &Core,
    conversation_id: Option<&str>,
    name: &str,
    input: Value,
) -> ToolExecResult {
    // 子代理执行期白名单强制：即使模型尝试按名调用非白名单工具
    //（含 MCP 动态分发），也在此直接拒绝。与工具列表过滤互为双保险。
    if crate::agent::orchestration::subagent::is_subagent_conversation(conversation_id)
        && !crate::agent::orchestration::subagent::SUBAGENT_ALLOWED_TOOLS.contains(&name)
    {
        return Err(ToolFailure::permission_denied(format!(
            "Tool '{}' is not available to subagents (read-only whitelist enforced)",
            name
        )));
    }

    // 记忆整合隔离上下文：硬围栏约束在 `<app_data>/memory/` 内安全读写，跳过交互审批。
    if crate::agent::capabilities::memory_dir::is_consolidation_conversation(conversation_id) {
        if let Err(reason) = crate::agent::capabilities::memory_dir::enforce_consolidation_path_jail(
            core, name, &input,
        ) {
            return Err(ToolFailure::permission_denied(reason));
        }
        if let Some(entry) = find_registered_tool(name) {
            return entry
                .execute(core.clone(), conversation_id.map(str::to_string), input)
                .await;
        }
        return Err(ToolFailure::unknown_tool(format!("Unknown tool: {}", name)));
    }

    match crate::agent::permissions::enforce_tool_permission(
        core,
        conversation_id,
        name,
        &input,
    ) {
        crate::agent::permissions::PermissionEnforcement::Allow => {}
        crate::agent::permissions::PermissionEnforcement::Deny(e) => {
            return Err(ToolFailure::permission_denied(e));
        }
        crate::agent::permissions::PermissionEnforcement::AskUser {
            request_id,
            payload,
        } => {
            if let Err(e) = shared::permission_runtime::await_permission_and_recheck(
                core,
                conversation_id,
                name,
                &input,
                request_id,
                payload,
            )
            .await
            {
                return Err(ToolFailure::permission_denied(e));
            }
        }
    }

    if let Some(output) = crate::agent::capabilities::mcp_tools::execute_dynamic_with_app(
        core,
        conversation_id,
        name,
        input.clone(),
    )
    .await
    {
        return output;
    }

    if let Some(entry) = find_registered_tool(name) {
        return entry
            .execute(core.clone(), conversation_id.map(str::to_string), input)
            .await;
    }

    Err(ToolFailure::unknown_tool(format!("Unknown tool: {}", name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_protocol::errors::NovaErrorInfo;

    #[test]
    fn tool_failure_maps_cleanly_to_nova_core_error() {
        let invalid = ToolFailure::invalid_input("missing arg").to_nova_core_error("Read");
        assert_eq!(invalid.json_rpc_code(), crate::error::RPC_INVALID_PARAMS);
        assert_eq!(invalid.to_nova_error_info(), NovaErrorInfo::BadRequest);

        let denied = ToolFailure::permission_denied("blocked").to_nova_core_error("Bash");
        assert_eq!(denied.json_rpc_code(), crate::error::RPC_PERMISSION_DENIED);

        let unknown = ToolFailure::unknown_tool("no such tool").to_nova_core_error("Ghost");
        assert_eq!(unknown.json_rpc_code(), crate::error::RPC_NOT_FOUND);

        let mcp = ToolFailure::mcp("connection reset").to_nova_core_error("mcp__demo__ping");
        assert_eq!(mcp.json_rpc_code(), crate::error::RPC_TOOL_ERROR);

        let exec = ToolFailure::new("exit 1").to_nova_core_error("Bash");
        assert_eq!(exec.json_rpc_code(), crate::error::RPC_TOOL_ERROR);
    }
}

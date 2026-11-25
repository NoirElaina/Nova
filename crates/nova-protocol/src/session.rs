use ts_rs::TS;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol.ts")]
pub enum ProjectKind {
    Local,
    Ssh,
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol.ts")]
pub struct ProjectMeta {
    // 项目唯一 ID。
    pub id: String,
    // 项目展示名称。
    pub name: String,
    // 项目类型（local / ssh）。
    pub kind: ProjectKind,
    // 工作区目录路径（本地绝对路径或远端 POSIX 路径）。
    pub path: String,
    // 关联的 SSH 主机 ID（仅 ssh 项目非空）。
    pub ssh_host_id: Option<String>,
    // 置顶时间（unix 秒），为空表示未置顶。
    #[ts(type = "number | null")]
    pub pinned_at: Option<i64>,
    // 创建时间（unix 秒）。
    #[ts(type = "number")]
    pub created_at: i64,
    // 最近更新时间（unix 秒）。
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol.ts")]
pub struct ConversationMeta {
    // 会话唯一 ID。
    pub id: String,
    // 会话标题。
    pub title: String,
    // 最近更新时间（unix 秒）。
    #[ts(type = "number")]
    pub updated_at: i64,
    // 置顶时间（unix 秒），为空表示未置顶。
    #[ts(type = "number | null")]
    pub pinned_at: Option<i64>,
    // 该会话绑定的项目工作区目录绝对路径，为空表示用内置默认工作区。
    pub workspace_path: Option<String>,
    // 该会话所属项目分组 ID（为空表示无项目/默认独立工作区会话）。
    #[serde(default)]
    pub project_id: Option<String>,
    // 该会话挂载的智能体套件 id，为空表示默认 Nova。
    pub active_agent_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol.ts")]
pub struct HistoryAttachment {
    // 附件显示名称。
    pub source_name: String,
    // 可选 mime 类型。
    pub mime_type: Option<String>,
    // 可选文件大小（字节）。
    #[ts(type = "number | null")]
    pub size: Option<u64>,
    // 附件类型（document/image）。
    pub kind: Option<String>,
    // 图片媒体类型（仅 image 附件）。
    pub media_type: Option<String>,
    // 图片 base64 数据（仅 image 附件）。
    pub data: Option<String>,
    // 文本内容（可选，如纯文本或解析文本）。
    pub content: Option<String>,
    // 会话文件相对路径（可选）。
    pub session_file_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol.ts")]
pub struct HistoryMessage {
    // 事件日志中的 seq（稳定唯一，前端作消息键使用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(as = "Option<f64>")]
    pub id: Option<i64>,
    // 消息角色（user/assistant）。
    pub role: String,
    // 消息文本内容。
    pub content: String,
    // 可选思考内容。
    pub reasoning: Option<String>,
    // 可选附件列表。
    pub attachments: Option<Vec<HistoryAttachment>>,
    // 可选 token 使用量。
    #[ts(type = "number | null")]
    pub token_usage: Option<i64>,
    // 可选成本结构（JSON）。
    pub cost: Option<Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol.ts")]
pub struct HistoryToolExecution {
    // 工具调用唯一 ID（会话内唯一）。
    pub id: String,
    // 所属对话回合 ID（可能为空）。
    pub turn_id: Option<String>,
    // 工具名称。
    pub tool_name: String,
    // 工具输入参数（JSON 文本或纯文本）。
    pub input: String,
    // 工具执行结果。
    pub result: String,
    // 执行状态（running/completed/error/cancelled）。
    pub status: String,
    // 开始时间（unix 毫秒）。
    #[ts(type = "number")]
    pub started_at: i64,
    // 结束时间（unix 毫秒，可选）。
    #[ts(type = "number | null")]
    pub finished_at: Option<i64>,
}

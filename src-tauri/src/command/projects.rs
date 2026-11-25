//! 项目分组管理 IPC（转发至 nova daemon）。

pub use nova_protocol::session::{ProjectKind, ProjectMeta};

#[tauri::command]
pub async fn list_projects() -> Result<Vec<ProjectMeta>, String> {
    crate::daemon::invoke("list_projects", serde_json::json!({}))
        .await
        .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn create_project(
    name: Option<String>,
    kind: ProjectKind,
    path: String,
    ssh_host_id: Option<String>,
) -> Result<ProjectMeta, String> {
    crate::daemon::invoke(
        "create_project",
        serde_json::json!({
            "name": name,
            "kind": kind,
            "path": path,
            "sshHostId": ssh_host_id,
        }),
    )
    .await
    .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn update_project(
    project_id: String,
    name: Option<String>,
    pinned: Option<bool>,
) -> Result<ProjectMeta, String> {
    crate::daemon::invoke(
        "update_project",
        serde_json::json!({
            "projectId": project_id,
            "name": name,
            "pinned": pinned,
        }),
    )
    .await
    .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn delete_project(
    project_id: String,
    delete_conversations: bool,
) -> Result<(), String> {
    crate::daemon::invoke(
        "delete_project",
        serde_json::json!({
            "projectId": project_id,
            "deleteConversations": delete_conversations,
        }),
    )
    .await
    .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
}

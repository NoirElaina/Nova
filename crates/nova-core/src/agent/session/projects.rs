use std::collections::HashMap;
use std::path::{Path, PathBuf};
use sqlx::{Row, SqliteExecutor, SqlitePool};
use uuid::Uuid;

use crate::agent::session::history::get_pool_with_schema;
use crate::agent::session::types::{ProjectKind, ProjectMeta};
use crate::core::Core;

pub(crate) fn project_kind_as_str(kind: ProjectKind) -> &'static str {
    match kind {
        ProjectKind::Local => "local",
        ProjectKind::Ssh => "ssh",
    }
}

pub(crate) fn parse_project_kind(raw: &str) -> ProjectKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ssh" => ProjectKind::Ssh,
        _ => ProjectKind::Local,
    }
}

pub(crate) fn derive_project_name_from_path(path: &str) -> String {
    let trimmed = trim_trailing_separators(path.trim());
    let candidate = trimmed
        .rsplit(['/', '\\'])
        .find(|part| !part.trim().is_empty())
        .map(str::trim)
        .filter(|part| !part.is_empty());

    match candidate {
        Some(name) => name.to_string(),
        None => "Project".to_string(),
    }
}

fn trim_trailing_separators(path: &str) -> &str {
    // 保留根路径 `/` 与 Windows 盘符根 `C:\` / `C:/`
    if path == "/" || (path.len() == 3 && path.as_bytes()[1] == b':') {
        return path;
    }
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() && path.starts_with('/') {
        "/"
    } else if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        // 如 `C:\` 被去除了末尾斜杠，尽量保留原始前缀语义
        &path[..3.min(path.len())]
    } else {
        trimmed
    }
}

pub(crate) fn normalize_local_path_for_matching(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let display = if Path::new(trimmed).exists() {
        PathBuf::from(trimmed)
            .canonicalize()
            .map(|p| crate::services::workspace::display_path_string(&p))
            .unwrap_or_else(|_| crate::services::workspace::display_path_text(trimmed))
    } else {
        crate::services::workspace::display_path_text(trimmed)
    };
    trim_trailing_separators(display.trim()).to_string()
}

pub(crate) fn path_comparison_key(path: &str) -> String {
    let normalized = normalize_local_path_for_matching(path).replace('\\', "/");
    let trimmed = trim_trailing_separators(&normalized);
    #[cfg(target_os = "windows")]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        trimmed.to_string()
    }
}

pub(crate) fn is_default_isolated_workspace(raw: &str, default_workspace_root: Option<&Path>) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some(base) = default_workspace_root else {
        return false;
    };

    let target_key = path_comparison_key(trimmed);
    if target_key.is_empty() {
        return true;
    }

    let base_raw_key = {
        let s = crate::services::workspace::display_path_string(base).replace('\\', "/");
        let t = trim_trailing_separators(&s);
        #[cfg(target_os = "windows")]
        {
            t.to_ascii_lowercase()
        }
        #[cfg(not(target_os = "windows"))]
        {
            t.to_string()
        }
    };
    let base_canon_key = path_comparison_key(&base.to_string_lossy());

    [base_raw_key, base_canon_key].into_iter().any(|base_key| {
        if base_key.is_empty() {
            return false;
        }
        if target_key == base_key {
            return true;
        }
        let prefix = format!("{}/", base_key.trim_end_matches('/'));
        target_key.starts_with(&prefix)
    })
}

fn canonicalize_existing_local_dir(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("项目目录不能为空".to_string());
    }
    let canonical = PathBuf::from(trimmed)
        .canonicalize()
        .map_err(|e| format!("无法解析项目目录 '{}': {}", trimmed, e))?;
    if !canonical.is_dir() {
        return Err(format!("项目路径必须是有效文件夹: {}", trimmed));
    }
    Ok(trim_trailing_separators(&crate::services::workspace::display_path_string(&canonical)).to_string())
}

fn row_to_project_meta(row: &sqlx::sqlite::SqliteRow) -> ProjectMeta {
    ProjectMeta {
        id: row.get::<String, _>("id"),
        name: row.get::<String, _>("name"),
        kind: parse_project_kind(&row.get::<String, _>("kind")),
        path: row.get::<String, _>("path"),
        ssh_host_id: row
            .get::<Option<String>, _>("ssh_host_id")
            .filter(|v| !v.trim().is_empty()),
        pinned_at: row.get::<Option<i64>, _>("pinned_at"),
        created_at: row.get::<i64, _>("created_at"),
        updated_at: row.get::<i64, _>("updated_at"),
    }
}

/// 迁移阶段辅助：为历史 `conversations.workspace_path` 回填 `projects` 并绑定 `project_id`。
pub(crate) async fn backfill_projects_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    default_workspace_root: Option<&Path>,
) -> Result<(), String> {
    let existing_rows = sqlx::query("SELECT id, path FROM projects WHERE kind = 'local'")
        .fetch_all(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;

    let mut by_key: HashMap<String, String> = HashMap::new();
    for row in existing_rows {
        let id: String = row.get("id");
        let path: String = row.get("path");
        by_key.insert(path_comparison_key(&path), id);
    }

    let conv_rows = sqlx::query(
        "SELECT id, workspace_path, created_at, updated_at
         FROM conversations
         WHERE project_id IS NULL AND workspace_path IS NOT NULL",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;

    for row in conv_rows {
        let conv_id: String = row.get("id");
        let raw_ws: String = row.get("workspace_path");
        if is_default_isolated_workspace(&raw_ws, default_workspace_root) {
            continue;
        }

        let normalized = normalize_local_path_for_matching(&raw_ws);
        if normalized.is_empty() {
            continue;
        }
        let key = path_comparison_key(&normalized);
        let created_at: i64 = row.get("created_at");
        let updated_at: i64 = row.get("updated_at");

        let project_id = if let Some(existing_id) = by_key.get(&key) {
            sqlx::query(
                "UPDATE projects
                 SET updated_at = MAX(updated_at, ?), created_at = MIN(created_at, ?)
                 WHERE id = ?",
            )
            .bind(updated_at)
            .bind(created_at)
            .bind(existing_id)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
            existing_id.clone()
        } else {
            let new_id = Uuid::new_v4().to_string();
            let name = derive_project_name_from_path(&normalized);
            sqlx::query(
                "INSERT INTO projects (id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at)
                 VALUES (?, ?, 'local', ?, NULL, NULL, ?, ?)",
            )
            .bind(&new_id)
            .bind(&name)
            .bind(&normalized)
            .bind(created_at)
            .bind(updated_at)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
            by_key.insert(key, new_id.clone());
            new_id
        };

        sqlx::query("UPDATE conversations SET project_id = ? WHERE id = ?")
            .bind(&project_id)
            .bind(&conv_id)
            .execute(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// 根据非默认本地工作区路径查找或自动创建对应项目，返回 `project_id`。
pub(crate) async fn ensure_local_project_for_path(
    pool: &SqlitePool,
    ws_path: &str,
    now: i64,
) -> Result<String, String> {
    let normalized = normalize_local_path_for_matching(ws_path);
    let target_key = path_comparison_key(&normalized);

    let rows = sqlx::query("SELECT id, path FROM projects WHERE kind = 'local'")
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;

    for row in rows {
        let id: String = row.get("id");
        let path: String = row.get("path");
        if path_comparison_key(&path) == target_key {
            sqlx::query("UPDATE projects SET updated_at = MAX(updated_at, ?) WHERE id = ?")
                .bind(now)
                .bind(&id)
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(id);
        }
    }

    let id = Uuid::new_v4().to_string();
    let name = derive_project_name_from_path(&normalized);
    sqlx::query(
        "INSERT INTO projects (id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at)
         VALUES (?, ?, 'local', ?, NULL, NULL, ?, ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&normalized)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(id)
}

async fn link_unassigned_conversations<'e, E>(
    executor: &mut E,
    project_id: &str,
    target_key: &str,
) -> Result<(), String>
where
    for<'a> &'a mut E: SqliteExecutor<'a>,
{
    let rows = sqlx::query(
        "SELECT id, workspace_path FROM conversations
         WHERE project_id IS NULL AND workspace_path IS NOT NULL",
    )
    .fetch_all(&mut *executor)
    .await
    .map_err(|e| e.to_string())?;

    for row in rows {
        let conv_id: String = row.get("id");
        let ws_path: String = row.get("workspace_path");
        if path_comparison_key(&ws_path) == target_key {
            sqlx::query("UPDATE conversations SET project_id = ? WHERE id = ?")
                .bind(project_id)
                .bind(&conv_id)
                .execute(&mut *executor)
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub async fn list_projects(core: &Core) -> Result<Vec<ProjectMeta>, String> {
    let pool = get_pool_with_schema(core).await?;
    let rows = sqlx::query(
        r#"
        SELECT id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at
        FROM projects
        ORDER BY
            CASE WHEN pinned_at IS NULL THEN 1 ELSE 0 END ASC,
            pinned_at DESC,
            updated_at DESC,
            created_at DESC
        "#,
    )
    .fetch_all(&pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.iter().map(row_to_project_meta).collect())
}

pub async fn create_project(
    core: &Core,
    name: Option<String>,
    kind: ProjectKind,
    path: String,
    ssh_host_id: Option<String>,
) -> Result<ProjectMeta, String> {
    let pool = get_pool_with_schema(core).await?;
    let now = chrono::Utc::now().timestamp();

    let (normalized_path, normalized_ssh_host) = match kind {
        ProjectKind::Local => (canonicalize_existing_local_dir(&path)?, None),
        ProjectKind::Ssh => {
            let trimmed_path = trim_trailing_separators(path.trim()).to_string();
            if trimmed_path.is_empty() {
                return Err("远端项目路径不能为空".to_string());
            }
            let host = ssh_host_id
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| "SSH 项目必须指定 sshHostId".to_string())?;
            (trimmed_path, Some(host))
        }
    };

    let custom_name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let target_key = path_comparison_key(&normalized_path);
    let kind_str = project_kind_as_str(kind);

    let existing_rows = sqlx::query(
        "SELECT id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at
         FROM projects WHERE kind = ?",
    )
    .bind(kind_str)
    .fetch_all(&pool)
    .await
    .map_err(|e| e.to_string())?;

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;

    for row in existing_rows {
        let existing = row_to_project_meta(&row);
        let same_host = existing.ssh_host_id == normalized_ssh_host;
        let same_path = match kind {
            ProjectKind::Local => path_comparison_key(&existing.path) == target_key,
            ProjectKind::Ssh => existing.path == normalized_path,
        };
        if same_host && same_path {
            let next_name = custom_name.clone().unwrap_or_else(|| existing.name.clone());
            sqlx::query("UPDATE projects SET name = ?, updated_at = ? WHERE id = ?")
                .bind(&next_name)
                .bind(now)
                .bind(&existing.id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            if kind == ProjectKind::Local {
                link_unassigned_conversations(&mut *tx, &existing.id, &target_key).await?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
            return Ok(ProjectMeta {
                name: next_name,
                updated_at: now,
                ..existing
            });
        }
    }

    let id = Uuid::new_v4().to_string();
    let final_name = custom_name.unwrap_or_else(|| derive_project_name_from_path(&normalized_path));
    sqlx::query(
        "INSERT INTO projects (id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(&id)
    .bind(&final_name)
    .bind(kind_str)
    .bind(&normalized_path)
    .bind(&normalized_ssh_host)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if kind == ProjectKind::Local {
        link_unassigned_conversations(&mut *tx, &id, &target_key).await?;
    }

    tx.commit().await.map_err(|e| e.to_string())?;

    Ok(ProjectMeta {
        id,
        name: final_name,
        kind,
        path: normalized_path,
        ssh_host_id: normalized_ssh_host,
        pinned_at: None,
        created_at: now,
        updated_at: now,
    })
}

pub async fn update_project(
    core: &Core,
    project_id: &str,
    name: Option<String>,
    pinned: Option<bool>,
) -> Result<ProjectMeta, String> {
    let pool = get_pool_with_schema(core).await?;
    let id = project_id.trim();
    if id.is_empty() {
        return Err("project_id is required".to_string());
    }

    let existing_row = sqlx::query(
        "SELECT id, name, kind, path, ssh_host_id, pinned_at, created_at, updated_at
         FROM projects WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&pool)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "project not found".to_string())?;

    let mut project = row_to_project_meta(&existing_row);
    let now = chrono::Utc::now().timestamp();

    if let Some(new_name) = name {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("项目名称不能为空".to_string());
        }
        project.name = trimmed.to_string();
    }

    if let Some(pin) = pinned {
        project.pinned_at = pin.then_some(now);
    }

    project.updated_at = now;

    sqlx::query("UPDATE projects SET name = ?, pinned_at = ?, updated_at = ? WHERE id = ?")
        .bind(&project.name)
        .bind(project.pinned_at)
        .bind(project.updated_at)
        .bind(id)
        .execute(&pool)
        .await
        .map_err(|e| e.to_string())?;

    Ok(project)
}

pub(crate) async fn collect_project_conversation_ids(
    core: &Core,
    project_id: &str,
) -> Result<Vec<String>, String> {
    let pool = get_pool_with_schema(core).await?;
    let id = project_id.trim();
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await
        .map_err(|e| e.to_string())?;
    if exists.is_none() {
        return Err("project not found".to_string());
    }

    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM conversations WHERE project_id = ?")
            .bind(id)
            .fetch_all(&pool)
            .await
            .map_err(|e| e.to_string())?;
    Ok(ids)
}

pub(crate) async fn delete_project_row(core: &Core, project_id: &str) -> Result<(), String> {
    let pool = get_pool_with_schema(core).await?;
    let result = sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(project_id.trim())
        .execute(&pool)
        .await
        .map_err(|e| e.to_string())?;
    if result.rows_affected() == 0 {
        return Err("project not found".to_string());
    }
    Ok(())
}

pub(crate) async fn unbind_and_delete_project(core: &Core, project_id: &str) -> Result<(), String> {
    let pool = get_pool_with_schema(core).await?;
    let id = project_id.trim();
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;

    sqlx::query("UPDATE conversations SET project_id = NULL WHERE project_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    let result = sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    if result.rows_affected() == 0 {
        return Err("project not found".to_string());
    }

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::session::history::{
        close_history_pool, create_conversation, history_pool, list_conversations,
    };
    use crate::agent::session::types::ConversationMeta;
    use crate::config::CoreConfig;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    #[tokio::test]
    async fn migrates_v2_db_to_v3_and_backfills_external_projects() {
        let data_dir = tempfile::tempdir().expect("data tempdir");
        let ext_proj_dir = tempfile::tempdir().expect("external project tempdir");
        let db_path = data_dir.path().join("history.db");

        // 构造一个带外部目录与默认隔离工作区的 v2 库
        let url = format!("sqlite:{}?mode=rwc", db_path.display());
        let opts = SqliteConnectOptions::from_str(&url)
            .expect("opts")
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .expect("v2 pool");

        sqlx::query(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL);
             CREATE TABLE conversations (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 pinned_at INTEGER,
                 workspace_path TEXT,
                 active_agent_id TEXT
             );
             CREATE TABLE session_events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 conversation_id TEXT NOT NULL,
                 turn_id TEXT,
                 seq INTEGER NOT NULL,
                 event_type TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 trace_id TEXT,
                 UNIQUE (conversation_id, seq)
             );
             CREATE TABLE token_usage_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 conversation_id TEXT,
                 model TEXT NOT NULL,
                 provider TEXT,
                 input_tokens INTEGER NOT NULL DEFAULT 0,
                 output_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                 total_tokens INTEGER NOT NULL DEFAULT 0,
                 cost_usd TEXT,
                 source TEXT,
                 created_at INTEGER NOT NULL
             );
             PRAGMA user_version = 2;",
        )
        .execute(&pool)
        .await
        .expect("init v2 schema");

        let isolated_ws = data_dir.path().join("workspace").join("conv-iso");
        std::fs::create_dir_all(&isolated_ws).expect("create isolated ws");

        sqlx::query(
            "INSERT INTO conversations (id, title, created_at, updated_at, workspace_path) VALUES
             ('conv-null', 'Null WS', 100, 100, NULL),
             ('conv-iso', 'Isolated WS', 110, 110, ?),
             ('conv-ext-1', 'Ext 1', 120, 150, ?),
             ('conv-ext-2', 'Ext 2', 130, 160, ?)",
        )
        .bind(isolated_ws.to_string_lossy().to_string())
        .bind(ext_proj_dir.path().to_string_lossy().to_string())
        .bind(ext_proj_dir.path().to_string_lossy().to_string())
        .execute(&pool)
        .await
        .expect("insert v2 conversations");
        pool.close().await;

        let core = Core::new(CoreConfig::new(data_dir.path().to_path_buf()), 32);
        let projects = list_projects(&core).await.expect("list projects");
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].kind, ProjectKind::Local);

        let convs = list_conversations(&core).await.expect("list convs");
        let by_id: HashMap<String, ConversationMeta> =
            convs.into_iter().map(|c| (c.id.clone(), c)).collect();

        assert_eq!(by_id["conv-null"].project_id, None);
        assert_eq!(by_id["conv-iso"].project_id, None);
        assert_eq!(by_id["conv-ext-1"].project_id.as_deref(), Some(projects[0].id.as_str()));
        assert_eq!(by_id["conv-ext-2"].project_id.as_deref(), Some(projects[0].id.as_str()));

        let migrated_pool = history_pool(&core).await.expect("migrated pool");
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&migrated_pool)
            .await
            .expect("user_version");
        assert_eq!(version, crate::agent::session::history::LATEST_SCHEMA_VERSION);
        close_history_pool(&core).await;
    }

    #[tokio::test]
    async fn project_crud_auto_links_and_delete_modes_work() {
        let data_dir = tempfile::tempdir().expect("data tempdir");
        let proj_dir = tempfile::tempdir().expect("proj tempdir");
        let core = Core::new(CoreConfig::new(data_dir.path().to_path_buf()), 32);

        // 1. 先创建空项目（不挂会话）
        let project = create_project(
            &core,
            Some("MyNova".to_string()),
            ProjectKind::Local,
            proj_dir.path().to_string_lossy().to_string(),
            None,
        )
        .await
        .expect("create project");
        assert_eq!(project.name, "MyNova");

        // 2. 在该项目目录下创建会话，自动绑定 project_id 且不覆盖自定义名称
        let conv1 = create_conversation(
            &core,
            Some("Task 1".to_string()),
            Some(proj_dir.path().to_string_lossy().to_string()),
        )
        .await
        .expect("create conv1");
        assert_eq!(conv1.project_id.as_deref(), Some(project.id.as_str()));

        let default_conv = create_conversation(&core, Some("Scratch".to_string()), None)
            .await
            .expect("create default conv");
        assert_eq!(default_conv.project_id, None);

        // 3. 重命名项目
        let renamed = update_project(&core, &project.id, Some("RenamedNova".to_string()), Some(true))
            .await
            .expect("rename project");
        assert_eq!(renamed.name, "RenamedNova");
        assert!(renamed.pinned_at.is_some());

        // 4. 仅移除项目分组（保留会话）
        crate::api::projects::delete_project(&core, project.id.clone(), false)
            .await
            .expect("delete project group only");
        assert!(list_projects(&core).await.expect("list").is_empty());
        let convs_after_group_delete = list_conversations(&core).await.expect("list convs");
        assert_eq!(convs_after_group_delete.len(), 2);
        assert!(convs_after_group_delete.iter().all(|c| c.project_id.is_none()));

        // 5. 重新添加该项目应自动关联回原来的未分组会话，再验证连带删除
        let recreated = create_project(
            &core,
            None,
            ProjectKind::Local,
            proj_dir.path().to_string_lossy().to_string(),
            None,
        )
        .await
        .expect("recreate project");
        let convs_relinked = list_conversations(&core).await.expect("list relinked");
        let relinked_task1 = convs_relinked.iter().find(|c| c.id == conv1.id).expect("conv1");
        assert_eq!(relinked_task1.project_id.as_deref(), Some(recreated.id.as_str()));

        crate::api::projects::delete_project(&core, recreated.id, true)
            .await
            .expect("delete project with conversations");
        let remaining = list_conversations(&core).await.expect("list remaining");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, default_conv.id);

        close_history_pool(&core).await;
    }
}


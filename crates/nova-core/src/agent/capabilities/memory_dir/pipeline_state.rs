//! SQLite 记忆流水线状态持久化与并发锁协调器。
//!
//! 管理 `stage1_outputs`、`memory_jobs`（并发提取租约、每日整理单飞锁、24 小时冷却与心跳续租）
//! 以及 `consolidation_progress` 完成水位。

use std::collections::HashSet;
use std::path::Path;

use sqlx::{Row, SqlitePool};
use uuid::Uuid;

pub const JOB_KIND_MEMORY_STAGE1: &str = "memory_stage1_global";
pub const JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL: &str = "memory_consolidate_global";
pub const GLOBAL_CONSOLIDATE_KEY: &str = "global";

pub const STAGE1_CONCURRENCY_LIMIT: usize = 8;
pub const STAGE1_THREAD_SCAN_LIMIT: i64 = 5_000;
pub const STAGE1_MAX_AGE_SECONDS: i64 = 30 * 24 * 60 * 60;
pub const STAGE1_JOB_LEASE_SECONDS: i64 = 3_600;
pub const STAGE1_JOB_RETRY_DELAY_SECONDS: i64 = 3_600;
pub const STAGE1_DEFAULT_RETRIES: i64 = 3;

pub const PHASE2_MAX_RAW_MEMORIES: i64 = 200;
/// 阶段二全局整理冷却期：24 小时（一天一次；无新增内容时会直接跳过不消耗 Token）。
pub const PHASE2_SUCCESS_COOLDOWN_SECONDS: i64 = 24 * 60 * 60;
pub const PHASE2_JOB_LEASE_SECONDS: i64 = 3_600;
pub const PHASE2_JOB_RETRY_DELAY_SECONDS: i64 = 1_800;
pub const PHASE2_JOB_HEARTBEAT_SECONDS: u64 = 90;

#[derive(Debug, Clone)]
pub struct ClaimedStage1Job {
    pub conversation_id: String,
    pub workspace_path: Option<String>,
    pub source_updated_at: i64,
    pub ownership_token: String,
}

#[derive(Debug, Clone)]
pub struct Stage1OutputRow {
    pub conversation_id: String,
    pub source_updated_at: i64,
    pub raw_memory: String,
    pub rollout_summary: String,
    pub rollout_slug: Option<String>,
    pub generated_at: i64,
    pub selected_for_phase2: bool,
    pub usage_count: i64,
    pub last_usage: Option<i64>,
}

#[derive(Debug, Clone)]
pub enum GlobalConsolidationClaim {
    Claimed {
        ownership_token: String,
        dirty_watermark: i64,
        last_completed_watermark: i64,
    },
    AlreadyRunning,
    Cooldown {
        remaining_secs: u64,
    },
    UpToDate,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryDbStats {
    pub completed_count: u32,
    pub pending_count: u32,
    pub running_count: u32,
    pub error_count: u32,
    pub phase2_running: bool,
    pub last_consolidation_at: Option<i64>,
    pub last_consolidation_error: Option<String>,
    pub last_completed_watermark: Option<i64>,
    pub cooldown_remaining_secs: u64,
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 扫描需要执行 Stage 1 提取的历史会话，并为可用批次原子写入租约锁。
pub async fn claim_stage1_jobs_for_startup(
    pool: &SqlitePool,
    scan_limit: i64,
    skip_conversation_ids: &HashSet<String>,
    max_claim: usize,
) -> Result<Vec<ClaimedStage1Job>, String> {
    if max_claim == 0 {
        return Ok(Vec::new());
    }
    let now = now_secs();
    let cutoff = now.saturating_sub(STAGE1_MAX_AGE_SECONDS);
    let lease_until = now.saturating_add(STAGE1_JOB_LEASE_SECONDS);
    let effective_scan_limit = scan_limit.clamp(1, STAGE1_THREAD_SCAN_LIMIT);

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let rows = sqlx::query(
        r#"
        SELECT
            c.id AS conversation_id,
            c.workspace_path AS workspace_path,
            c.updated_at AS source_updated_at,
            so.source_updated_at AS existing_output_updated_at,
            mj.status AS job_status,
            mj.lease_until AS job_lease_until,
            mj.retry_at AS job_retry_at,
            mj.last_success_watermark AS job_last_success_watermark
        FROM conversations c
        LEFT JOIN stage1_outputs so
            ON so.conversation_id = c.id
        LEFT JOIN memory_jobs mj
            ON mj.kind = ? AND mj.job_key = c.id
        WHERE COALESCE(c.memory_mode, 'enabled') = 'enabled'
          AND c.updated_at >= ?
          AND c.updated_at <= ?
          AND EXISTS (
              SELECT 1 FROM session_events se
              WHERE se.conversation_id = c.id
                AND se.event_type IN ('user_message', 'assistant_message')
          )
        ORDER BY c.updated_at DESC, c.id DESC
        LIMIT ?
        "#,
    )
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(cutoff)
    .bind(now)
    .bind(effective_scan_limit)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let worker_id = format!("nova-pid-{}", std::process::id());
    let mut claimed = Vec::new();

    for row in rows {
        if claimed.len() >= max_claim {
            break;
        }
        let conv_id: String = row.get("conversation_id");
        if skip_conversation_ids.contains(&conv_id) {
            continue;
        }
        let source_updated_at: i64 = row.get("source_updated_at");
        let existing_out: Option<i64> = row.get("existing_output_updated_at");
        let last_success_wm: Option<i64> = row.get("job_last_success_watermark");
        let known_wm = existing_out.into_iter().chain(last_success_wm).max();
        if known_wm.is_some_and(|wm| source_updated_at <= wm) {
            continue;
        }

        let job_status: Option<String> = row.get("job_status");
        let job_lease_until: Option<i64> = row.get("job_lease_until");
        let job_retry_at: Option<i64> = row.get("job_retry_at");
        if job_status.as_deref() == Some("running")
            && job_lease_until.is_some_and(|until| until > now)
        {
            continue;
        }
        if job_status.as_deref() == Some("error")
            && job_retry_at.is_some_and(|retry| retry > now)
        {
            continue;
        }

        let token = Uuid::new_v4().to_string();
        let workspace_path: Option<String> = row.get("workspace_path");
        sqlx::query(
            r#"
            INSERT INTO memory_jobs (
                kind, job_key, status, worker_id, ownership_token,
                started_at, lease_until, retry_at, retry_remaining, last_watermark
            ) VALUES (?, ?, 'running', ?, ?, ?, ?, NULL, ?, ?)
            ON CONFLICT(kind, job_key) DO UPDATE SET
                status = 'running',
                worker_id = excluded.worker_id,
                ownership_token = excluded.ownership_token,
                started_at = excluded.started_at,
                lease_until = excluded.lease_until,
                retry_at = NULL,
                last_watermark = excluded.last_watermark
            "#,
        )
        .bind(JOB_KIND_MEMORY_STAGE1)
        .bind(&conv_id)
        .bind(&worker_id)
        .bind(&token)
        .bind(now)
        .bind(lease_until)
        .bind(STAGE1_DEFAULT_RETRIES)
        .bind(source_updated_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        claimed.push(ClaimedStage1Job {
            conversation_id: conv_id,
            workspace_path,
            source_updated_at,
            ownership_token: token,
        });
    }

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(claimed)
}

pub async fn mark_stage1_job_succeeded(
    pool: &SqlitePool,
    conversation_id: &str,
    ownership_token: &str,
    source_updated_at: i64,
    raw_memory: &str,
    rollout_summary: &str,
    rollout_slug: Option<&str>,
) -> Result<(), String> {
    let now = now_secs();
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;

    let updated = sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'done',
            lease_until = NULL,
            retry_at = NULL,
            last_error = NULL,
            last_watermark = ?,
            last_success_watermark = ?
        WHERE kind = ? AND job_key = ? AND ownership_token = ?
        "#,
    )
    .bind(source_updated_at)
    .bind(source_updated_at)
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(conversation_id)
    .bind(ownership_token)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if updated.rows_affected() == 0 {
        tx.rollback().await.map_err(|e| e.to_string())?;
        return Err("stage1 job ownership lost".to_string());
    }

    sqlx::query(
        r#"
        INSERT INTO stage1_outputs (
            conversation_id, source_updated_at, raw_memory, rollout_summary,
            rollout_slug, generated_at, selected_for_phase2,
            selected_for_phase2_source_updated_at, last_usage, usage_count
        ) VALUES (?, ?, ?, ?, ?, ?, 0, NULL, NULL, NULL)
        ON CONFLICT(conversation_id) DO UPDATE SET
            source_updated_at = excluded.source_updated_at,
            raw_memory = excluded.raw_memory,
            rollout_summary = excluded.rollout_summary,
            rollout_slug = excluded.rollout_slug,
            generated_at = excluded.generated_at,
            selected_for_phase2 = 0
        "#,
    )
    .bind(conversation_id)
    .bind(source_updated_at)
    .bind(raw_memory)
    .bind(rollout_summary)
    .bind(rollout_slug)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    // 标脏全局 Phase 2 水位。
    bump_global_dirty_watermark_tx(&mut tx, source_updated_at).await?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn mark_stage1_job_skipped_empty(
    pool: &SqlitePool,
    conversation_id: &str,
    ownership_token: &str,
    source_updated_at: i64,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'done',
            lease_until = NULL,
            retry_at = NULL,
            last_error = NULL,
            last_watermark = ?,
            last_success_watermark = ?
        WHERE kind = ? AND job_key = ? AND ownership_token = ?
        "#,
    )
    .bind(source_updated_at)
    .bind(source_updated_at)
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(conversation_id)
    .bind(ownership_token)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query("DELETE FROM stage1_outputs WHERE conversation_id = ?")
        .bind(conversation_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn mark_stage1_job_failed(
    pool: &SqlitePool,
    conversation_id: &str,
    ownership_token: &str,
    error_message: &str,
) -> Result<(), String> {
    let now = now_secs();
    let retry_at = now.saturating_add(STAGE1_JOB_RETRY_DELAY_SECONDS);
    sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'error',
            lease_until = NULL,
            retry_at = ?,
            retry_remaining = MAX(retry_remaining - 1, 0),
            last_error = ?
        WHERE kind = ? AND job_key = ? AND ownership_token = ?
        "#,
    )
    .bind(retry_at)
    .bind(error_message)
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(conversation_id)
    .bind(ownership_token)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

async fn bump_global_dirty_watermark_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    watermark: i64,
) -> Result<(), String> {
    sqlx::query(
        r#"
        INSERT INTO memory_jobs (kind, job_key, status, retry_remaining, last_watermark)
        VALUES (?, ?, 'pending', 0, ?)
        ON CONFLICT(kind, job_key) DO UPDATE SET
            last_watermark = MAX(COALESCE(memory_jobs.last_watermark, 0), excluded.last_watermark)
        "#,
    )
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .bind(watermark)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn mark_global_consolidation_dirty(pool: &SqlitePool) -> Result<(), String> {
    let now = now_secs();
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    bump_global_dirty_watermark_tx(&mut tx, now).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// 尝试认领全局 Phase 2 整理单飞锁；检查运行租约、6 小时成功冷却期及脏水位。
pub async fn try_claim_global_consolidation(
    pool: &SqlitePool,
    memory_root: &Path,
    cooldown_secs: i64,
    force: bool,
    has_unconsolidated_notes_or_diff: bool,
) -> Result<GlobalConsolidationClaim, String> {
    let now = now_secs();
    let lease_until = now.saturating_add(PHASE2_JOB_LEASE_SECONDS);
    let root_key = memory_root.display().to_string();
    let worker_id = format!("nova-pid-{}", std::process::id());

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO memory_jobs (kind, job_key, status, retry_remaining, last_watermark)
        VALUES (?, ?, 'pending', 0, 0)
        "#,
    )
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let job_row = sqlx::query(
        r#"
        SELECT status, lease_until, started_at, last_watermark, last_success_watermark
        FROM memory_jobs
        WHERE kind = ? AND job_key = ?
        "#,
    )
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let status: String = job_row.get("status");
    let current_lease: Option<i64> = job_row.get("lease_until");
    let last_watermark: i64 = job_row
        .get::<Option<i64>, _>("last_watermark")
        .unwrap_or(0);
    let last_success_wm: i64 = job_row
        .get::<Option<i64>, _>("last_success_watermark")
        .unwrap_or(0);

    if status == "running" && current_lease.is_some_and(|until| until > now) {
        tx.rollback().await.map_err(|e| e.to_string())?;
        return Ok(GlobalConsolidationClaim::AlreadyRunning);
    }

    let progress_wm: i64 = sqlx::query_scalar(
        "SELECT last_completed_watermark FROM consolidation_progress WHERE memory_root = ?",
    )
    .bind(&root_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .unwrap_or(0);

    let max_stage1_gen: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(generated_at), 0) FROM stage1_outputs",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let has_unselected: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM stage1_outputs WHERE selected_for_phase2 = 0",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let dirty_wm = last_watermark.max(max_stage1_gen);
    let is_dirty = has_unconsolidated_notes_or_diff
        || has_unselected > 0
        || dirty_wm > progress_wm;

    if !force {
        if last_success_wm > 0 && cooldown_secs > 0 {
            let next_allowed = last_success_wm.saturating_add(cooldown_secs);
            if now < next_allowed {
                tx.rollback().await.map_err(|e| e.to_string())?;
                return Ok(GlobalConsolidationClaim::Cooldown {
                    remaining_secs: (next_allowed - now) as u64,
                });
            }
        }
        if !is_dirty {
            tx.rollback().await.map_err(|e| e.to_string())?;
            return Ok(GlobalConsolidationClaim::UpToDate);
        }
    }

    let token = Uuid::new_v4().to_string();
    sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'running',
            worker_id = ?,
            ownership_token = ?,
            started_at = ?,
            lease_until = ?,
            retry_at = NULL,
            last_error = NULL
        WHERE kind = ? AND job_key = ?
        "#,
    )
    .bind(&worker_id)
    .bind(&token)
    .bind(now)
    .bind(lease_until)
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(GlobalConsolidationClaim::Claimed {
        ownership_token: token,
        dirty_watermark: dirty_wm.max(now),
        last_completed_watermark: progress_wm,
    })
}

pub async fn heartbeat_global_consolidation(
    pool: &SqlitePool,
    ownership_token: &str,
    lease_secs: i64,
) -> Result<bool, String> {
    let now = now_secs();
    let res = sqlx::query(
        r#"
        UPDATE memory_jobs
        SET lease_until = ?
        WHERE kind = ? AND job_key = ? AND status = 'running' AND ownership_token = ?
        "#,
    )
    .bind(now.saturating_add(lease_secs))
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .bind(ownership_token)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(res.rows_affected() > 0)
}

pub async fn mark_global_consolidation_succeeded(
    pool: &SqlitePool,
    ownership_token: &str,
    memory_root: &Path,
    completion_watermark: i64,
    selected_conversation_ids: &[String],
) -> Result<(), String> {
    let now = now_secs();
    let root_key = memory_root.display().to_string();
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;

    sqlx::query("UPDATE stage1_outputs SET selected_for_phase2 = 0")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    for conv_id in selected_conversation_ids {
        sqlx::query(
            r#"
            UPDATE stage1_outputs
            SET selected_for_phase2 = 1,
                selected_for_phase2_source_updated_at = source_updated_at
            WHERE conversation_id = ?
            "#,
        )
        .bind(conv_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }

    sqlx::query(
        r#"
        INSERT INTO consolidation_progress (memory_root, last_completed_watermark)
        VALUES (?, ?)
        ON CONFLICT(memory_root) DO UPDATE SET
            last_completed_watermark = MAX(consolidation_progress.last_completed_watermark, excluded.last_completed_watermark)
        "#,
    )
    .bind(&root_key)
    .bind(completion_watermark)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'done',
            lease_until = NULL,
            retry_at = NULL,
            last_error = NULL,
            last_watermark = ?,
            last_success_watermark = ?
        WHERE kind = ? AND job_key = ? AND ownership_token = ?
        "#,
    )
    .bind(completion_watermark)
    .bind(now)
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .bind(ownership_token)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn mark_global_consolidation_failed(
    pool: &SqlitePool,
    ownership_token: &str,
    error_message: &str,
) -> Result<(), String> {
    let now = now_secs();
    sqlx::query(
        r#"
        UPDATE memory_jobs
        SET status = 'error',
            lease_until = NULL,
            retry_at = ?,
            last_error = ?
        WHERE kind = ? AND job_key = ? AND ownership_token = ?
        "#,
    )
    .bind(now.saturating_add(PHASE2_JOB_RETRY_DELAY_SECONDS))
    .bind(error_message)
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .bind(ownership_token)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 挑选最多 `limit` 条最值得进入 Phase 2 整理的 Stage 1 摘要（引用次数/近期热度优先）。
pub async fn select_phase2_candidates(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<Stage1OutputRow>, String> {
    // 清理已不存在对话的悬空条目（防止历史删会话后残留）。
    sqlx::query(
        "DELETE FROM stage1_outputs WHERE conversation_id NOT IN (SELECT id FROM conversations)",
    )
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    let rows = sqlx::query(
        r#"
        SELECT
            conversation_id,
            source_updated_at,
            raw_memory,
            rollout_summary,
            rollout_slug,
            generated_at,
            selected_for_phase2,
            usage_count,
            last_usage
        FROM stage1_outputs
        ORDER BY
            CASE WHEN usage_count IS NULL AND last_usage IS NULL THEN 0 ELSE 1 END DESC,
            COALESCE(usage_count, 0) DESC,
            COALESCE(last_usage, 0) DESC,
            source_updated_at DESC,
            conversation_id DESC
        LIMIT ?
        "#,
    )
    .bind(limit.clamp(1, PHASE2_MAX_RAW_MEMORIES))
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.into_iter().map(map_stage1_row).collect())
}

pub async fn list_stage1_outputs_for_overview(
    pool: &SqlitePool,
) -> Result<Vec<Stage1OutputRow>, String> {
    let rows = sqlx::query(
        r#"
        SELECT
            conversation_id,
            source_updated_at,
            raw_memory,
            rollout_summary,
            rollout_slug,
            generated_at,
            selected_for_phase2,
            usage_count,
            last_usage
        FROM stage1_outputs
        ORDER BY selected_for_phase2 DESC, COALESCE(usage_count, 0) DESC, generated_at DESC
        LIMIT 200
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.into_iter().map(map_stage1_row).collect())
}

fn map_stage1_row(row: sqlx::sqlite::SqliteRow) -> Stage1OutputRow {
    Stage1OutputRow {
        conversation_id: row.get("conversation_id"),
        source_updated_at: row.get("source_updated_at"),
        raw_memory: row.get("raw_memory"),
        rollout_summary: row.get("rollout_summary"),
        rollout_slug: row.get("rollout_slug"),
        generated_at: row.get("generated_at"),
        selected_for_phase2: row.get::<i64, _>("selected_for_phase2") != 0,
        usage_count: row.get::<Option<i64>, _>("usage_count").unwrap_or(0),
        last_usage: row.get("last_usage"),
    }
}

/// 根据引用中的 rollout IDs（完整 UUID 或前缀）递增 `usage_count` 并更新 `last_usage`。
pub async fn record_stage1_output_usage(
    pool: &SqlitePool,
    rollout_ids: &[String],
) -> Result<u32, String> {
    if rollout_ids.is_empty() {
        return Ok(0);
    }
    let now = now_secs();
    let mut updated_total = 0u32;

    for raw_id in rollout_ids {
        let trimmed = raw_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let exact = sqlx::query(
            r#"
            UPDATE stage1_outputs
            SET usage_count = COALESCE(usage_count, 0) + 1,
                last_usage = ?
            WHERE conversation_id = ?
            "#,
        )
        .bind(now)
        .bind(trimmed)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;

        if exact.rows_affected() > 0 {
            updated_total = updated_total.saturating_add(exact.rows_affected() as u32);
            continue;
        }

        if trimmed.len() >= 6 {
            let escaped = trimmed
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("{}%", escaped);
            let matches: Vec<String> = sqlx::query_scalar(
                "SELECT conversation_id FROM stage1_outputs WHERE conversation_id LIKE ? ESCAPE '\\' LIMIT 2",
            )
            .bind(&pattern)
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?;

            if matches.len() == 1 {
                let res = sqlx::query(
                    r#"
                    UPDATE stage1_outputs
                    SET usage_count = COALESCE(usage_count, 0) + 1,
                        last_usage = ?
                    WHERE conversation_id = ?
                    "#,
                )
                .bind(now)
                .bind(&matches[0])
                .execute(pool)
                .await
                .map_err(|e| e.to_string())?;
                updated_total = updated_total.saturating_add(res.rows_affected() as u32);
            }
        }
    }

    Ok(updated_total)
}

pub async fn get_memory_db_stats(
    pool: &SqlitePool,
    memory_root: &Path,
    cooldown_secs: i64,
) -> Result<MemoryDbStats, String> {
    let now = now_secs();
    let cutoff = now.saturating_sub(STAGE1_MAX_AGE_SECONDS);
    let root_key = memory_root.display().to_string();

    let completed_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stage1_outputs")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;

    let running_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM memory_jobs WHERE kind = ? AND status = 'running' AND lease_until > ?",
    )
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;

    let error_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM memory_jobs WHERE kind = ? AND status = 'error'",
    )
    .bind(JOB_KIND_MEMORY_STAGE1)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;

    let pending_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM conversations c
        LEFT JOIN stage1_outputs so ON so.conversation_id = c.id
        LEFT JOIN memory_jobs mj ON mj.kind = ? AND mj.job_key = c.id
        WHERE COALESCE(c.memory_mode, 'enabled') = 'enabled'
          AND c.updated_at >= ?
          AND EXISTS (
              SELECT 1 FROM session_events se
              WHERE se.conversation_id = c.id
                AND se.event_type IN ('user_message', 'assistant_message')
          )
          AND c.updated_at > COALESCE(so.source_updated_at, mj.last_success_watermark, -1)
        "#,
    )
    .bind(JOB_KIND_MEMORY_STAGE1)
    .bind(cutoff)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;

    let global_row = sqlx::query(
        r#"
        SELECT status, lease_until, last_success_watermark, last_error
        FROM memory_jobs
        WHERE kind = ? AND job_key = ?
        "#,
    )
    .bind(JOB_KIND_MEMORY_CONSOLIDATE_GLOBAL)
    .bind(GLOBAL_CONSOLIDATE_KEY)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;

    let (phase2_running, last_consolidation_at, last_consolidation_error, cooldown_remaining_secs) =
        match global_row {
            Some(r) => {
                let status: String = r.get("status");
                let lease_until: Option<i64> = r.get("lease_until");
                let last_ok: Option<i64> = r.get("last_success_watermark");
                let last_err: Option<String> = r.get("last_error");
                let running = status == "running" && lease_until.is_some_and(|u| u > now);
                let cooldown = last_ok
                    .filter(|t| *t > 0 && cooldown_secs > 0)
                    .map(|t| t.saturating_add(cooldown_secs).saturating_sub(now).max(0) as u64)
                    .unwrap_or(0);
                (running, last_ok.filter(|v| *v > 0), last_err, cooldown)
            }
            None => (false, None, None, 0),
        };

    let last_completed_watermark: Option<i64> = sqlx::query_scalar(
        "SELECT last_completed_watermark FROM consolidation_progress WHERE memory_root = ?",
    )
    .bind(&root_key)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(MemoryDbStats {
        completed_count: completed_count.max(0) as u32,
        pending_count: pending_count.max(0) as u32,
        running_count: running_count.max(0) as u32,
        error_count: error_count.max(0) as u32,
        phase2_running,
        last_consolidation_at,
        last_consolidation_error,
        last_completed_watermark,
        cooldown_remaining_secs,
    })
}

pub async fn clear_all_memory_db_state(pool: &SqlitePool, memory_root: &Path) -> Result<(), String> {
    let root_key = memory_root.display().to_string();
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM stage1_outputs")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM memory_jobs")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM consolidation_progress WHERE memory_root = ?")
        .bind(&root_key)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::session::history::{create_conversation, history_pool, close_history_pool};
    use crate::agent::session::{append_event, SessionEvent};
    use crate::config::CoreConfig;
    use crate::core::Core;
    use crate::provider::types::{Content, Message, Role};

    #[tokio::test]
    async fn stage1_claim_succeed_usage_and_phase2_claim_cycle() {
        let dir = tempfile::tempdir().expect("tempdir");
        let core = Core::new(CoreConfig::new(dir.path().to_path_buf()), 32);
        let pool = history_pool(&core).await.expect("pool");
        let conv = create_conversation(&core, Some("Test Chat".to_string()), None)
            .await
            .expect("create conv");

        append_event(
            &core,
            &conv.id,
            Some("turn-1"),
            &SessionEvent::UserMessage {
                message: Message {
                    role: Role::User,
                    content: Content::Text("Always reply in Chinese".to_string()),
                },
                attachments: None,
            },
        )
        .await
        .expect("append event");

        let claimed = claim_stage1_jobs_for_startup(&pool, 100, &HashSet::new(), 8)
            .await
            .expect("claim");
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].conversation_id, conv.id);

        mark_stage1_job_succeeded(
            &pool,
            &conv.id,
            &claimed[0].ownership_token,
            claimed[0].source_updated_at,
            "",
            "User prefers Chinese responses.",
            Some("chinese-preference"),
        )
        .await
        .expect("mark succeeded");

        let prefix = &conv.id[..8];
        let hits = record_stage1_output_usage(&pool, &[prefix.to_string()])
            .await
            .expect("record usage");
        assert_eq!(hits, 1);

        let memory_root = dir.path().join("memory");
        let p2 = try_claim_global_consolidation(&pool, &memory_root, 3600, false, false)
            .await
            .expect("claim phase2");
        let token = match p2 {
            GlobalConsolidationClaim::Claimed { ownership_token, .. } => ownership_token,
            other => panic!("expected Claimed, got {:?}", std::mem::discriminant(&other)),
        };

        mark_global_consolidation_succeeded(
            &pool,
            &token,
            &memory_root,
            claimed[0].source_updated_at,
            std::slice::from_ref(&conv.id),
        )
        .await
        .expect("mark p2 succeeded");

        // 冷却期内再次非强制认领应返回 Cooldown
        let cooldown = try_claim_global_consolidation(&pool, &memory_root, 3600, false, false)
            .await
            .expect("cooldown check");
        assert!(matches!(cooldown, GlobalConsolidationClaim::Cooldown { .. }));

        close_history_pool(&core).await;
    }
}

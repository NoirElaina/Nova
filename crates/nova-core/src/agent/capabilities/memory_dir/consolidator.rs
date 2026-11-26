//! 全局记忆增量整理调度器。
//!
//! - 全局单飞租约 + 每日 24 小时冷却（无新增内容自动跳过）+ 90s 心跳续租
//! - 挑选高引用热度 Top-200 会话摘要写入磁盘并计算增量差异文件
//! - 在受限隔离会话（`mem-consolidate:<uuid>`）内更新知识库并提交基线快照

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use once_cell::sync::Lazy;
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;

use crate::agent::utils::atomic_write;
use crate::core::Core;

use super::pipeline_state::{
    heartbeat_global_consolidation, mark_global_consolidation_failed,
    mark_global_consolidation_succeeded, select_phase2_candidates, try_claim_global_consolidation,
    GlobalConsolidationClaim, PHASE2_JOB_HEARTBEAT_SECONDS, PHASE2_JOB_LEASE_SECONDS,
    PHASE2_MAX_RAW_MEMORIES, PHASE2_SUCCESS_COOLDOWN_SECONDS,
};
use super::prompts::{build_consolidation_prompt, MemoryPipelineVersion};
use super::store::{LocalMemoriesBackend, EXTENSION_RETENTION_DAYS, MEMORY_SUMMARY_FILE, WORKSPACE_DIFF_FILE};
use super::workspace::{
    commit_workspace_baseline, generate_workspace_diff_file, has_pending_disk_changes,
    prune_expired_extensions, remove_memory_symlinks, remove_workspace_diff_file,
    sync_phase2_inputs_to_disk, verify_phase2_outputs,
};

pub const CONSOLIDATION_CONV_PREFIX: &str = "mem-consolidate:";

pub const CONSOLIDATE_ALLOWED_TOOLS: &[&str] = &[
    "Read",
    "Write",
    "Edit",
    "MultiEdit",
    "apply_patch",
    "Grep",
    "Glob",
];

static CONSOLIDATION_PROMPTS: Lazy<Mutex<HashMap<String, String>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

pub fn is_consolidation_conversation(conversation_id: Option<&str>) -> bool {
    conversation_id.is_some_and(|id| id.starts_with(CONSOLIDATION_CONV_PREFIX))
}

pub fn active_consolidation_system_prompt(conversation_id: Option<&str>) -> Option<String> {
    let cid = conversation_id?;
    let guard = CONSOLIDATION_PROMPTS.lock().ok()?;
    guard.get(cid).cloned()
}

struct ConsolidationPromptGuard {
    conv_id: String,
}

impl Drop for ConsolidationPromptGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = CONSOLIDATION_PROMPTS.lock() {
            guard.remove(&self.conv_id);
        }
    }
}

#[derive(Debug, Clone)]
pub enum Phase2Outcome {
    Executed,
    Skipped(&'static str),
}

/// 运行一次全局 Phase 2 记忆整合。
pub async fn run_phase2_consolidation(
    core: &Core,
    pool: &SqlitePool,
    memory_root: &Path,
    version: MemoryPipelineVersion,
    force: bool,
) -> Result<Phase2Outcome, String> {
    let disk_dirty = has_pending_disk_changes(memory_root);
    let claim = try_claim_global_consolidation(
        pool,
        memory_root,
        PHASE2_SUCCESS_COOLDOWN_SECONDS,
        force,
        disk_dirty,
    )
    .await?;

    let (ownership_token, dirty_watermark) = match claim {
        GlobalConsolidationClaim::Claimed {
            ownership_token,
            dirty_watermark,
            ..
        } => (ownership_token, dirty_watermark),
        GlobalConsolidationClaim::AlreadyRunning => {
            return Ok(Phase2Outcome::Skipped("already_running"));
        }
        GlobalConsolidationClaim::Cooldown { .. } => {
            return Ok(Phase2Outcome::Skipped("cooldown"));
        }
        GlobalConsolidationClaim::UpToDate => {
            return Ok(Phase2Outcome::Skipped("up_to_date"));
        }
    };

    let hb_cancel = CancellationToken::new();
    let hb_handle = spawn_heartbeat_task(pool.clone(), ownership_token.clone(), hb_cancel.clone());

    let run_res = execute_phase2_claimed(core, pool, memory_root, version).await;

    hb_cancel.cancel();
    let _ = hb_handle.await;

    match run_res {
        Ok(selected_ids) => {
            mark_global_consolidation_succeeded(
                pool,
                &ownership_token,
                memory_root,
                dirty_watermark,
                &selected_ids,
            )
            .await?;
            Ok(Phase2Outcome::Executed)
        }
        Err(err) => {
            let _ = mark_global_consolidation_failed(pool, &ownership_token, &err).await;
            Err(err)
        }
    }
}

fn spawn_heartbeat_task(
    pool: SqlitePool,
    ownership_token: String,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(Duration::from_secs(PHASE2_JOB_HEARTBEAT_SECONDS));
        interval.tick().await;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = interval.tick() => {
                    match heartbeat_global_consolidation(&pool, &ownership_token, PHASE2_JOB_LEASE_SECONDS).await {
                        Ok(true) => {}
                        Ok(false) | Err(_) => break,
                    }
                }
            }
        }
    })
}

async fn execute_phase2_claimed(
    core: &Core,
    pool: &SqlitePool,
    memory_root: &Path,
    version: MemoryPipelineVersion,
) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(memory_root)
        .map_err(|e| format!("create memory root failed: {}", e))?;

    let _ = remove_memory_symlinks(memory_root);
    let _ = prune_expired_extensions(memory_root, EXTENSION_RETENTION_DAYS);

    let candidates = select_phase2_candidates(pool, PHASE2_MAX_RAW_MEMORIES).await?;
    let selected_ids: Vec<String> = candidates
        .iter()
        .map(|r| r.conversation_id.clone())
        .collect();

    sync_phase2_inputs_to_disk(memory_root, version, &candidates)?;

    let has_notes = LocalMemoriesBackend::from_root(memory_root)
        .list_ad_hoc_notes()
        .map(|n| !n.is_empty())
        .unwrap_or(false);
    let summary_exists = memory_root.join(MEMORY_SUMMARY_FILE).exists();

    if candidates.is_empty() && !has_notes && !summary_exists {
        let empty_summary = "v1\n\n## User Profile\n\n- No confirmed profile facts yet.\n\n## User preferences\n\n- None recorded yet.\n\n## General Tips\n\n- None recorded yet.\n\n## What's in Memory\n\n- No session summaries available yet.\n";
        atomic_write::write_str(&memory_root.join(MEMORY_SUMMARY_FILE), empty_summary)
            .map_err(|e| format!("write minimal memory_summary.md failed: {}", e))?;
        commit_workspace_baseline(memory_root)?;
        return Ok(selected_ids);
    }

    generate_workspace_diff_file(memory_root)?;

    let conv_id = format!("{}{}", CONSOLIDATION_CONV_PREFIX, uuid::Uuid::new_v4().simple());
    let sys_prompt = build_consolidation_prompt(memory_root, version);
    {
        let mut guard = CONSOLIDATION_PROMPTS
            .lock()
            .map_err(|_| "consolidation prompt lock poisoned".to_string())?;
        guard.insert(conv_id.clone(), sys_prompt);
    }
    let _prompt_guard = ConsolidationPromptGuard {
        conv_id: conv_id.clone(),
    };

    let task_prompt = format!(
        "Consolidate the memories in `{}` now following your system instructions. \
         Read `{}` first, apply all updates cleanly using absolute paths inside `{}`, \
         and make sure `memory_summary.md` ends in valid format starting with exact line `v1` under 10,000 bytes.",
        memory_root.display(),
        WORKSPACE_DIFF_FILE,
        memory_root.display()
    );

    let engine = crate::agent::engine::AgentEngine::new(core.clone());
    let cancel = CancellationToken::new();
    let outcome = engine
        .execute_turn(&conv_id, &task_prompt, None, cancel)
        .await;

    // 清理临时事件与临时缓存
    let _ = crate::agent::session::delete_events(core, &conv_id).await;
    crate::services::workspace::evict_conversation_workspace(Some(&conv_id));

    if let Err(err) = outcome {
        let _ = remove_workspace_diff_file(memory_root);
        return Err(format!("consolidation agent failed: {}", err));
    }

    if let Err(err) = verify_phase2_outputs(memory_root, version) {
        let _ = remove_workspace_diff_file(memory_root);
        return Err(err);
    }

    commit_workspace_baseline(memory_root)?;
    Ok(selected_ids)
}

//! Nova 跨会话长期记忆系统（双阶段异步提取整理与分级按需检索）。
//!
//! 目录结构（位于 `<app_data>/memory/`）：
//! - `memory_summary.md`：<= 10KB / <= 2,500 token 的精简引导索引（首行固定 `v1`），注入系统提示词；
//! - `MEMORY.md`：增量整理产出的完整跨会话主题知识手册；
//! - `raw_memories.md`：V1 模式下维护的原始高信号任务汇辑；
//! - `rollout_summaries/`：并发抽取并按引用热度精选的 Top-200 会话摘要；
//! - `skills/`：V1 模式下从历史规律沉淀的可复用技能；
//! - `extensions/ad_hoc/notes/`：用户显式请求“记住/忘掉/更正”时写入的即时便签；
//! - `workspace_diff.md`：全局整理前生成的 Git / SHA-256 增量基线差异。

pub mod citations;
pub mod consolidator;
pub mod extractor;
pub mod pipeline_state;
pub mod prompts;
pub mod store;
pub mod transcript;
pub mod workspace;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use serde_json::Value;

use crate::agent::session::history::history_pool;
use crate::agent::utils::fingerprint::FileFingerprint;
use crate::agent::utils::paths::canonical_starts_with;
use crate::core::Core;
use nova_protocol::misc::{
    MemoryConsolidationOutcome, MemoryOverview, MemoryPipelineStats, MemoryRolloutSummaryItem,
};
use nova_protocol::sync::MutexExt;

use consolidator::{run_phase2_consolidation, Phase2Outcome};
use extractor::run_stage_one_batch;
use pipeline_state::{
    clear_all_memory_db_state, get_memory_db_stats, list_stage1_outputs_for_overview,
    mark_global_consolidation_dirty, record_stage1_output_usage, PHASE2_SUCCESS_COOLDOWN_SECONDS,
};
use prompts::{build_read_path_instructions, MemoryPipelineVersion};
use store::{
    AddAdHocNoteOutput, LocalMemoriesBackend, MEMORY_DIR_NAME, MEMORY_MD_FILE,
    MEMORY_SUMMARY_FILE, RAW_MEMORIES_FILE, ROLLOUT_SUMMARIES_DIR, WORKSPACE_DIFF_FILE,
};

pub use consolidator::{
    active_consolidation_system_prompt, is_consolidation_conversation, CONSOLIDATE_ALLOWED_TOOLS,
    CONSOLIDATION_CONV_PREFIX,
};

const BACKGROUND_DEBOUNCE_SECS: u64 = 30;

type SummaryCacheEntry = (Option<FileFingerprint>, Option<String>);

static SUMMARY_CACHE: Lazy<Mutex<HashMap<PathBuf, SummaryCacheEntry>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

static BG_DEBOUNCE: Lazy<Mutex<HashMap<PathBuf, Instant>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

pub fn memory_root(core: &Core) -> PathBuf {
    core.config().data_dir().join(MEMORY_DIR_NAME)
}

fn invalidate_summary_cache(root: &Path) {
    let mut guard = SUMMARY_CACHE.lock_unpoisoned();
    guard.remove(root);
}

fn read_cached_summary(root: &Path) -> Option<String> {
    let summary_path = root.join(MEMORY_SUMMARY_FILE);
    let fp = FileFingerprint::of(&summary_path);

    {
        let guard = SUMMARY_CACHE.lock_unpoisoned();
        if let Some((cached_fp, cached_text)) = guard.get(root) {
            if *cached_fp == fp {
                return cached_text.clone();
            }
        }
    }

    let fresh = if summary_path.is_file() {
        std::fs::read_to_string(&summary_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let mut guard = SUMMARY_CACHE.lock_unpoisoned();
    guard.insert(root.to_path_buf(), (fp, fresh.clone()));
    fresh
}

/// 同步读取用于注入系统提示词的 `## Memory` 检索引导块（受 `memory_enabled` 控制，仅注入 `memory_summary.md` 索引）。
pub fn snapshot_for_prompt(core: &Core) -> Option<String> {
    let settings = crate::services::settings::load_settings(core).ok()?;
    if !settings.memory_enabled {
        return None;
    }
    let version = MemoryPipelineVersion::parse(&settings.memory_version);
    let root = memory_root(core);
    let summary = read_cached_summary(&root);
    build_read_path_instructions(&root, version, summary.as_deref())
}

/// 强制校验 Phase 2 隔离整理智能体 (`mem-consolidate:*`) 的工具调用路径严格落于 `<memory_root>` 且禁止触碰 `.git`。
pub fn enforce_consolidation_path_jail(
    core: &Core,
    tool_name: &str,
    input: &Value,
) -> Result<(), String> {
    if !CONSOLIDATE_ALLOWED_TOOLS.contains(&tool_name) {
        return Err(format!(
            "Tool '{}' is forbidden in memory consolidation context",
            tool_name
        ));
    }

    let root = memory_root(core);
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("failed to prepare memory root: {}", e))?;
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.clone());

    match tool_name {
        "Read" | "Write" | "Edit" | "MultiEdit" => {
            let raw_path = input
                .get("file_path")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("Tool '{}' requires file_path inside memory_root", tool_name))?;
            verify_target_inside_memory_root(&canonical_root, raw_path, false)?;
        }
        "Grep" | "Glob" => {
            if let Some(raw_path) = input.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                verify_target_inside_memory_root(&canonical_root, raw_path, true)?;
            }
        }
        "apply_patch" => {
            let patch_str = input
                .get("patch")
                .and_then(Value::as_str)
                .ok_or_else(|| "apply_patch requires patch string".to_string())?;
            let parsed = crate::agent::tools::apply_patch::parser::parse_patch(patch_str)
                .map_err(|e| format!("invalid patch in consolidation: {}", e))?;
            for hunk in &parsed.hunks {
                let p = hunk.path().to_string_lossy();
                verify_target_inside_memory_root(&canonical_root, &p, true)?;
                if let crate::agent::tools::apply_patch::parser::Hunk::UpdateFile {
                    move_path: Some(mp),
                    ..
                } = hunk
                {
                    let mp_str = mp.to_string_lossy();
                    verify_target_inside_memory_root(&canonical_root, &mp_str, true)?;
                }
            }
        }
        _ => {}
    }

    Ok(())
}

fn verify_target_inside_memory_root(
    canonical_root: &Path,
    raw_path: &str,
    allow_relative: bool,
) -> Result<(), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("memory path cannot be empty".to_string());
    }
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err("UNC paths are forbidden in memory consolidation".to_string());
    }

    let candidate = PathBuf::from(trimmed);
    let resolved_input = if candidate.is_absolute() {
        candidate
    } else if allow_relative {
        canonical_root.join(candidate)
    } else {
        return Err(format!("path '{}' must be an absolute path inside {}", raw_path, canonical_root.display()));
    };

    if resolved_input
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!("path '{}' must not contain '..' components", raw_path));
    }

    // 禁止读写 `.git` 及 `.nova-memory-*` 内部管理文件（允许读取 `workspace_diff.md`）
    for comp in resolved_input.components() {
        if let Component::Normal(name) = comp {
            let s = name.to_string_lossy();
            if s == ".git" || s.starts_with(".nova-memory-") {
                return Err(format!("access to hidden internal path '{}' is forbidden", raw_path));
            }
        }
    }

    let check_path = if resolved_input.exists() {
        let meta = std::fs::symlink_metadata(&resolved_input)
            .map_err(|e| format!("stat '{}' failed: {}", raw_path, e))?;
        if meta.file_type().is_symlink() {
            return Err(format!("symlinks are forbidden in memory store: {}", raw_path));
        }
        resolved_input
            .canonicalize()
            .unwrap_or(resolved_input)
    } else {
        let mut cur: &Path = &resolved_input;
        while !cur.exists() {
            cur = cur
                .parent()
                .ok_or_else(|| format!("cannot resolve parent of '{}'", raw_path))?;
        }
        let canon_ancestor = cur
            .canonicalize()
            .map_err(|e| format!("canonicalize '{}' failed: {}", cur.display(), e))?;
        let suffix = resolved_input.strip_prefix(cur).unwrap_or(Path::new(""));
        canon_ancestor.join(suffix)
    };

    if !canonical_starts_with(&check_path, canonical_root) {
        return Err(format!(
            "memory consolidation jail blocked path outside {}: {}",
            canonical_root.display(),
            raw_path
        ));
    }
    Ok(())
}

/// 在真实根会话激活/完成时异步节流触发双阶段后台记忆流水线，绝不阻塞当前对话响应。
pub fn spawn_background_memory_sync(core: &Core, active_conversation_id: Option<String>) {
    let Ok(settings) = crate::services::settings::load_settings(core) else {
        return;
    };
    if !settings.memory_enabled {
        return;
    }
    let profile = settings.active_provider_profile();
    if profile.model.trim().is_empty() || profile.base_url.trim().is_empty() {
        return;
    }

    let root = memory_root(core);
    {
        let mut guard = BG_DEBOUNCE.lock_unpoisoned();
        let now = Instant::now();
        if let Some(last) = guard.get(&root) {
            if now.duration_since(*last) < Duration::from_secs(BACKGROUND_DEBOUNCE_SECS) {
                return;
            }
        }
        guard.insert(root, now);
    }

    let core_clone = core.clone();
    tokio::spawn(async move {
        let mut skip_ids = crate::agent::session_runtime::active_conversation_ids();
        if let Some(cid) = active_conversation_id {
            skip_ids.insert(cid);
        }
        if let Err(err) = run_pipeline_internal(&core_clone, false, &skip_ids).await {
            tracing::debug!(error = %err, "background memory sync ended with error");
        }
    });
}

async fn run_pipeline_internal(
    core: &Core,
    force: bool,
    skip_ids: &HashSet<String>,
) -> Result<MemoryConsolidationOutcome, String> {
    let settings = crate::services::settings::load_settings(core)?;
    if !settings.memory_enabled && !force {
        return Ok(MemoryConsolidationOutcome {
            triggered: false,
            skipped_reason: Some("disabled".to_string()),
            stage1_processed: 0,
            phase2_ran: false,
            error: None,
        });
    }

    let profile = settings.active_provider_profile();
    if profile.model.trim().is_empty() || profile.base_url.trim().is_empty() {
        return Ok(MemoryConsolidationOutcome {
            triggered: false,
            skipped_reason: Some("provider_not_configured".to_string()),
            stage1_processed: 0,
            phase2_ran: false,
            error: None,
        });
    }

    let pool = history_pool(core).await?;
    let root = memory_root(core);
    let version = MemoryPipelineVersion::parse(&settings.memory_version);
    let model_override = settings.memory_model.as_deref();

    let stage1_processed =
        run_stage_one_batch(core, &pool, version, model_override, skip_ids).await?;

    let mut phase2_ran = false;
    let mut skipped_reason = None;
    let mut err_msg = None;

    match run_phase2_consolidation(core, &pool, &root, version, force).await {
        Ok(Phase2Outcome::Executed) => {
            phase2_ran = true;
            invalidate_summary_cache(&root);
        }
        Ok(Phase2Outcome::Skipped(reason)) => {
            skipped_reason = Some(reason.to_string());
        }
        Err(err) => {
            err_msg = Some(err);
        }
    }

    Ok(MemoryConsolidationOutcome {
        triggered: true,
        skipped_reason,
        stage1_processed,
        phase2_ran,
        error: err_msg,
    })
}

/// 手动/显式触发记忆抽取与全局整理（`force = true` 绕过 6 小时冷却期）。
pub async fn trigger_memory_consolidation(
    core: &Core,
    force: bool,
) -> Result<MemoryConsolidationOutcome, String> {
    let skip_ids = crate::agent::session_runtime::active_conversation_ids();
    run_pipeline_internal(core, force, &skip_ids).await
}

/// 记录助手输出末尾 `<nova-mem-citation>` 引用涉及的会话热度（异步安全写入）。
pub async fn record_assistant_citations(core: &Core, assistant_text: &str) {
    let parsed = citations::parse_memory_citations(assistant_text);
    if parsed.rollout_ids.is_empty() {
        return;
    }
    let Ok(pool) = history_pool(core).await else {
        return;
    };
    if let Err(err) = record_stage1_output_usage(&pool, &parsed.rollout_ids).await {
        tracing::warn!(error = %err, "failed recording stage1 memory citation usage");
    }
}

pub async fn add_ad_hoc_note_and_mark_dirty(
    core: &Core,
    title: Option<&str>,
    note: &str,
    tags: Option<&[String]>,
) -> Result<AddAdHocNoteOutput, String> {
    let root = memory_root(core);
    let backend = LocalMemoriesBackend::from_root(&root);
    let out = backend.add_ad_hoc_note(title, note, tags)?;
    if let Ok(pool) = history_pool(core).await {
        let _ = mark_global_consolidation_dirty(&pool).await;
    }
    Ok(out)
}

pub async fn delete_ad_hoc_note(core: &Core, relative_path: &str) -> Result<(), String> {
    let root = memory_root(core);
    let backend = LocalMemoriesBackend::from_root(&root);
    backend.delete_ad_hoc_note(relative_path)?;
    if let Ok(pool) = history_pool(core).await {
        let _ = mark_global_consolidation_dirty(&pool).await;
    }
    Ok(())
}

pub async fn read_memory_file(core: &Core, relative_path: &str) -> Result<String, String> {
    let root = memory_root(core);
    let backend = LocalMemoriesBackend::from_root(&root);
    let out = backend.read(relative_path, None, None, None)?;
    Ok(out.content)
}

pub async fn get_memory_overview(core: &Core) -> Result<MemoryOverview, String> {
    let settings = crate::services::settings::load_settings(core)?;
    let root = memory_root(core);
    let backend = LocalMemoriesBackend::from_root(&root);
    let pool = history_pool(core).await?;

    let memory_summary = read_non_empty(&root.join(MEMORY_SUMMARY_FILE));
    let summary_bytes = memory_summary
        .as_ref()
        .map(|s| u32::try_from(s.len()).unwrap_or(u32::MAX))
        .unwrap_or(0);
    let memory_doc = read_non_empty(&root.join(MEMORY_MD_FILE));
    let raw_memories_doc = read_non_empty(&root.join(RAW_MEMORIES_FILE));
    let ad_hoc_notes = backend.list_ad_hoc_notes()?;
    let skills = backend.list_skill_names();

    let rows = list_stage1_outputs_for_overview(&pool).await?;
    let rollout_summaries = rows
        .into_iter()
        .map(|row| {
            let expected_name = workspace::rollout_summary_filename(&row);
            let rel = format!("{}/{}", ROLLOUT_SUMMARIES_DIR, expected_name);
            let relative_path = if root.join(&rel).is_file() {
                Some(rel)
            } else {
                None
            };
            let preview: String = row.rollout_summary.chars().take(240).collect();
            MemoryRolloutSummaryItem {
                conversation_id: row.conversation_id,
                relative_path,
                rollout_slug: row.rollout_slug,
                source_updated_at: row.source_updated_at,
                generated_at: row.generated_at,
                selected_for_phase2: row.selected_for_phase2,
                usage_count: row.usage_count,
                last_usage: row.last_usage,
                summary_preview: preview,
            }
        })
        .collect();

    let db_stats = get_memory_db_stats(&pool, &root, PHASE2_SUCCESS_COOLDOWN_SECONDS).await?;
    let stats = MemoryPipelineStats {
        stage1_completed_count: db_stats.completed_count,
        stage1_pending_count: db_stats.pending_count,
        stage1_running_count: db_stats.running_count,
        stage1_error_count: db_stats.error_count,
        phase2_running: db_stats.phase2_running,
        last_consolidation_at: db_stats.last_consolidation_at,
        last_consolidation_error: db_stats.last_consolidation_error,
        last_completed_watermark: db_stats.last_completed_watermark,
        cooldown_remaining_secs: db_stats.cooldown_remaining_secs,
    };

    Ok(MemoryOverview {
        enabled: settings.memory_enabled,
        version: settings.memory_version,
        memory_root: root.display().to_string(),
        memory_summary,
        memory_doc,
        raw_memories_doc,
        summary_bytes,
        ad_hoc_notes,
        rollout_summaries,
        skills,
        stats,
    })
}

fn read_non_empty(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

// ── 向后保留的简化清单/增删/清空 API（供 /memory 浮层与 TUI /memory 调用） ──────────

pub async fn memory_list(core: &Core) -> Result<Vec<String>, String> {
    let root = memory_root(core);
    let backend = LocalMemoriesBackend::from_root(&root);
    let mut items = Vec::new();

    if let Some(summary) = read_non_empty(&root.join(MEMORY_SUMMARY_FILE)) {
        for line in summary.lines() {
            let trimmed = line.trim();
            if let Some(bullet) = trimmed.strip_prefix("- ") {
                let clean = bullet.trim();
                if !clean.is_empty() && !clean.starts_with("rollout_summaries/") {
                    items.push(clean.to_string());
                }
            }
        }
    }

    if let Ok(notes) = backend.list_ad_hoc_notes() {
        for note in notes {
            let label = if note.preview.is_empty() {
                format!("[便签] {}", note.title)
            } else {
                format!("[便签] {} — {}", note.title, note.preview)
            };
            items.push(label);
        }
    }

    Ok(items)
}

pub async fn memory_add(core: &Core, content: &str) -> Result<(), String> {
    let _ = add_ad_hoc_note_and_mark_dirty(core, None, content, None).await?;
    Ok(())
}

pub async fn memory_remove(core: &Core, old_text: &str) -> Result<(), String> {
    let trimmed = old_text.trim();
    if trimmed.is_empty() {
        return Err("memory_remove text cannot be empty".to_string());
    }
    if trimmed.starts_with("extensions/ad_hoc/notes/") {
        return delete_ad_hoc_note(core, trimmed).await;
    }
    let _ = add_ad_hoc_note_and_mark_dirty(
        core,
        Some("Forget Request"),
        &format!("Forget / remove from global memory: {}", trimmed),
        Some(&["forget".to_string()]),
    )
    .await?;
    Ok(())
}

pub async fn memory_clear(core: &Core) -> Result<(), String> {
    let root = memory_root(core);
    if root.exists() {
        for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                std::fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
            } else {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
        }
    }
    if root.join(WORKSPACE_DIFF_FILE).exists() {
        let _ = std::fs::remove_file(root.join(WORKSPACE_DIFF_FILE));
    }
    invalidate_summary_cache(&root);

    let pool = history_pool(core).await?;
    clear_all_memory_db_state(&pool, &root).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CoreConfig;
    use serde_json::json;

    #[test]
    fn path_jail_allows_memory_root_and_blocks_escapes_and_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let core = Core::new(CoreConfig::new(dir.path().to_path_buf()), 32);
        let root = memory_root(&core);
        std::fs::create_dir_all(&root).expect("mkdir");

        let ok_write = json!({
            "file_path": root.join("memory_summary.md").display().to_string(),
            "content": "v1"
        });
        enforce_consolidation_path_jail(&core, "Write", &ok_write).expect("allowed inside root");

        let escape_write = json!({
            "file_path": dir.path().join("settings.json").display().to_string(),
            "content": "hacked"
        });
        assert!(enforce_consolidation_path_jail(&core, "Write", &escape_write).is_err());

        let git_write = json!({
            "file_path": root.join(".git").join("config").display().to_string(),
            "content": "evil"
        });
        assert!(enforce_consolidation_path_jail(&core, "Write", &git_write).is_err());

        let banned_tool = json!({ "command": "whoami" });
        assert!(enforce_consolidation_path_jail(&core, "ExecCommand", &banned_tool).is_err());
    }
}

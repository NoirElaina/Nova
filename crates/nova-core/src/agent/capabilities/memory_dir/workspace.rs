//! 记忆整理工作区同步、Git / 清单基线差异计算与产物规范校验。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::agent::capabilities::threat_patterns::scan_for_threats;
use crate::agent::utils::atomic_write;

use super::pipeline_state::Stage1OutputRow;
use super::prompts::MemoryPipelineVersion;
use super::store::{
    sanitize_slug, EXTENSIONS_DIR, MEMORY_MD_FILE, MEMORY_SUMMARY_FILE, RAW_MEMORIES_FILE,
    ROLLOUT_SUMMARIES_DIR, WORKSPACE_DIFF_FILE,
};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MANIFEST_FILE: &str = ".nova-memory-manifest.json";
const DIFF_MAX_BYTES: usize = 4 * 1024 * 1024;
const UNTRACKED_PREVIEW_BYTES: usize = 32 * 1024;

/// 移除内存目录中的任意符号链接（防止外泄或绕过路径围栏）。
pub fn remove_memory_symlinks(root: &Path) -> Result<usize, String> {
    if !root.exists() {
        return Ok(0);
    }
    let mut stack = vec![root.to_path_buf()];
    let mut removed = 0usize;

    while let Some(dir) = stack.pop() {
        let rd = std::fs::read_dir(&dir)
            .map_err(|e| format!("read_dir {} failed: {}", dir.display(), e))?;
        for entry in rd.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy() == ".git" {
                continue;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                let res = if path.is_dir() {
                    std::fs::remove_dir(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                res.map_err(|e| format!("remove symlink {} failed: {}", path.display(), e))?;
                tracing::warn!(path = %path.display(), "removed symlink from memory workspace");
                removed += 1;
            } else if ft.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(removed)
}

pub fn remove_workspace_diff_file(root: &Path) -> Result<(), String> {
    let diff_path = root.join(WORKSPACE_DIFF_FILE);
    match std::fs::remove_file(&diff_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("remove {} failed: {}", diff_path.display(), err)),
    }
}

/// 清理超过 14 天的扩展便签文件（保留最近新增及正在整理的 notes）。
pub fn prune_expired_extensions(root: &Path, retention_days: i64) -> Result<usize, String> {
    let ext_root = root.join(EXTENSIONS_DIR);
    if !ext_root.is_dir() {
        return Ok(0);
    }
    let now_secs = chrono::Utc::now().timestamp();
    let max_age = retention_days.max(1) * 86_400;
    let mut stack = vec![ext_root];
    let mut removed = 0usize;

    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(now_secs);
                if now_secs.saturating_sub(modified) > max_age && std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    Ok(removed)
}

/// 由 `conversation_id` + `source_updated_at` + `rollout_slug` 生成确定性的会话摘要文件名。
pub fn rollout_summary_filename(row: &Stage1OutputRow) -> String {
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp(row.source_updated_at, 0)
        .unwrap_or_else(chrono::Utc::now)
        .format("%Y-%m-%d")
        .to_string();
    let slug = row
        .rollout_slug
        .as_deref()
        .map(|s| sanitize_slug(s, "session", 48))
        .unwrap_or_else(|| "session".to_string());
    let short_id: String = row
        .conversation_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let suffix = if short_id.is_empty() {
        "id".to_string()
    } else {
        short_id
    };
    format!("{}-{}-{}.md", date, slug, suffix)
}

fn render_rollout_summary_file(row: &Stage1OutputRow) -> String {
    let updated_iso = chrono::DateTime::<chrono::Utc>::from_timestamp(row.source_updated_at, 0)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_else(|| row.source_updated_at.to_string());
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("thread_id: {}\n", row.conversation_id));
    out.push_str(&format!("updated_at: {}\n", updated_iso));
    if let Some(slug) = row.rollout_slug.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!("slug: {}\n", slug.trim()));
    }
    out.push_str(&format!("usage_count: {}\n", row.usage_count));
    out.push_str("---\n\n");
    out.push_str(row.rollout_summary.trim());
    out.push('\n');
    out
}

/// 将筛选后的 Stage 1 产物同步写入 `<memory_root>/rollout_summaries/`（并在 V1 模式下重建 `raw_memories.md`）。
pub fn sync_phase2_inputs_to_disk(
    root: &Path,
    version: MemoryPipelineVersion,
    candidates: &[Stage1OutputRow],
) -> Result<BTreeMap<String, String>, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create memory root failed: {}", e))?;
    let summaries_dir = root.join(ROLLOUT_SUMMARIES_DIR);
    std::fs::create_dir_all(&summaries_dir)
        .map_err(|e| format!("create rollout_summaries dir failed: {}", e))?;

    let mut desired_filenames: BTreeMap<String, String> = BTreeMap::new();
    let mut keep_files = BTreeSet::new();

    for row in candidates {
        let base_name = rollout_summary_filename(row);
        // 极端碰撞时追加短哈希保证同批次唯一。
        let filename = if keep_files.contains(&base_name) {
            let stem = base_name.trim_end_matches(".md");
            format!("{}-{}.md", stem, short_hash(&row.conversation_id))
        } else {
            base_name
        };
        keep_files.insert(filename.clone());
        desired_filenames.insert(
            row.conversation_id.clone(),
            format!("{}/{}", ROLLOUT_SUMMARIES_DIR, filename),
        );

        let full_path = summaries_dir.join(&filename);
        let rendered = render_rollout_summary_file(row);
        let needs_write = std::fs::read_to_string(&full_path)
            .map(|existing| existing != rendered)
            .unwrap_or(true);
        if needs_write {
            atomic_write::write_str(&full_path, &rendered)
                .map_err(|e| format!("write {} failed: {}", full_path.display(), e))?;
        }
    }

    // 删除已淘汰/已删对话的旧 summary 文件
    if let Ok(rd) = std::fs::read_dir(&summaries_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !keep_files.contains(&name) && entry.file_type().is_ok_and(|ft| ft.is_file()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    let raw_path = root.join(RAW_MEMORIES_FILE);
    match version {
        MemoryPipelineVersion::V1 => {
            let raw_doc = render_raw_memories_md(candidates, &desired_filenames);
            let needs_write = std::fs::read_to_string(&raw_path)
                .map(|existing| existing != raw_doc)
                .unwrap_or(true);
            if needs_write {
                atomic_write::write_str(&raw_path, &raw_doc)
                    .map_err(|e| format!("write {} failed: {}", raw_path.display(), e))?;
            }
        }
        MemoryPipelineVersion::V2 => {
            if raw_path.exists() {
                let _ = std::fs::remove_file(&raw_path);
            }
        }
    }

    Ok(desired_filenames)
}

fn render_raw_memories_md(
    candidates: &[Stage1OutputRow],
    rel_paths: &BTreeMap<String, String>,
) -> String {
    let mut out = String::from("# Raw Memories\n\n");
    for row in candidates {
        if row.raw_memory.trim().is_empty() {
            continue;
        }
        let updated_iso = chrono::DateTime::<chrono::Utc>::from_timestamp(row.source_updated_at, 0)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| row.source_updated_at.to_string());
        let summary_rel = rel_paths
            .get(&row.conversation_id)
            .map(String::as_str)
            .unwrap_or("");
        out.push_str(&format!(
            "## Thread `{}` (updated_at: {}, rollout_summary: `{}`)\n\n",
            row.conversation_id, updated_iso, summary_rel
        ));
        out.push_str(row.raw_memory.trim());
        out.push_str("\n\n");
    }
    out
}

fn short_hash(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let digest = h.finalize();
    format!("{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2])
}

fn run_memory_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args(args);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd
        .output()
        .map_err(|e| format!("git unavailable: {}", e))?;
    if !output.status.success() {
        return Err(format!(
            "git {:?} failed (exit={:?}): {}",
            args,
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn ensure_memory_gitignore(root: &Path) -> Result<(), String> {
    let ignore_path = root.join(".gitignore");
    let desired = format!("{}\n{}\n", WORKSPACE_DIFF_FILE, MANIFEST_FILE);
    let needs = std::fs::read_to_string(&ignore_path)
        .map(|s| s != desired)
        .unwrap_or(true);
    if needs {
        atomic_write::write_str(&ignore_path, &desired)
            .map_err(|e| format!("write .gitignore failed: {}", e))?;
    }
    Ok(())
}

/// 判断目录中是否存在尚未整理的变更（如新写入的 `ad_hoc/notes/`）。
pub fn has_pending_disk_changes(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    if root.join(".git").exists() {
        if let Ok(status) = run_memory_git(root, &["status", "--porcelain", "--untracked-files=all"]) {
            for line in status.lines() {
                let path = line.get(3..).unwrap_or("").trim();
                if path != WORKSPACE_DIFF_FILE && path != MANIFEST_FILE && !path.is_empty() {
                    return true;
                }
            }
            return false;
        }
    }
    // 无 Git 环境时对比 manifest 哈希
    let prev = load_manifest(root).unwrap_or_default();
    let cur = compute_manifest(root).unwrap_or_default();
    prev != cur
}

/// 生成 `workspace_diff.md`：优先使用 `.git` 基线，无 git CLI 时自动退化为 SHA-256 清单对比。
pub fn generate_workspace_diff_file(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create memory root failed: {}", e))?;
    remove_workspace_diff_file(root)?;
    let _ = ensure_memory_gitignore(root);

    let diff_content = match try_git_workspace_diff(root) {
        Ok(content) => content,
        Err(git_err) => {
            tracing::debug!(error = %git_err, "git diff unavailable for memory workspace; using manifest diff fallback");
            build_manifest_workspace_diff(root)?
        }
    };

    atomic_write::write_str(&root.join(WORKSPACE_DIFF_FILE), &diff_content)
        .map_err(|e| format!("write {} failed: {}", WORKSPACE_DIFF_FILE, e))
}

fn try_git_workspace_diff(root: &Path) -> Result<String, String> {
    if !root.join(".git").exists() {
        run_memory_git(root, &["init", "--quiet"])?;
        let _ = run_memory_git(root, &["config", "user.name", "Nova"]);
        let _ = run_memory_git(root, &["config", "user.email", "nova@local"]);
    }

    let has_head = run_memory_git(root, &["rev-parse", "--verify", "HEAD"]).is_ok();
    let status = run_memory_git(root, &["status", "--porcelain", "--untracked-files=all"])?;

    let mut status_lines = Vec::new();
    let mut untracked_files = Vec::new();
    for line in status.lines() {
        let code = line.get(0..2).unwrap_or("").trim();
        let rel = line.get(3..).unwrap_or("").trim().trim_matches('"');
        if rel.is_empty() || rel == WORKSPACE_DIFF_FILE || rel == MANIFEST_FILE || rel == ".gitignore" {
            continue;
        }
        status_lines.push(format!("- {} {}", code, rel));
        if code == "??" {
            untracked_files.push(rel.to_string());
        }
    }

    let mut rendered = String::from(
        "# Memory Workspace Diff\n\n\
         Generated by Nova before Phase 2 memory consolidation. Read this file first and do not edit it.\n\n\
         ## Status\n",
    );
    if status_lines.is_empty() {
        rendered.push_str("- none\n");
        return Ok(rendered);
    }
    for line in &status_lines {
        rendered.push_str(line);
        rendered.push('\n');
    }

    rendered.push_str("\n## Diff\n\n```diff\n");
    let mut budget = DIFF_MAX_BYTES;
    if has_head {
        if let Ok(tracked_diff) = run_memory_git(root, &["diff", "--no-color", "HEAD"]) {
            append_bounded(&mut rendered, &tracked_diff, &mut budget);
        }
    }
    for rel in untracked_files {
        if budget == 0 {
            break;
        }
        let full = root.join(&rel);
        if let Ok(raw) = std::fs::read_to_string(&full) {
            let preview = nova_protocol::redact::truncate_utf8(&raw, UNTRACKED_PREVIEW_BYTES);
            let mut section = format!("--- /dev/null\n+++ b/{}\n", rel);
            for line in preview.lines() {
                section.push('+');
                section.push_str(line);
                section.push('\n');
            }
            append_bounded(&mut rendered, &section, &mut budget);
        }
    }
    rendered.push_str("```\n");
    Ok(rendered)
}

/// Phase 2 成功整理后提交当前记忆基线（优先 `git commit`，无 git 时刷新 `.nova-memory-manifest.json`）。
pub fn commit_workspace_baseline(root: &Path) -> Result<(), String> {
    remove_workspace_diff_file(root)?;
    let _ = ensure_memory_gitignore(root);

    let manifest = compute_manifest(root)?;
    save_manifest(root, &manifest)?;

    if root.join(".git").exists() && run_memory_git(root, &["add", "-A"]).is_ok() {
        let status = run_memory_git(root, &["status", "--porcelain"]).unwrap_or_default();
        if !status.trim().is_empty() {
            let _ = run_memory_git(
                root,
                &[
                    "commit",
                    "--quiet",
                    "-m",
                    "nova: phase2 memory consolidation snapshot",
                ],
            );
        }
    }
    Ok(())
}

fn load_manifest(root: &Path) -> Option<BTreeMap<String, String>> {
    let raw = std::fs::read_to_string(root.join(MANIFEST_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_manifest(root: &Path, manifest: &BTreeMap<String, String>) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    atomic_write::write_str(&root.join(MANIFEST_FILE), &raw)
        .map_err(|e| format!("write manifest failed: {}", e))
}

fn compute_manifest(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() && name != WORKSPACE_DIFF_FILE {
                if let Ok(bytes) = std::fs::read(&path) {
                    let mut h = Sha256::new();
                    h.update(&bytes);
                    let hex = h
                        .finalize()
                        .iter()
                        .map(|b| format!("{:02x}", b))
                        .collect::<String>();
                    let rel = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(rel, hex);
                }
            }
        }
    }
    Ok(out)
}

fn build_manifest_workspace_diff(root: &Path) -> Result<String, String> {
    let prev = load_manifest(root).unwrap_or_default();
    let cur = compute_manifest(root)?;

    let mut rendered = String::from(
        "# Memory Workspace Diff (Manifest Fallback)\n\n\
         Generated by Nova before Phase 2 memory consolidation. Read this file first and do not edit it.\n\n\
         ## Status\n",
    );
    let mut changed = Vec::new();
    for (path, hash) in &cur {
        match prev.get(path) {
            None => changed.push(("added", path.clone())),
            Some(old) if old != hash => changed.push(("modified", path.clone())),
            _ => {}
        }
    }
    for path in prev.keys() {
        if !cur.contains_key(path) {
            changed.push(("deleted", path.clone()));
        }
    }
    if changed.is_empty() {
        rendered.push_str("- none\n");
        return Ok(rendered);
    }
    for (kind, path) in &changed {
        rendered.push_str(&format!("- {} {}\n", kind, path));
    }
    rendered.push_str("\n## Added / Modified Content Previews\n");
    let mut budget = DIFF_MAX_BYTES;
    for (kind, rel) in changed {
        if budget == 0 || kind == "deleted" {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(root.join(&rel)) {
            let section = format!(
                "\n### {} ({})\n\n```markdown\n{}\n```\n",
                rel,
                kind,
                nova_protocol::redact::truncate_utf8(&raw, UNTRACKED_PREVIEW_BYTES)
            );
            append_bounded(&mut rendered, &section, &mut budget);
        }
    }
    Ok(rendered)
}

fn append_bounded(out: &mut String, chunk: &str, budget: &mut usize) {
    if *budget == 0 || chunk.is_empty() {
        return;
    }
    let slice = nova_protocol::redact::truncate_utf8(chunk, *budget);
    out.push_str(slice);
    *budget = budget.saturating_sub(slice.len());
}

/// 校验整合产出的 `memory_summary.md`（首行 `v1`、字节上限与 V2 必填标题）及注入安全威胁扫描。
pub fn is_valid_v2_summary(summary: &str) -> bool {
    summary.lines().next().map(str::trim) == Some("v1")
        && summary.len() < 10_000
        && [
            "## User Profile",
            "## User preferences",
            "## General Tips",
            "## What's in Memory",
        ]
        .iter()
        .all(|heading| summary.lines().any(|line| line.trim() == *heading))
}

pub fn verify_phase2_outputs(root: &Path, version: MemoryPipelineVersion) -> Result<(), String> {
    let summary_path = root.join(MEMORY_SUMMARY_FILE);
    let summary = std::fs::read_to_string(&summary_path)
        .map_err(|e| format!("memory_summary.md missing or unreadable: {}", e))?;
    if summary.lines().next().map(str::trim) != Some("v1") {
        return Err("memory_summary.md must start with exact line `v1`".to_string());
    }
    if summary.len() >= 10_000 {
        return Err(format!(
            "memory_summary.md exceeds 10,000 byte cap ({} bytes)",
            summary.len()
        ));
    }
    let findings = scan_for_threats(&summary, "strict");
    if !findings.is_empty() {
        return Err(format!(
            "memory_summary.md blocked by threat scanner: {}",
            findings.join(", ")
        ));
    }
    if version == MemoryPipelineVersion::V2 && !is_valid_v2_summary(&summary) {
        return Err(
            "memory_summary.md missing required V2 sections (## User Profile, ## User preferences, ## General Tips, ## What's in Memory)".to_string(),
        );
    }
    let mem_path = root.join(MEMORY_MD_FILE);
    if mem_path.exists() {
        if let Ok(mem_raw) = std::fs::read_to_string(&mem_path) {
            let mem_findings = scan_for_threats(&mem_raw, "strict");
            if !mem_findings.is_empty() {
                return Err(format!(
                    "MEMORY.md blocked by threat scanner: {}",
                    mem_findings.join(", ")
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_v2_summary_and_syncs_rollout_summaries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = Stage1OutputRow {
            conversation_id: "12345678-aaaa-bbbb-cccc-000000000001".to_string(),
            source_updated_at: 1_700_000_000,
            raw_memory: "raw detail".to_string(),
            rollout_summary: "## Summary\n- Built memory pipeline.".to_string(),
            rollout_slug: Some("Memory Pipeline".to_string()),
            generated_at: 1_700_000_010,
            selected_for_phase2: false,
            usage_count: 2,
            last_usage: Some(1_700_000_020),
        };
        let mapped = sync_phase2_inputs_to_disk(dir.path(), MemoryPipelineVersion::V2, &[row])
            .expect("sync");
        assert_eq!(mapped.len(), 1);
        generate_workspace_diff_file(dir.path()).expect("diff");
        assert!(dir.path().join(WORKSPACE_DIFF_FILE).exists());

        let valid_summary = "v1\n## User Profile\n- Dev\n## User preferences\n- Chinese\n## General Tips\n- Test first\n## What's in Memory\n- rollout_summaries/x.md\n";
        atomic_write::write_str(&dir.path().join(MEMORY_SUMMARY_FILE), valid_summary).expect("write");
        verify_phase2_outputs(dir.path(), MemoryPipelineVersion::V2).expect("valid v2");
    }
}

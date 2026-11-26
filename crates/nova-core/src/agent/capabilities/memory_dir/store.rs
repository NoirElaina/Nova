//! 本地记忆文件系统存储后端（作用域隔离、秘密脱敏与注入防护）。
//!
//! 安全边界：
//! - 所有相对路径禁止 `..`、盘符/根前缀、以 `.` 开头的隐藏组件（含 `.git` 与 `.nova-*`）以及任何符号链接；
//! - 写入 Ad-hoc 笔记前统一经 `redact_secrets` 脱敏并做 `threat_patterns` (`strict`) 注入拦截。

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::agent::capabilities::threat_patterns::scan_for_threats;
use crate::agent::utils::atomic_write;
use crate::provider::token_counter::{count_text, truncate_to_token_budget};
use nova_protocol::misc::MemoryNoteSummary;
use nova_protocol::redact::redact_secrets;

pub const MEMORY_DIR_NAME: &str = "memory";
pub const MEMORY_SUMMARY_FILE: &str = "memory_summary.md";
pub const MEMORY_MD_FILE: &str = "MEMORY.md";
pub const RAW_MEMORIES_FILE: &str = "raw_memories.md";
pub const ROLLOUT_SUMMARIES_DIR: &str = "rollout_summaries";
pub const SKILLS_DIR: &str = "skills";
pub const EXTENSIONS_DIR: &str = "extensions";
pub const AD_HOC_NOTES_REL_DIR: &str = "extensions/ad_hoc/notes";
pub const WORKSPACE_DIFF_FILE: &str = "workspace_diff.md";

pub const DEFAULT_LIST_MAX_RESULTS: usize = 2_000;
pub const MAX_LIST_RESULTS: usize = 2_000;
pub const DEFAULT_SEARCH_MAX_RESULTS: usize = 200;
pub const MAX_SEARCH_RESULTS: usize = 200;
pub const MAX_SEARCH_MATCHES_PER_FILE: usize = 25;
pub const DEFAULT_READ_MAX_TOKENS: i64 = 20_000;
pub const MAX_FILE_READ_BYTES: u64 = 4 * 1024 * 1024;
pub const EXTENSION_RETENTION_DAYS: i64 = 14;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListMemoryEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListMemoriesOutput {
    pub path: String,
    pub entries: Vec<ListMemoryEntry>,
    pub next_cursor: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadMemoryOutput {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub truncated: bool,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMemoryMatch {
    pub path: String,
    pub line_number: usize,
    pub line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMemoriesOutput {
    pub query: String,
    pub matches: Vec<SearchMemoryMatch>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddAdHocNoteOutput {
    pub path: String,
    pub bytes_written: usize,
}

#[derive(Debug, Clone)]
pub struct LocalMemoriesBackend {
    root: PathBuf,
}

impl LocalMemoriesBackend {
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn is_hidden_component(component: Component<'_>) -> bool {
        match component {
            Component::Normal(name) => name.to_string_lossy().starts_with('.'),
            _ => false,
        }
    }

    pub fn display_relative(&self, full: &Path) -> String {
        let rel = full.strip_prefix(&self.root).unwrap_or(full);
        let joined = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        if joined.is_empty() {
            ".".to_string()
        } else {
            joined
        }
    }

    /// 解析并校验严格局限在 `memory_root` 内的路径；拒绝父级跳转、根前缀、隐藏节点与符号链接。
    pub fn resolve_scoped_path(&self, relative_path: Option<&str>) -> Result<PathBuf, String> {
        let Some(raw) = relative_path.map(str::trim).filter(|s| !s.is_empty() && *s != ".") else {
            return Ok(self.root.clone());
        };
        let normalized_str = raw.replace('\\', "/");
        let relative = Path::new(&normalized_str);
        if relative.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(format!(
                "invalid memory path '{}': must stay inside memories root",
                raw
            ));
        }
        if relative.components().any(Self::is_hidden_component) {
            return Err(format!("memory path not found: '{}'", raw));
        }

        let mut scoped = self.root.clone();
        let components: Vec<_> = relative.components().collect();
        for (idx, component) in components.iter().enumerate() {
            scoped.push(component.as_os_str());
            match std::fs::symlink_metadata(&scoped) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(format!(
                            "invalid memory path '{}': symlinks are not allowed",
                            raw
                        ));
                    }
                    if idx + 1 < components.len() && !meta.is_dir() {
                        return Err(format!(
                            "invalid memory path '{}': traverses through a non-directory",
                            raw
                        ));
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    for rem in components.iter().skip(idx + 1) {
                        scoped.push(rem.as_os_str());
                    }
                    return Ok(scoped);
                }
                Err(err) => return Err(format!("failed to inspect memory path '{}': {}", raw, err)),
            }
        }
        Ok(scoped)
    }

    pub fn list(
        &self,
        path: Option<&str>,
        cursor: Option<&str>,
        max_results: Option<usize>,
    ) -> Result<ListMemoriesOutput, String> {
        let target = self.resolve_scoped_path(path)?;
        let display_dir = self.display_relative(&target);
        if !target.exists() {
            return Ok(ListMemoriesOutput {
                path: display_dir,
                entries: Vec::new(),
                next_cursor: None,
                truncated: false,
            });
        }
        let meta = std::fs::symlink_metadata(&target)
            .map_err(|e| format!("failed to stat memory path: {}", e))?;
        if meta.file_type().is_symlink() {
            return Err("symlinks are not allowed in memories store".to_string());
        }
        if !meta.is_dir() {
            return Err(format!("'{}' is not a directory", display_dir));
        }

        let mut items = Vec::new();
        let rd = std::fs::read_dir(&target)
            .map_err(|e| format!("failed to read memory directory: {}", e))?;
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let entry_path = entry.path();
            let rel = self.display_relative(&entry_path);
            let kind = if ft.is_dir() { "dir" } else { "file" };
            let size_bytes = if ft.is_file() {
                entry.metadata().ok().map(|m| m.len())
            } else {
                None
            };
            items.push(ListMemoryEntry {
                name,
                path: rel,
                kind: kind.to_string(),
                size_bytes,
            });
        }
        items.sort_by(|a, b| a.path.cmp(&b.path));

        let offset = cursor
            .and_then(|c| c.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let limit = max_results
            .unwrap_or(DEFAULT_LIST_MAX_RESULTS)
            .clamp(1, MAX_LIST_RESULTS);
        let slice_end = offset.saturating_add(limit).min(items.len());
        let page = if offset < items.len() {
            items[offset..slice_end].to_vec()
        } else {
            Vec::new()
        };
        let truncated = slice_end < items.len();
        let next_cursor = truncated.then(|| slice_end.to_string());

        Ok(ListMemoriesOutput {
            path: display_dir,
            entries: page,
            next_cursor,
            truncated,
        })
    }

    pub fn read(
        &self,
        path: &str,
        line_offset: Option<usize>,
        max_lines: Option<usize>,
        max_tokens: Option<i64>,
    ) -> Result<ReadMemoryOutput, String> {
        let target = self.resolve_scoped_path(Some(path))?;
        let display_rel = self.display_relative(&target);
        if !target.exists() {
            return Err(format!("memory file not found: '{}'", display_rel));
        }
        let meta = std::fs::symlink_metadata(&target)
            .map_err(|e| format!("failed to stat memory file '{}': {}", display_rel, e))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("'{}' is not a regular readable file", display_rel));
        }
        if meta.len() > MAX_FILE_READ_BYTES {
            return Err(format!(
                "memory file '{}' exceeds maximum readable size ({} bytes)",
                display_rel, MAX_FILE_READ_BYTES
            ));
        }
        let raw = std::fs::read_to_string(&target)
            .map_err(|e| format!("failed to read memory file '{}': {}", display_rel, e))?;

        let all_lines: Vec<&str> = raw.lines().collect();
        let total_lines = all_lines.len();
        let start_1 = line_offset.unwrap_or(1).max(1);
        if total_lines == 0 || start_1 > total_lines {
            return Ok(ReadMemoryOutput {
                path: display_rel,
                start_line: start_1,
                end_line: start_1.saturating_sub(1),
                total_lines,
                truncated: false,
                content: String::new(),
            });
        }

        let start_idx = start_1 - 1;
        let requested_end = match max_lines {
            Some(limit) => start_idx.saturating_add(limit.max(1)).min(total_lines),
            None => total_lines,
        };
        let sliced = all_lines[start_idx..requested_end].join("\n");
        let budget = max_tokens.unwrap_or(DEFAULT_READ_MAX_TOKENS).max(1);
        let token_count = count_text(&sliced);
        let mut truncated = requested_end < total_lines;
        let final_content = if token_count > budget {
            truncated = true;
            truncate_to_token_budget(&sliced, budget)
        } else {
            sliced
        };
        let actual_lines = if final_content.is_empty() {
            0
        } else {
            final_content.lines().count()
        };
        let end_line = if actual_lines == 0 {
            start_1.saturating_sub(1)
        } else {
            start_1 + actual_lines - 1
        };

        Ok(ReadMemoryOutput {
            path: display_rel,
            start_line: start_1,
            end_line,
            total_lines,
            truncated,
            content: final_content,
        })
    }

    pub fn search(
        &self,
        query: &str,
        paths: Option<&[String]>,
        max_results: Option<usize>,
        max_matches_per_file: Option<usize>,
    ) -> Result<SearchMemoriesOutput, String> {
        let trimmed_query = query.trim();
        if trimmed_query.is_empty() {
            return Err("search query must not be empty".to_string());
        }
        let needle_lower = trimmed_query.to_ascii_lowercase();
        let result_limit = max_results
            .unwrap_or(DEFAULT_SEARCH_MAX_RESULTS)
            .clamp(1, MAX_SEARCH_RESULTS);
        let per_file_limit = max_matches_per_file
            .unwrap_or(MAX_SEARCH_MATCHES_PER_FILE)
            .clamp(1, MAX_SEARCH_MATCHES_PER_FILE);

        let mut roots = Vec::new();
        match paths {
            Some(list) if !list.is_empty() => {
                let mut seen = BTreeSet::new();
                for rel in list {
                    let p = self.resolve_scoped_path(Some(rel))?;
                    if p.exists() && seen.insert(p.clone()) {
                        roots.push(p);
                    }
                }
            }
            _ => {
                if self.root.exists() {
                    roots.push(self.root.clone());
                }
            }
        }

        let mut files = BTreeSet::new();
        for search_root in roots {
            self.collect_searchable_files(&search_root, &mut files)?;
        }

        let mut matches = Vec::new();
        let mut truncated = false;
        'outer: for file in files {
            let Ok(meta) = std::fs::symlink_metadata(&file) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_FILE_READ_BYTES
            {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&file) else {
                continue;
            };
            let rel = self.display_relative(&file);
            let mut file_hits = 0usize;
            for (idx, line) in content.lines().enumerate() {
                if line.to_ascii_lowercase().contains(&needle_lower) {
                    if matches.len() >= result_limit {
                        truncated = true;
                        break 'outer;
                    }
                    if file_hits >= per_file_limit {
                        break;
                    }
                    file_hits += 1;
                    matches.push(SearchMemoryMatch {
                        path: rel.clone(),
                        line_number: idx + 1,
                        line: trim_search_line(line, 240),
                    });
                }
            }
        }

        Ok(SearchMemoriesOutput {
            query: trimmed_query.to_string(),
            matches,
            truncated,
        })
    }

    fn collect_searchable_files(
        &self,
        dir_or_file: &Path,
        out: &mut BTreeSet<PathBuf>,
    ) -> Result<(), String> {
        let Ok(meta) = std::fs::symlink_metadata(dir_or_file) else {
            return Ok(());
        };
        if meta.file_type().is_symlink() {
            return Ok(());
        }
        if meta.is_file() {
            if let Some(name) = dir_or_file.file_name().and_then(|s| s.to_str()) {
                if !name.starts_with('.') {
                    out.insert(dir_or_file.to_path_buf());
                }
            }
            return Ok(());
        }
        if !meta.is_dir() {
            return Ok(());
        }
        let Ok(rd) = std::fs::read_dir(dir_or_file) else {
            return Ok(());
        };
        let mut children: Vec<_> = rd.flatten().collect();
        children.sort_by_key(|a| a.file_name());
        for entry in children {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                self.collect_searchable_files(&path, out)?;
            } else if ft.is_file() {
                out.insert(path);
            }
        }
        Ok(())
    }

    pub fn add_ad_hoc_note(
        &self,
        title: Option<&str>,
        note: &str,
        tags: Option<&[String]>,
    ) -> Result<AddAdHocNoteOutput, String> {
        let scrubbed_note = redact_secrets(note.trim());
        if scrubbed_note.is_empty() {
            return Err("note content must not be empty".to_string());
        }
        let scrubbed_title = title
            .map(|t| redact_secrets(t.trim()))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| derive_note_title(&scrubbed_note));

        let findings = scan_for_threats(&format!("{}\n{}", scrubbed_title, scrubbed_note), "strict");
        if !findings.is_empty() {
            return Err(format!(
                "blocked ad-hoc memory note by threat scanner: {}",
                findings.join(", ")
            ));
        }

        let notes_dir = self.resolve_scoped_path(Some(AD_HOC_NOTES_REL_DIR))?;
        std::fs::create_dir_all(&notes_dir)
            .map_err(|e| format!("failed to create ad_hoc notes dir: {}", e))?;

        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let slug = sanitize_slug(&scrubbed_title, "note", 48);
        let target = next_unique_note_path(&notes_dir, &today, &slug);

        let mut body = format!("# {}\n\n", scrubbed_title);
        body.push_str(&format!("recorded_at: {}\n", chrono::Utc::now().to_rfc3339()));
        if let Some(tag_list) = tags {
            let clean_tags: Vec<String> = tag_list
                .iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            if !clean_tags.is_empty() {
                body.push_str(&format!("tags: {}\n", clean_tags.join(", ")));
            }
        }
        body.push('\n');
        body.push_str(&scrubbed_note);
        body.push('\n');

        atomic_write::write_str(&target, &body)
            .map_err(|e| format!("failed to write ad-hoc memory note: {}", e))?;

        let rel = self.display_relative(&target);
        Ok(AddAdHocNoteOutput {
            path: rel,
            bytes_written: body.len(),
        })
    }

    pub fn delete_ad_hoc_note(&self, relative_path: &str) -> Result<(), String> {
        let target = self.resolve_scoped_path(Some(relative_path))?;
        let rel = self.display_relative(&target);
        let prefix = format!("{}/", AD_HOC_NOTES_REL_DIR);
        if !rel.starts_with(&prefix) {
            return Err(format!(
                "can only delete files inside '{}' (got '{}')",
                AD_HOC_NOTES_REL_DIR, rel
            ));
        }
        match std::fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("failed to delete note '{}': {}", rel, err)),
        }
    }

    pub fn list_ad_hoc_notes(&self) -> Result<Vec<MemoryNoteSummary>, String> {
        let notes_dir = self.resolve_scoped_path(Some(AD_HOC_NOTES_REL_DIR))?;
        if !notes_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut files = BTreeSet::new();
        self.collect_searchable_files(&notes_dir, &mut files)?;

        let mut out = Vec::new();
        for file in files {
            let Ok(meta) = std::fs::symlink_metadata(&file) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&file) else {
                continue;
            };
            let rel = self.display_relative(&file);
            let updated_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let title = raw
                .lines()
                .find(|l| l.starts_with("# "))
                .map(|l| l.trim_start_matches("# ").trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    file.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("note")
                        .to_string()
                });
            let preview_text: String = raw
                .lines()
                .filter(|l| {
                    let t = l.trim();
                    !t.is_empty()
                        && !t.starts_with('#')
                        && !t.starts_with("recorded_at:")
                        && !t.starts_with("tags:")
                })
                .collect::<Vec<_>>()
                .join(" ");
            let preview = trim_search_line(&preview_text, 180);
            out.push(MemoryNoteSummary {
                relative_path: rel,
                title,
                updated_at,
                size_bytes: u32::try_from(meta.len()).unwrap_or(u32::MAX),
                preview,
            });
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.relative_path.cmp(&b.relative_path)));
        Ok(out)
    }

    pub fn list_skill_names(&self) -> Vec<String> {
        let Ok(skills_dir) = self.resolve_scoped_path(Some(SKILLS_DIR)) else {
            return Vec::new();
        };
        let Ok(rd) = std::fs::read_dir(&skills_dir) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                names.push(name);
            }
        }
        names.sort();
        names
    }
}

pub fn sanitize_slug(input: &str, fallback: &str, max_len: usize) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            last_dash = false;
        } else if !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= max_len {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

fn derive_note_title(note: &str) -> String {
    let first = note.lines().next().unwrap_or("memory note").trim();
    let cleaned = first.trim_start_matches('#').trim();
    if cleaned.is_empty() {
        "memory note".to_string()
    } else {
        trim_search_line(cleaned, 60)
    }
}

fn next_unique_note_path(dir: &Path, date_prefix: &str, slug: &str) -> PathBuf {
    let base = dir.join(format!("{}-{}.md", date_prefix, slug));
    if !base.exists() {
        return base;
    }
    for idx in 2..=999u32 {
        let candidate = dir.join(format!("{}-{}-{}.md", date_prefix, slug, idx));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!(
        "{}-{}-{}.md",
        date_prefix,
        slug,
        uuid::Uuid::new_v4().simple()
    ))
}

fn trim_search_line(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_blocks_traversal_hidden_and_writes_ad_hoc_notes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backend = LocalMemoriesBackend::from_root(dir.path());

        assert!(backend.resolve_scoped_path(Some("../escape")).is_err());
        assert!(backend.resolve_scoped_path(Some(".git/HEAD")).is_err());
        assert!(backend.resolve_scoped_path(Some("extensions/.hidden/a.md")).is_err());

        let added = backend
            .add_ad_hoc_note(Some("Chinese Reply Preference"), "Always answer in Chinese with sk-ant-secret1234567890", None)
            .expect("add note");
        assert!(added.path.starts_with("extensions/ad_hoc/notes/"));

        let read = backend.read(&added.path, None, None, None).expect("read note");
        assert!(read.content.contains("[REDACTED]"));
        assert!(!read.content.contains("sk-ant-secret1234567890"));

        let search = backend.search("Chinese", None, None, None).expect("search");
        assert_eq!(search.matches.len(), 2);
        assert_eq!(search.matches[0].path, added.path);

        backend.delete_ad_hoc_note(&added.path).expect("delete note");
        assert!(backend.list_ad_hoc_notes().expect("notes").is_empty());
    }
}

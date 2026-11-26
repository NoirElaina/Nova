//! 记忆引用标签 `<nova-mem-citation>` 解析、流式过滤与正文剥离。

use std::collections::HashSet;

const CITATION_OPEN: &str = "<nova-mem-citation>";
const CITATION_CLOSE: &str = "</nova-mem-citation>";
const ENTRIES_OPEN: &str = "<citation_entries>";
const ENTRIES_CLOSE: &str = "</citation_entries>";
const IDS_OPEN: &str = "<rollout_ids>";
const IDS_CLOSE: &str = "</rollout_ids>";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedMemoryCitations {
    pub citations: Vec<String>,
    pub rollout_ids: Vec<String>,
}

    /// 从助手完整输出中解析 `<nova-mem-citation>` 引用条目与关联 `rollout_ids`。
    pub fn parse_memory_citations(text: &str) -> ParsedMemoryCitations {
    let mut out = ParsedMemoryCitations::default();
    let mut seen_ids = HashSet::new();
    let mut cursor = text;

    while let Some(start) = cursor.find(CITATION_OPEN) {
        let after_open = &cursor[start + CITATION_OPEN.len()..];
        let Some(end) = after_open.find(CITATION_CLOSE) else {
            break;
        };
        let block = &after_open[..end];

        if let Some(entries_block) = extract_tag_inner(block, ENTRIES_OPEN, ENTRIES_CLOSE) {
            for line in entries_block.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    out.citations.push(trimmed.to_string());
                }
            }
        }
        if let Some(ids_block) = extract_tag_inner(block, IDS_OPEN, IDS_CLOSE) {
            for line in ids_block.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && seen_ids.insert(trimmed.to_string()) {
                    out.rollout_ids.push(trimmed.to_string());
                }
            }
        }

        cursor = &after_open[end + CITATION_CLOSE.len()..];
    }

    out
}

fn extract_tag_inner<'a>(source: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = source.find(open)?;
    let after_open = &source[start + open.len()..];
    let end = after_open.find(close)?;
    Some(&after_open[..end])
}

/// 从展示或持久化文本中剥除闭合的 `<nova-mem-citation>...</nova-mem-citation>` 标签块。
pub fn strip_memory_citations(text: &str) -> String {
    if !text.contains(CITATION_OPEN) {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(CITATION_OPEN) {
        let prefix = &rest[..start];
        let after_open = &rest[start + CITATION_OPEN.len()..];
        if let Some(end) = after_open.find(CITATION_CLOSE) {
            out.push_str(prefix.trim_end_matches(['\r', '\n']));
            let tail = &after_open[end + CITATION_CLOSE.len()..];
            if !tail.trim().is_empty() && !out.is_empty() && !tail.starts_with('\n') {
                out.push('\n');
            }
            rest = tail;
        } else {
            out.push_str(rest);
            return out;
        }
    }
    out.push_str(rest);
    out.trim_end_matches(['\r', '\n']).to_string()
}

/// 流式文本增量过滤器：静默吞掉 `<nova-mem-citation>...</nova-mem-citation>`，
/// 同时对普通 `<...>` 文本（如 HTML/泛型）零延迟放行。
#[derive(Debug, Default)]
pub struct CitationStreamFilter {
    pending: String,
    inside_citation: bool,
    skip_trailing_newlines: bool,
}

impl CitationStreamFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 输入一段流式 `TextDelta`，返回应当发往前端的可见片段。
    pub fn push(&mut self, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        let mut emit = String::new();
        for ch in chunk.chars() {
            if self.skip_trailing_newlines {
                if ch == '\r' || ch == '\n' {
                    continue;
                }
                self.skip_trailing_newlines = false;
            }
            self.pending.push(ch);
            if self.inside_citation {
                if self.pending.ends_with(CITATION_CLOSE) {
                    self.pending.clear();
                    self.inside_citation = false;
                    self.skip_trailing_newlines = true;
                } else if self.pending.len() > CITATION_CLOSE.len() * 2 {
                    // 仅保留尾部足以匹配闭合标签的长度，避免长引用块占用多余缓冲。
                    let keep_from = self
                        .pending
                        .char_indices()
                        .rev()
                        .nth(CITATION_CLOSE.len())
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    self.pending.drain(..keep_from);
                }
                continue;
            }

            if self.pending == CITATION_OPEN {
                self.pending.clear();
                self.inside_citation = true;
                // 顺手剥离紧贴在引用标签前且还没来得及发射的空白是不存在的，标签本身已吞掉。
                continue;
            }

            if CITATION_OPEN.starts_with(&self.pending) {
                continue;
            }

            // 当前缓冲不可能是 `<nova-mem-citation>` 前缀：
            // 将最后一个 `<` 之前的安全文本立即放行，仅保留尾部可能起头的新 `<`。
            if let Some(last_lt) = self.pending.rfind('<') {
                if last_lt > 0 {
                    emit.push_str(&self.pending[..last_lt]);
                    self.pending.drain(..last_lt);
                }
                if !CITATION_OPEN.starts_with(&self.pending) {
                    emit.push_str(&self.pending);
                    self.pending.clear();
                }
            } else {
                emit.push_str(&self.pending);
                self.pending.clear();
            }
        }
        emit
    }

    /// 流结束时释放未闭合的非引用残余缓冲。
    pub fn finish(&mut self) -> String {
        if self.inside_citation {
            self.pending.clear();
            self.inside_citation = false;
            return String::new();
        }
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_strips_citations() {
        let raw = "Done checking build.\n\n<nova-mem-citation>\n<citation_entries>\nrollout_summaries/2026-demo.md:1-5|note=[build command]\n</citation_entries>\n<rollout_ids>\nconv-123\nconv-123\nconv-456\n</rollout_ids>\n</nova-mem-citation>\n";
        let parsed = parse_memory_citations(raw);
        assert_eq!(
            parsed.citations,
            vec!["rollout_summaries/2026-demo.md:1-5|note=[build command]"]
        );
        assert_eq!(parsed.rollout_ids, vec!["conv-123", "conv-456"]);
        assert_eq!(strip_memory_citations(raw), "Done checking build.");
    }

    #[test]
    fn stream_filter_hides_citation_across_arbitrary_chunks() {
        let full = "Answer with Vec<String> ok.\n\n<nova-mem-citation>\n<rollout_ids>\nid-1\n</rollout_ids>\n</nova-mem-citation>\n";
        let mut filter = CitationStreamFilter::new();
        let mut out = String::new();
        for piece in full.as_bytes().chunks(3) {
            let s = std::str::from_utf8(piece).unwrap_or("");
            out.push_str(&filter.push(s));
        }
        out.push_str(&filter.finish());
        assert_eq!(out, "Answer with Vec<String> ok.\n\n");
    }
}

use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::capabilities::memory_dir;
use crate::agent::capabilities::memory_dir::store::{
    LocalMemoriesBackend, MAX_LIST_RESULTS, MAX_SEARCH_MATCHES_PER_FILE, MAX_SEARCH_RESULTS,
};
use crate::agent::tools::{
    app_tool, AppExecuteFuture, ToolDisclosure, ToolFailure, ToolOutcome, ToolRegistration,
};
use crate::core::Core;
use crate::provider::types::Tool;

pub(super) fn all_registrations() -> Vec<ToolRegistration> {
    vec![
        app_tool(list_tool, exec_list_boxed, true, None, ToolDisclosure::Core),
        app_tool(read_tool, exec_read_boxed, true, None, ToolDisclosure::Core),
        app_tool(search_tool, exec_search_boxed, true, None, ToolDisclosure::Core),
        app_tool(
            add_note_tool,
            exec_add_note_boxed,
            false,
            None,
            ToolDisclosure::Core,
        ),
    ]
}

fn list_tool() -> Tool {
    Tool {
        name: "memory_list".into(),
        description: "List immediate files and directories under a relative path in the Nova memories store (excluding hidden directories like .git).".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative directory path inside memories root (omit or pass \".\" for root)."
                },
                "cursor": {
                    "type": "string",
                    "description": "Pagination cursor returned by a previous memory_list call."
                },
                "max_results": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIST_RESULTS,
                    "description": "Maximum number of entries to return."
                }
            }
        }),
    }
}

fn read_tool() -> Tool {
    Tool {
        name: "memory_read".into(),
        description: "Read a Nova memory file by relative path inside the memories store (e.g. \"MEMORY.md\", \"rollout_summaries/<file>.md\", \"extensions/ad_hoc/notes/<file>.md\"), with optional 1-indexed line_offset and max_lines.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative file path inside the memories store."
                },
                "line_offset": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-indexed line number to start reading from (default 1)."
                },
                "max_lines": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Maximum number of lines to return."
                }
            },
            "required": ["path"]
        }),
    }
}

fn search_tool() -> Tool {
    Tool {
        name: "memory_search".into(),
        description: "Search across files in the Nova memories store using case-insensitive substring matching, returning matching file paths, line numbers, and snippets.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Non-empty search query string."
                },
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional list of relative directory/file paths inside memories root to restrict the search."
                },
                "max_results": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_SEARCH_RESULTS,
                    "description": "Maximum total matches to return."
                },
                "max_matches_per_file": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_SEARCH_MATCHES_PER_FILE,
                    "description": "Maximum matches per file."
                }
            },
            "required": ["query"]
        }),
    }
}

fn add_note_tool() -> Tool {
    Tool {
        name: "memory_add_ad_hoc_note".into(),
        description: "Write an explicit durable ad-hoc memory note under extensions/ad_hoc/notes/ ONLY when the user explicitly asks to remember, forget, or correct a preference/fact. Consolidation will apply it into global memory.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Optional short title describing the memory update."
                },
                "note": {
                    "type": "string",
                    "description": "Concise Markdown note stating what should be remembered, forgotten, or corrected."
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional tags for categorization."
                }
            },
            "required": ["note"]
        }),
    }
}

#[derive(Deserialize)]
struct ListArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    max_results: Option<usize>,
}

#[derive(Deserialize)]
struct ReadArgs {
    path: String,
    #[serde(default)]
    line_offset: Option<usize>,
    #[serde(default)]
    max_lines: Option<usize>,
}

#[derive(Deserialize)]
struct SearchArgs {
    query: String,
    #[serde(default)]
    paths: Option<Vec<String>>,
    #[serde(default)]
    max_results: Option<usize>,
    #[serde(default)]
    max_matches_per_file: Option<usize>,
}

#[derive(Deserialize)]
struct AddNoteArgs {
    #[serde(default)]
    title: Option<String>,
    note: String,
    #[serde(default)]
    tags: Option<Vec<String>>,
}

fn json_outcome<T: serde::Serialize>(val: &T) -> Result<ToolOutcome, ToolFailure> {
    let serialized = serde_json::to_string_pretty(val)
        .map_err(|e| ToolFailure::new(format!("failed to serialize memory output: {}", e)))?;
    Ok(ToolOutcome::text(serialized))
}

fn exec_list_boxed(core: Core, _conv: Option<String>, input: Value) -> AppExecuteFuture {
    Box::pin(async move {
        let args: ListArgs = serde_json::from_value(input)
            .map_err(|e| ToolFailure::invalid_input(format!("invalid memory_list args: {}", e)))?;
        let backend = LocalMemoriesBackend::from_root(memory_dir::memory_root(&core));
        let out = backend
            .list(args.path.as_deref(), args.cursor.as_deref(), args.max_results)
            .map_err(ToolFailure::new)?;
        json_outcome(&out)
    })
}

fn exec_read_boxed(core: Core, _conv: Option<String>, input: Value) -> AppExecuteFuture {
    Box::pin(async move {
        let args: ReadArgs = serde_json::from_value(input)
            .map_err(|e| ToolFailure::invalid_input(format!("invalid memory_read args: {}", e)))?;
        let backend = LocalMemoriesBackend::from_root(memory_dir::memory_root(&core));
        let out = backend
            .read(&args.path, args.line_offset, args.max_lines, None)
            .map_err(ToolFailure::new)?;
        json_outcome(&out)
    })
}

fn exec_search_boxed(core: Core, _conv: Option<String>, input: Value) -> AppExecuteFuture {
    Box::pin(async move {
        let args: SearchArgs = serde_json::from_value(input)
            .map_err(|e| ToolFailure::invalid_input(format!("invalid memory_search args: {}", e)))?;
        let backend = LocalMemoriesBackend::from_root(memory_dir::memory_root(&core));
        let out = backend
            .search(
                &args.query,
                args.paths.as_deref(),
                args.max_results,
                args.max_matches_per_file,
            )
            .map_err(ToolFailure::new)?;
        json_outcome(&out)
    })
}

fn exec_add_note_boxed(core: Core, _conv: Option<String>, input: Value) -> AppExecuteFuture {
    Box::pin(async move {
        let args: AddNoteArgs = serde_json::from_value(input).map_err(|e| {
            ToolFailure::invalid_input(format!("invalid memory_add_ad_hoc_note args: {}", e))
        })?;
        let out = memory_dir::add_ad_hoc_note_and_mark_dirty(
            &core,
            args.title.as_deref(),
            &args.note,
            args.tags.as_deref(),
        )
        .await
        .map_err(ToolFailure::new)?;
        json_outcome(&out)
    })
}

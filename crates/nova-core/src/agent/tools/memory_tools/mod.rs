//! 全局记忆分级检索与便签工具组：`memory_list` / `memory_read` / `memory_search` / `memory_add_ad_hoc_note`。

mod tools;

use crate::agent::tools::ToolRegistration;

pub(crate) fn registrations() -> Vec<ToolRegistration> {
    tools::all_registrations()
}

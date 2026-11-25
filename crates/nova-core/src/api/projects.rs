use crate::agent::session::projects;
use crate::agent::utils::error_event::report_backend_result;

pub use crate::agent::session::types::{ProjectKind, ProjectMeta};

pub async fn list_projects(core: &crate::core::Core) -> Result<Vec<ProjectMeta>, String> {
    report_backend_result(
        core,
        "command.projects.list_projects",
        projects::list_projects(core).await,
        None,
    )
}

pub async fn create_project(
    core: &crate::core::Core,
    name: Option<String>,
    kind: ProjectKind,
    path: String,
    ssh_host_id: Option<String>,
) -> Result<ProjectMeta, String> {
    report_backend_result(
        core,
        "command.projects.create_project",
        projects::create_project(core, name, kind, path, ssh_host_id).await,
        None,
    )
}

pub async fn update_project(
    core: &crate::core::Core,
    project_id: String,
    name: Option<String>,
    pinned: Option<bool>,
) -> Result<ProjectMeta, String> {
    report_backend_result(
        core,
        "command.projects.update_project",
        projects::update_project(core, &project_id, name, pinned).await,
        None,
    )
}

pub async fn delete_project(
    core: &crate::core::Core,
    project_id: String,
    delete_conversations: bool,
) -> Result<(), String> {
    let outcome = async {
        if delete_conversations {
            let conv_ids = projects::collect_project_conversation_ids(core, &project_id).await?;
            for conv_id in conv_ids {
                crate::api::history::delete_conversation(core, conv_id).await?;
            }
            projects::delete_project_row(core, &project_id).await?;
        } else {
            projects::unbind_and_delete_project(core, &project_id).await?;
        }
        Ok::<(), String>(())
    }
    .await;

    report_backend_result(core, "command.projects.delete_project", outcome, None)
}

//! 会话记忆并发提取器：从历史对话流结构化抽取可复用摘要与主题标签并落盘。

use std::sync::Arc;

use serde::Deserialize;
use sqlx::SqlitePool;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::agent::capabilities::threat_patterns::scan_for_threats;
use crate::core::Core;
use crate::provider::client::LlmClient;
use nova_protocol::redact::{redact_secrets, truncate_utf8};

use super::pipeline_state::{
    claim_stage1_jobs_for_startup, mark_stage1_job_failed, mark_stage1_job_skipped_empty,
    mark_stage1_job_succeeded, ClaimedStage1Job, STAGE1_CONCURRENCY_LIMIT,
    STAGE1_THREAD_SCAN_LIMIT,
};
use super::prompts::{build_stage_one_input, stage_one_system_prompt, MemoryPipelineVersion};
use super::transcript::build_rollout_input_from_history;

const STAGE_ONE_MAX_OUTPUT_TOKENS: u32 = 4_096;
const STAGE_ONE_V2_SUMMARY_MAX_BYTES: usize = 9_000;

#[derive(Debug, Clone)]
pub struct StageOneExtracted {
    pub raw_memory: String,
    pub rollout_summary: String,
    pub rollout_slug: Option<String>,
}

#[derive(Deserialize)]
struct StageOneV1Json {
    #[serde(default)]
    raw_memory: String,
    #[serde(default)]
    rollout_summary: String,
    #[serde(default)]
    rollout_slug: Option<String>,
}

#[derive(Deserialize)]
struct StageOneV2Json {
    #[serde(default)]
    rollout_summary: String,
    #[serde(default)]
    rollout_slug: Option<String>,
}

fn strip_markdown_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or(rest);
        if let Some(body) = after_lang.strip_suffix("```") {
            return body.trim();
        }
    }
    trimmed
}

/// 解析模型返回的 Stage 1 JSON（兼容首尾偶发 markdown 代码围栏），并做脱敏与威胁扫描。
pub fn parse_stage_one_output(
    raw_text: &str,
    version: MemoryPipelineVersion,
) -> Result<Option<StageOneExtracted>, String> {
    let json_slice = strip_markdown_json_fence(raw_text);
    let (raw_memory, mut rollout_summary, rollout_slug) = match version {
        MemoryPipelineVersion::V1 => {
            let parsed: StageOneV1Json = serde_json::from_str(json_slice)
                .map_err(|e| format!("invalid Stage 1 V1 JSON output: {}", e))?;
            (
                redact_secrets(parsed.raw_memory.trim()),
                redact_secrets(parsed.rollout_summary.trim()),
                parsed
                    .rollout_slug
                    .map(|s| redact_secrets(s.trim()))
                    .filter(|s| !s.is_empty()),
            )
        }
        MemoryPipelineVersion::V2 => {
            let parsed: StageOneV2Json = serde_json::from_str(json_slice)
                .map_err(|e| format!("invalid Stage 1 V2 JSON output: {}", e))?;
            (
                String::new(),
                redact_secrets(parsed.rollout_summary.trim()),
                parsed
                    .rollout_slug
                    .map(|s| redact_secrets(s.trim()))
                    .filter(|s| !s.is_empty()),
            )
        }
    };

    if rollout_summary.is_empty() && raw_memory.is_empty() {
        return Ok(None);
    }

    if version == MemoryPipelineVersion::V2 && rollout_summary.len() > STAGE_ONE_V2_SUMMARY_MAX_BYTES {
        rollout_summary = truncate_utf8(&rollout_summary, STAGE_ONE_V2_SUMMARY_MAX_BYTES)
            .trim()
            .to_string();
    }

    let check_payload = format!(
        "{}\n{}\n{}",
        rollout_summary,
        raw_memory,
        rollout_slug.as_deref().unwrap_or("")
    );
    let findings = scan_for_threats(&check_payload, "strict");
    if !findings.is_empty() {
        return Err(format!(
            "Stage 1 output rejected by threat scanner: {}",
            findings.join(", ")
        ));
    }

    Ok(Some(StageOneExtracted {
        raw_memory,
        rollout_summary,
        rollout_slug,
    }))
}

/// 并发抽取尚未处理的历史空闲会话摘要，返回成功处理条数。
pub async fn run_stage_one_batch(
    core: &Core,
    pool: &SqlitePool,
    version: MemoryPipelineVersion,
    model_override: Option<&str>,
    skip_conversation_ids: &std::collections::HashSet<String>,
) -> Result<u32, String> {
    let settings = crate::services::settings::load_settings(core)?;
    let profile = settings.active_provider_profile();
    let effective_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&profile.model)
        .to_string();
    if effective_model.trim().is_empty() || profile.base_url.trim().is_empty() {
        return Ok(0);
    }

    let context_window =
        crate::services::settings::context_window_for_model(&settings, &effective_model);

    let claimed = claim_stage1_jobs_for_startup(
        pool,
        STAGE1_THREAD_SCAN_LIMIT,
        skip_conversation_ids,
        STAGE1_THREAD_SCAN_LIMIT as usize,
    )
    .await?;

    if claimed.is_empty() {
        return Ok(0);
    }

    let semaphore = Arc::new(Semaphore::new(STAGE1_CONCURRENCY_LIMIT));
    let mut tasks = JoinSet::new();
    let mut processed = 0u32;

    for job in claimed {
        let permit = semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| format!("stage1 semaphore closed: {}", e))?;
        let core_clone = core.clone();
        let pool_clone = pool.clone();
        let model_name = effective_model.clone();

        tasks.spawn(async move {
            let _permit = permit;
            process_single_stage1_job(
                &core_clone,
                &pool_clone,
                job,
                version,
                &model_name,
                context_window,
            )
            .await
        });
    }

    while let Some(res) = tasks.join_next().await {
        match res {
            Ok(Ok(true)) => processed = processed.saturating_add(1),
            Ok(Ok(false)) => {}
            Ok(Err(err)) => tracing::warn!(error = %err, "Stage 1 memory job failed"),
            Err(join_err) => tracing::warn!(error = %join_err, "Stage 1 worker task panicked"),
        }
    }

    Ok(processed)
}

async fn process_single_stage1_job(
    core: &Core,
    pool: &SqlitePool,
    job: ClaimedStage1Job,
    version: MemoryPipelineVersion,
    model_name: &str,
    context_window: u32,
) -> Result<bool, String> {
    let rollout = match build_rollout_input_from_history(
        core,
        &job.conversation_id,
        job.workspace_path.as_deref(),
        context_window,
    )
    .await
    {
        Ok(Some(input)) => input,
        Ok(None) => {
            mark_stage1_job_skipped_empty(
                pool,
                &job.conversation_id,
                &job.ownership_token,
                job.source_updated_at,
            )
            .await?;
            return Ok(false);
        }
        Err(err) => {
            let _ = mark_stage1_job_failed(pool, &job.conversation_id, &job.ownership_token, &err).await;
            return Err(err);
        }
    };

    let sys_prompt = stage_one_system_prompt(version);
    let user_prompt = build_stage_one_input(
        version,
        &format!("session/{}", job.conversation_id),
        &rollout.cwd,
        rollout.git_branch.as_deref(),
        &rollout.rendered_contents,
    );

    let mut client = match LlmClient::new(core) {
        Ok(c) => c,
        Err(err) => {
            let _ = mark_stage1_job_failed(pool, &job.conversation_id, &job.ownership_token, &err).await;
            return Err(err);
        }
    };

    let completion = match client
        .complete_text_with_options(
            core,
            sys_prompt,
            &user_prompt,
            Some(model_name),
            STAGE_ONE_MAX_OUTPUT_TOKENS,
        )
        .await
    {
        Ok(c) => c,
        Err(err) => {
            let _ = mark_stage1_job_failed(pool, &job.conversation_id, &job.ownership_token, &err).await;
            return Err(err);
        }
    };

    let _ = crate::provider::token_usage_log::log_token_usage(
        core,
        Some(&job.conversation_id),
        &completion.model,
        Some(&completion.provider),
        completion.input_tokens,
        completion.output_tokens,
        0,
        0,
        None,
        Some("memory_stage1"),
    )
    .await;

    let parsed = match parse_stage_one_output(&completion.text, version) {
        Ok(Some(out)) => out,
        Ok(None) => {
            mark_stage1_job_skipped_empty(
                pool,
                &job.conversation_id,
                &job.ownership_token,
                job.source_updated_at,
            )
            .await?;
            return Ok(false);
        }
        Err(err) => {
            let _ = mark_stage1_job_failed(pool, &job.conversation_id, &job.ownership_token, &err).await;
            return Err(err);
        }
    };

    mark_stage1_job_succeeded(
        pool,
        &job.conversation_id,
        &job.ownership_token,
        job.source_updated_at,
        &parsed.raw_memory,
        &parsed.rollout_summary,
        parsed.rollout_slug.as_deref(),
    )
    .await?;

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_v2_and_empty_noop() {
        let fenced = "```json\n{\"rollout_summary\": \"Fixed bug with cargo\", \"rollout_slug\": \"cargo-fix\"}\n```";
        let out = parse_stage_one_output(fenced, MemoryPipelineVersion::V2)
            .expect("parse ok")
            .expect("non-empty");
        assert_eq!(out.rollout_summary, "Fixed bug with cargo");
        assert_eq!(out.rollout_slug.as_deref(), Some("cargo-fix"));

        let noop = "{\"rollout_summary\":\"\",\"rollout_slug\":\"\"}";
        assert!(parse_stage_one_output(noop, MemoryPipelineVersion::V2)
            .expect("parse ok")
            .is_none());
    }
}

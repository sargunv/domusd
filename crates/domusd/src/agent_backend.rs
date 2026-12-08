use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use domus_agent::{
    AgentAutonomy, BoxFuture, KernelBackend, RollbackOutcome, WriteConfigOutcome,
    apply_surgical_edit, unified_diff, validate_declarative_rel_path,
};
use domus_core::{
    DiscoveredDevice, DomusConfig, DriverHealth, EntityView, ExplainReport, GitMode, KernelEvent,
    LeasePriority, TraceSpan, TraitValue,
};
use domus_starlark::{ScriptEngine, simulate};
use domus_store::{ConfigProposalRecord, ConfigProposalStatus};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config_git::{commit_whitelisted_path, rollback_latest_commit};
use crate::runtime::KernelRuntime;

pub fn sha256_hex(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Reads an optional file, treating only `NotFound` as empty content and
/// propagating permission/UTF-8/other I/O errors.
fn read_file_or_empty(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

impl KernelRuntime {
    pub fn proposal_base_matches(&self, proposal: &ConfigProposalRecord) -> bool {
        let Ok(safe) = validate_declarative_rel_path(&proposal.path) else {
            return false;
        };
        let Ok(full) = resolve_safe_config_path(&self.config_dir, &safe) else {
            return false;
        };
        let Ok(current) = read_file_or_empty(&full) else {
            return false;
        };
        sha256_hex(&current) == proposal.base_sha256
    }

    pub async fn dismiss_config_proposal(
        &self,
        proposal_id: Uuid,
    ) -> Result<ConfigProposalRecord, ProposalApplyError> {
        let _mutation_guard = self.config_mutation_lock.lock().await;
        let proposal = self
            .store
            .get_config_proposal(proposal_id)
            .await
            .map_err(|e| ProposalApplyError::Internal(e.to_string()))?
            .ok_or(ProposalApplyError::NotFound)?;
        if proposal.status != ConfigProposalStatus::Pending {
            return Err(ProposalApplyError::Conflict(format!(
                "proposal is already {}",
                proposal.status.as_str()
            )));
        }
        let (updated, changed) = self
            .store
            .mark_config_proposal_dismissed(proposal_id)
            .await
            .map_err(|e| ProposalApplyError::Internal(e.to_string()))?
            .ok_or(ProposalApplyError::NotFound)?;
        if !changed {
            return Err(ProposalApplyError::Conflict(format!(
                "proposal is already {}",
                updated.status.as_str()
            )));
        }
        Ok(updated)
    }

    pub async fn apply_config_proposal(
        &self,
        proposal_id: Uuid,
    ) -> Result<(ConfigProposalRecord, WriteConfigOutcome), ProposalApplyError> {
        let _mutation_guard = self.config_mutation_lock.lock().await;
        let git_mode = {
            let st = self.state.read().await;
            st.config.git_mode
        };
        if git_mode == GitMode::Readonly {
            return Err(ProposalApplyError::Conflict(
                "configuration is mounted read-only; proposals cannot be applied".to_string(),
            ));
        }

        let proposal = self
            .store
            .get_config_proposal(proposal_id)
            .await
            .map_err(|e| ProposalApplyError::Internal(e.to_string()))?
            .ok_or(ProposalApplyError::NotFound)?;
        if proposal.status != ConfigProposalStatus::Pending {
            return Err(ProposalApplyError::Conflict(format!(
                "proposal is already {}",
                proposal.status.as_str()
            )));
        }
        let safe = validate_declarative_rel_path(&proposal.path)
            .map_err(|e| ProposalApplyError::BadRequest(e.to_string()))?;
        let live_target = resolve_safe_config_path(&self.config_dir, &safe)
            .map_err(|e| ProposalApplyError::BadRequest(e.to_string()))?;
        let current = read_file_or_empty(&live_target)
            .map_err(|e| ProposalApplyError::Internal(e.to_string()))?;
        if sha256_hex(&current) != proposal.base_sha256 {
            return Err(ProposalApplyError::Conflict(format!(
                "{} changed on disk since this proposal was created; open in Config to review and merge.",
                proposal.path
            )));
        }

        let outcome = self
            .write_config_file_locked(
                proposal.path.clone(),
                proposal.new_content.clone(),
                proposal.commit_message.clone(),
                AgentAutonomy::Direct,
            )
            .await
            .map_err(|e| ProposalApplyError::BadRequest(e.to_string()))?;
        if !outcome.applied {
            return Err(ProposalApplyError::Conflict(outcome.summary));
        }
        let (updated, changed) = self
            .store
            .mark_config_proposal_applied(proposal_id, outcome.commit_hash.as_deref())
            .await
            .map_err(|e| ProposalApplyError::Internal(e.to_string()))?
            .ok_or(ProposalApplyError::NotFound)?;
        if !changed {
            return Err(ProposalApplyError::Conflict(format!(
                "proposal transitioned to {} concurrently",
                updated.status.as_str()
            )));
        }
        Ok((updated, outcome))
    }

    async fn write_config_file_locked(
        &self,
        rel_path: String,
        content: String,
        commit_message: String,
        autonomy: AgentAutonomy,
    ) -> Result<WriteConfigOutcome> {
        let safe = validate_declarative_rel_path(&rel_path)?;

        // Verify target path does not traverse any symlinks even before staging.
        let live_target = resolve_safe_config_path(&self.config_dir, &safe)?;
        let old_content = read_file_or_empty(&live_target)?;
        if autonomy == AgentAutonomy::Propose && old_content == content {
            anyhow::bail!("{rel_path} already matches the proposed content; no changes to apply");
        }
        let diff_str = unified_diff(&rel_path, &old_content, &content, 2000);

        let git_mode = {
            let st = self.state.read().await;
            st.config.git_mode
        };

        // Stage a full copy of the declarative config dir into a temp
        // directory to validate TOML + Starlark + replay simulation BEFORE
        // touching live files.
        let stage_dir = std::env::temp_dir().join(format!("domusd-stage-{}", Uuid::now_v7()));
        copy_declarative_tree(&self.config_dir, &stage_dir)?;
        let staged_target = stage_dir.join(&safe);
        if let Some(parent) = staged_target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&staged_target, &content)?;

        let recent_events = match self
            .store
            .replay_events(Some(Utc::now() - Duration::hours(24)), None)
            .await
        {
            Ok(ev) => ev,
            Err(err) => {
                let _ = fs::remove_dir_all(&stage_dir);
                return Err(
                    anyhow::Error::from(err).context("loading 24h replay events for simulation")
                );
            }
        };

        let stage_dir_for_eval = stage_dir.clone();
        let validation_res = tokio::task::spawn_blocking(move || {
            let now = Utc::now();
            let cfg = DomusConfig::load_dir(&stage_dir_for_eval)?;
            ScriptEngine::validate_config(&cfg, now)?;
            let start = now - Duration::hours(24);
            let ticks: Vec<_> = (0..=24).map(|h| start + Duration::hours(h)).collect();
            let sim = simulate(&cfg, &recent_events, &ticks);
            Ok::<_, anyhow::Error>(sim)
        })
        .await?;

        let _ = fs::remove_dir_all(&stage_dir);
        let sim = validation_res?;
        if !sim.errors.is_empty() {
            anyhow::bail!("simulation produced script errors: {:?}", sim.errors);
        }

        if autonomy == AgentAutonomy::Propose {
            let base_sha = sha256_hex(&old_content);
            let proposal = self
                .store
                .create_config_proposal(
                    &rel_path,
                    &commit_message,
                    &old_content,
                    &content,
                    &base_sha,
                    sim.actions.len() as i64,
                )
                .await?;
            let summary = if git_mode == GitMode::Readonly {
                format!(
                    "Validated & simulated cleanly ({} actions over 24h); config is mounted read-only.",
                    sim.actions.len()
                )
            } else {
                format!(
                    "Validated & simulated cleanly ({} actions over 24h); ready for approval.",
                    sim.actions.len()
                )
            };
            return Ok(WriteConfigOutcome {
                applied: false,
                proposal_id: Some(proposal.id),
                path: rel_path,
                commit_message: Some(commit_message),
                commit_hash: None,
                simulation_actions: sim.actions.len(),
                simulation_errors: sim.errors,
                summary,
                diff: (!diff_str.is_empty()).then_some(diff_str),
                proposed_content: None,
            });
        }

        if git_mode == GitMode::Readonly {
            return Ok(WriteConfigOutcome {
                applied: false,
                proposal_id: None,
                path: rel_path,
                commit_message: Some(commit_message),
                commit_hash: None,
                simulation_actions: sim.actions.len(),
                simulation_errors: sim.errors,
                summary: format!(
                    "Validated & simulated cleanly ({} actions over 24h); not written because configuration is mounted read-only.",
                    sim.actions.len()
                ),
                diff: (!diff_str.is_empty()).then_some(diff_str),
                proposed_content: Some(content),
            });
        }

        if let Some(parent) = live_target.parent() {
            fs::create_dir_all(parent)?;
        }
        // Re-verify after ensuring parent directory exists.
        let live_target = resolve_safe_config_path(&self.config_dir, &safe)?;
        let prev_content = fs::read(&live_target).ok();
        fs::write(&live_target, &content)?;

        let apply_res: Result<Option<String>> = async {
            let commit_hash =
                commit_whitelisted_path(&self.config_dir, git_mode, &rel_path, &commit_message)?;
            self.reload_config_locked().await?;
            Ok(commit_hash)
        }
        .await;

        let commit_hash = match apply_res {
            Ok(hash) => hash,
            Err(err) => {
                // Restore previous on-disk state so disk and runtime stay in sync.
                if let Some(prev) = prev_content {
                    let _ = fs::write(&live_target, prev);
                } else {
                    let _ = fs::remove_file(&live_target);
                }
                return Err(err);
            }
        };

        Ok(WriteConfigOutcome {
            applied: true,
            proposal_id: None,
            path: rel_path,
            commit_message: Some(commit_message),
            commit_hash,
            simulation_actions: sim.actions.len(),
            simulation_errors: sim.errors,
            summary: format!(
                "Validated, simulated ({} actions over 24h), committed, and hot-reloaded.",
                sim.actions.len()
            ),
            diff: (!diff_str.is_empty()).then_some(diff_str),
            proposed_content: None,
        })
    }
}

#[derive(Debug)]
pub enum ProposalApplyError {
    NotFound,
    BadRequest(String),
    Conflict(String),
    Internal(String),
}

impl KernelBackend for KernelRuntime {
    fn list_entities(&self) -> BoxFuture<'_, (Vec<EntityView>, BTreeMap<String, String>)> {
        Box::pin(async move {
            let st = self.state.read().await;
            let entities = st.entity_views(Utc::now());
            let rooms = st
                .config
                .rooms
                .iter()
                .map(|(k, r)| (k.clone(), r.name.clone()))
                .collect();
            (entities, rooms)
        })
    }

    fn explain_entity(&self, entity_id: String) -> BoxFuture<'_, Option<ExplainReport>> {
        Box::pin(async move { self.explain_entity(&entity_id).await })
    }

    fn list_automations(&self) -> BoxFuture<'_, serde_json::Value> {
        Box::pin(async move {
            let st = self.state.read().await;
            let now = Utc::now();
            let mut writers_by_entity: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let automations: Vec<serde_json::Value> = st
                .config
                .automations
                .iter()
                .map(|a| {
                    let state = st.automation_states.get(&a.name);
                    let enabled = state.map(|s| s.enabled).unwrap_or(true);
                    let manifest = st
                        .automation_manifests
                        .get(&a.name)
                        .cloned()
                        .unwrap_or_default();
                    for target in &manifest.writes {
                        writers_by_entity
                            .entry(target.clone())
                            .or_default()
                            .push(a.name.clone());
                    }
                    let scheduled = manifest.is_deterministic_schedule(&st.config);
                    let upcoming = if enabled {
                        st.schedule_plans
                            .get(&a.name)
                            .map(|p| p.upcoming.as_slice())
                            .unwrap_or(&[])
                    } else {
                        &[]
                    };
                    let summary: String = a
                        .source
                        .lines()
                        .take_while(|l| {
                            let t = l.trim();
                            t.starts_with('#') || t.is_empty()
                        })
                        .filter_map(|l| l.trim().strip_prefix('#').map(|s| s.trim()))
                        .collect::<Vec<_>>()
                        .join(" ");
                    serde_json::json!({
                        "name": a.name,
                        "path": a.path,
                        "summary": (!summary.is_empty()).then_some(summary),
                        "enabled": enabled,
                        "scheduled": scheduled,
                        "clock": manifest.clock,
                        "on": manifest.on,
                        "reads": manifest.reads,
                        "writes": manifest.writes,
                        "upcoming": upcoming,
                    })
                })
                .collect();

            let shared_write_targets: Vec<serde_json::Value> = writers_by_entity
                .into_iter()
                .filter(|(_, autos)| autos.len() > 1)
                .map(|(entity_id, automations)| {
                    serde_json::json!({
                        "entity_id": entity_id,
                        "automations": automations,
                    })
                })
                .collect();

            let active_overrides: Vec<serde_json::Value> = st
                .entity_views(now)
                .into_iter()
                .filter_map(|e| {
                    if e.automation_wants.is_empty() {
                        return None;
                    }
                    let override_lease = e
                        .active_leases
                        .iter()
                        .find(|l| l.priority > domus_core::LeasePriority::Automation)?;
                    let auto_lease = e
                        .active_leases
                        .iter()
                        .find(|l| l.priority == domus_core::LeasePriority::Automation);
                    Some(serde_json::json!({
                        "entity_id": e.id,
                        "entity_name": e.name,
                        "override_owner": override_lease.owner,
                        "override_priority": override_lease.priority,
                        "override_reason": override_lease.reason,
                        "override_expires_at": override_lease.expires_at,
                        "automation_owner": auto_lease.map(|l| l.owner.as_str()),
                        "automation_wants": e.automation_wants,
                    }))
                })
                .collect();

            serde_json::json!({
                "automations": automations,
                "shared_write_targets": shared_write_targets,
                "active_overrides": active_overrides,
            })
        })
    }

    fn list_drivers(&self) -> BoxFuture<'_, Vec<DriverHealth>> {
        Box::pin(async move { self.list_drivers().await })
    }

    fn list_discovery(&self) -> BoxFuture<'_, Vec<DiscoveredDevice>> {
        Box::pin(async move { self.list_discovery().await })
    }

    fn list_events(
        &self,
        entity_id: Option<String>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<KernelEvent>>> {
        Box::pin(async move {
            Ok(self
                .store
                .list_events(entity_id.as_deref(), None, limit)
                .await?)
        })
    }

    fn list_traces(
        &self,
        entity_id: Option<String>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<TraceSpan>>> {
        Box::pin(async move { Ok(self.store.list_traces(entity_id.as_deref(), limit).await?) })
    }

    fn list_config_files(&self) -> BoxFuture<'_, Result<Vec<String>>> {
        Box::pin(async move {
            let mut files = Vec::new();
            let root_toml = self.config_dir.join("domusd.toml");
            if is_regular_non_symlink(&root_toml) {
                files.push("domusd.toml".to_string());
            }
            for (sub, ext) in [
                ("topology", "toml"),
                ("automations", "star"),
                ("dashboards", "star"),
            ] {
                let dir = self.config_dir.join(sub);
                if !is_dir_non_symlink(&dir) {
                    continue;
                }
                if let Ok(rd) = fs::read_dir(&dir) {
                    for entry in rd.flatten() {
                        let p = entry.path();
                        if is_regular_non_symlink(&p)
                            && p.extension().is_some_and(|e| e == ext)
                            && let Some(name) = p.file_name().and_then(|n| n.to_str())
                        {
                            files.push(format!("{sub}/{name}"));
                        }
                    }
                }
            }
            files.sort();
            Ok(files)
        })
    }

    fn read_config_file(&self, rel_path: String) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let safe = validate_declarative_rel_path(&rel_path)?;
            let full = resolve_safe_config_path(&self.config_dir, &safe)?;
            fs::read_to_string(&full).with_context(|| format!("reading {rel_path}"))
        })
    }

    fn write_config_file(
        &self,
        rel_path: String,
        content: String,
        commit_message: String,
        autonomy: AgentAutonomy,
    ) -> BoxFuture<'_, Result<WriteConfigOutcome>> {
        Box::pin(async move {
            let _mutation_guard = self.config_mutation_lock.lock().await;
            self.write_config_file_locked(rel_path, content, commit_message, autonomy)
                .await
        })
    }

    fn edit_config_file(
        &self,
        rel_path: String,
        old_text: String,
        new_text: String,
        commit_message: String,
        autonomy: AgentAutonomy,
    ) -> BoxFuture<'_, Result<WriteConfigOutcome>> {
        Box::pin(async move {
            let safe = validate_declarative_rel_path(&rel_path)?;
            let _mutation_guard = self.config_mutation_lock.lock().await;
            let live_target = resolve_safe_config_path(&self.config_dir, &safe)?;
            let current =
                fs::read_to_string(&live_target).with_context(|| format!("reading {rel_path}"))?;
            let updated = apply_surgical_edit(&current, &old_text, &new_text)?;
            self.write_config_file_locked(rel_path, updated, commit_message, autonomy)
                .await
        })
    }

    fn acquire_agent_lease(
        &self,
        entity_id: String,
        desired: TraitValue,
        reason: String,
        ttl_seconds: Option<i64>,
        autonomy: AgentAutonomy,
    ) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            if autonomy != AgentAutonomy::Direct {
                anyhow::bail!("acquire_lease is disabled in propose autonomy mode");
            }
            let outcome = self
                .acquire_lease_api(
                    &entity_id,
                    "agent:steward".to_string(),
                    LeasePriority::Agent,
                    desired,
                    reason,
                    ttl_seconds,
                )
                .await?;
            let mut summary = format!(
                "acquired agent lease on {entity_id} (events={}, commands={}, trace_id={})",
                outcome.events_recorded, outcome.commands_emitted, outcome.trace_id
            );
            for failure in &outcome.command_failures {
                summary.push_str(&format!(
                    "\nthe {} driver couldn't deliver the command to {}: {}",
                    failure.driver, failure.entity_id, failure.error
                ));
            }
            Ok(summary)
        })
    }

    fn rollback_config(&self, autonomy: AgentAutonomy) -> BoxFuture<'_, Result<RollbackOutcome>> {
        Box::pin(async move {
            if autonomy != AgentAutonomy::Direct {
                anyhow::bail!("rollback_config is disabled in propose autonomy mode");
            }
            let _mutation_guard = self.config_mutation_lock.lock().await;
            let mode = {
                let st = self.state.read().await;
                st.config.git_mode
            };
            let (reverted, message, head_commit) = rollback_latest_commit(&self.config_dir, mode)?;
            if reverted {
                self.reload_config_locked().await?;
            }
            Ok(RollbackOutcome {
                reverted,
                message,
                head_commit,
            })
        })
    }

    fn get_proposal_status(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Option<(ConfigProposalStatus, Option<String>)>> {
        Box::pin(async move {
            self.store
                .get_config_proposal(id)
                .await
                .ok()
                .flatten()
                .map(|p| (p.status, p.commit_hash))
        })
    }
}

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

fn is_dir_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false)
}

/// Resolves `safe_rel` inside `config_dir`, rejecting any symlink along the
/// path or any canonical resolution outside `config_dir`.
pub fn resolve_safe_config_path(config_dir: &Path, safe_rel: &Path) -> Result<PathBuf> {
    let canonical_root = fs::canonicalize(config_dir)
        .with_context(|| format!("canonicalizing {}", config_dir.display()))?;
    let mut cur = canonical_root.clone();
    for comp in safe_rel.components() {
        let seg = match comp {
            std::path::Component::Normal(s) => s,
            _ => anyhow::bail!("invalid path component in {}", safe_rel.display()),
        };
        cur.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            anyhow::bail!(
                "refusing to follow symlink inside config directory: {}",
                safe_rel.display()
            );
        }
    }
    if cur.exists() {
        let canonical = fs::canonicalize(&cur)?;
        if !canonical.starts_with(&canonical_root) {
            anyhow::bail!(
                "resolved path escapes config directory: {}",
                safe_rel.display()
            );
        }
    } else if let Some(parent) = cur.parent()
        && parent.exists()
    {
        let canonical_parent = fs::canonicalize(parent)?;
        if !canonical_parent.starts_with(&canonical_root) {
            anyhow::bail!(
                "resolved parent escapes config directory: {}",
                safe_rel.display()
            );
        }
    }
    Ok(cur)
}

fn copy_declarative_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    let root_toml = src.join("domusd.toml");
    if is_regular_non_symlink(&root_toml) {
        fs::copy(&root_toml, dst.join("domusd.toml"))?;
    }
    for sub in ["topology", "automations", "dashboards"] {
        let sdir = src.join(sub);
        if is_dir_non_symlink(&sdir) {
            let ddir = dst.join(sub);
            fs::create_dir_all(&ddir)?;
            for entry in fs::read_dir(&sdir)? {
                let entry = entry?;
                if entry.file_type()?.is_symlink() {
                    continue;
                }
                let p = entry.path();
                if entry.file_type()?.is_file() {
                    fs::copy(&p, ddir.join(entry.file_name()))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape_in_config_dir() {
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!("domusd-sym-test-{}", Uuid::now_v7()));
        let cfg = base.join("cfg");
        let outside = base.join("outside");
        fs::create_dir_all(cfg.join("automations")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "nope").unwrap();

        // File symlink inside automations/
        symlink(
            outside.join("secret.txt"),
            cfg.join("automations/leak.star"),
        )
        .unwrap();
        let rel = validate_declarative_rel_path("automations/leak.star").unwrap();
        assert!(resolve_safe_config_path(&cfg, &rel).is_err());

        // Directory symlink for dashboards/
        symlink(&outside, cfg.join("dashboards")).unwrap();
        let rel_dir = validate_declarative_rel_path("dashboards/home.star").unwrap();
        assert!(resolve_safe_config_path(&cfg, &rel_dir).is_err());

        // Normal file path succeeds.
        let ok_rel = validate_declarative_rel_path("automations/ok.star").unwrap();
        assert!(resolve_safe_config_path(&cfg, &ok_rel).is_ok());

        let _ = fs::remove_dir_all(&base);
    }
}

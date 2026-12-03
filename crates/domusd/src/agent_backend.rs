use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use domus_agent::{
    AgentAutonomy, BoxFuture, KernelBackend, RollbackOutcome, WriteConfigOutcome,
    validate_declarative_rel_path,
};
use domus_core::{
    DiscoveredDevice, DomusConfig, DriverHealth, EntityView, ExplainReport, GitMode, KernelEvent,
    LeasePriority, TraceSpan, TraitValue,
};
use domus_starlark::{ScriptEngine, simulate};
use uuid::Uuid;

use crate::config_git::{commit_whitelisted_path, rollback_latest_commit};
use crate::runtime::KernelRuntime;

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
            let safe = validate_declarative_rel_path(&rel_path)?;
            let _mutation_guard = self.config_mutation_lock.lock().await;

            // Verify target path does not traverse any symlinks even before staging.
            let live_target = resolve_safe_config_path(&self.config_dir, &safe)?;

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
                    return Err(anyhow::Error::from(err)
                        .context("loading 24h replay events for simulation"));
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

            if autonomy == AgentAutonomy::Propose || git_mode == GitMode::Readonly {
                return Ok(WriteConfigOutcome {
                    applied: false,
                    path: rel_path,
                    commit_hash: None,
                    simulation_actions: sim.actions.len(),
                    simulation_errors: sim.errors,
                    summary: format!(
                        "Validated & simulated cleanly ({} actions over 24h); not written because autonomy={autonomy:?}, git_mode={git_mode:?}.",
                        sim.actions.len()
                    ),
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
                let commit_hash = commit_whitelisted_path(
                    &self.config_dir,
                    git_mode,
                    &rel_path,
                    &commit_message,
                )?;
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
                path: rel_path,
                commit_hash,
                simulation_actions: sim.actions.len(),
                simulation_errors: sim.errors,
                summary: format!(
                    "Validated, simulated ({} actions over 24h), committed, and hot-reloaded.",
                    sim.actions.len()
                ),
                proposed_content: None,
            })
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
            let (events, cmds, trace_id) = self
                .acquire_lease_api(
                    &entity_id,
                    "agent:steward".to_string(),
                    LeasePriority::Agent,
                    desired,
                    reason,
                    ttl_seconds,
                )
                .await?;
            Ok(format!(
                "acquired agent lease on {entity_id} (events={events}, commands={cmds}, trace_id={trace_id})"
            ))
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

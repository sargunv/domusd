use std::path::Path;
use std::process::Command;

use domus_core::GitMode;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigCommit {
    pub hash: String,
    pub timestamp: String,
    pub author: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigHistoryResponse {
    pub mode: GitMode,
    pub commits: Vec<ConfigCommit>,
}

pub fn ensure_git_initialized(dir: &Path, mode: GitMode) {
    if mode != GitMode::Embedded {
        return;
    }
    if dir.join(".git").exists() {
        return;
    }
    let init = Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(dir)
        .output();
    match init {
        Ok(out) if out.status.success() => {
            // Stage only recognized declarative config files—never arbitrary
            // sibling files such as secrets or token_file targets.
            let mut stage_paths: Vec<&str> = Vec::new();
            for candidate in ["domusd.toml", "topology", "automations", "dashboards"] {
                if dir.join(candidate).exists() {
                    stage_paths.push(candidate);
                }
            }
            if !stage_paths.is_empty() {
                let mut add_cmd = Command::new("git");
                add_cmd.arg("add").arg("--").args(&stage_paths);
                let _ = add_cmd.current_dir(dir).output();
                let _ = Command::new("git")
                    .args([
                        "-c",
                        "user.name=domusd",
                        "-c",
                        "user.email=domusd@localhost",
                        "commit",
                        "-m",
                        "chore: initialize embedded domusd config repo",
                    ])
                    .current_dir(dir)
                    .output();
            }
            info!(path = %dir.display(), "initialized embedded git config repo");
        }
        Ok(out) => {
            warn!(
                stderr = %String::from_utf8_lossy(&out.stderr),
                "failed to initialize embedded git repo"
            );
        }
        Err(err) => {
            warn!(error = %err, "git binary unavailable for embedded mode");
        }
    }
}

pub fn list_commits(dir: &Path, mode: GitMode, limit: usize) -> ConfigHistoryResponse {
    if !dir.join(".git").exists() {
        return ConfigHistoryResponse {
            mode,
            commits: Vec::new(),
        };
    }
    let output = Command::new("git")
        .args([
            "log",
            &format!("-n{limit}"),
            "--pretty=format:%H%x1f%aI%x1f%an%x1f%s",
        ])
        .current_dir(dir)
        .output();

    let commits = match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\x1f');
                Some(ConfigCommit {
                    hash: parts.next()?.to_string(),
                    timestamp: parts.next()?.to_string(),
                    author: parts.next()?.to_string(),
                    message: parts.next()?.to_string(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };

    ConfigHistoryResponse { mode, commits }
}

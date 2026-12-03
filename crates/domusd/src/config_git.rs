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

pub fn commit_whitelisted_path(
    dir: &Path,
    mode: GitMode,
    rel_path: &str,
    message: &str,
) -> anyhow::Result<Option<String>> {
    if mode == GitMode::Readonly || !dir.join(".git").exists() {
        return Ok(None);
    }
    let add = Command::new("git")
        .args(["--literal-pathspecs", "add", "--", rel_path])
        .current_dir(dir)
        .output()?;
    if !add.status.success() {
        anyhow::bail!("git add failed: {}", String::from_utf8_lossy(&add.stderr));
    }
    let commit = Command::new("git")
        .args([
            "--literal-pathspecs",
            "-c",
            "user.name=domusd-agent",
            "-c",
            "user.email=agent@domusd.local",
            "commit",
            "--only",
            "-m",
            message,
            "--",
            rel_path,
        ])
        .current_dir(dir)
        .output()?;
    if !commit.status.success() {
        let stderr = String::from_utf8_lossy(&commit.stderr);
        let stdout = String::from_utf8_lossy(&commit.stdout);
        if stdout.contains("nothing to commit") || stderr.contains("nothing to commit") {
            return Ok(head_hash(dir));
        }
        anyhow::bail!("git commit failed: {stderr} {stdout}");
    }
    Ok(head_hash(dir))
}

pub fn rollback_latest_commit(
    dir: &Path,
    mode: GitMode,
) -> anyhow::Result<(bool, String, Option<String>)> {
    if mode == GitMode::Readonly {
        anyhow::bail!("cannot rollback when git_mode is readonly");
    }
    if !dir.join(".git").exists() {
        anyhow::bail!("config directory is not a git repository");
    }
    let count_out = Command::new("git")
        .args(["rev-list", "--count", "HEAD"])
        .current_dir(dir)
        .output()?;
    let count: usize = String::from_utf8_lossy(&count_out.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if count <= 1 {
        return Ok((
            false,
            "cannot rollback the initial commit".to_string(),
            head_hash(dir),
        ));
    }
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=domusd",
            "-c",
            "user.email=domusd@localhost",
            "revert",
            "--no-edit",
            "HEAD",
        ])
        .current_dir(dir)
        .output()?;
    if !out.status.success() {
        let _ = Command::new("git")
            .args(["revert", "--abort"])
            .current_dir(dir)
            .output();
        anyhow::bail!(
            "git revert failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok((true, "reverted HEAD commit".to_string(), head_hash(dir)))
}

fn head_hash(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(dir)
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_whitelisted_path_excludes_unrelated_staged_files() {
        let dir = std::env::temp_dir().join(format!("domusd-git-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("automations")).unwrap();
        std::fs::write(dir.join("domusd.toml"), "home_name = \"Test\"\n").unwrap();
        ensure_git_initialized(&dir, GitMode::Embedded);

        // Operator stages an unrelated secret file in the index.
        std::fs::write(dir.join("secret.env"), "TOKEN=topsecret\n").unwrap();
        let st = Command::new("git")
            .args(["add", "secret.env"])
            .current_dir(&dir)
            .status()
            .unwrap();
        assert!(st.success());

        // Agent writes and commits only automations/rule.star.
        std::fs::write(
            dir.join("automations/rule.star"),
            "def reconcile(world, clock):\n    return []\n",
        )
        .unwrap();
        let hash = commit_whitelisted_path(
            &dir,
            GitMode::Embedded,
            "automations/rule.star",
            "feat: add rule",
        )
        .unwrap();
        assert!(hash.is_some());

        // Verify HEAD commit contains ONLY automations/rule.star, never secret.env.
        let show = Command::new("git")
            .args(["show", "--name-only", "--pretty=format:", "HEAD"])
            .current_dir(&dir)
            .output()
            .unwrap();
        let files: Vec<&str> = std::str::from_utf8(&show.stdout)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect();
        assert_eq!(files, vec!["automations/rule.star"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

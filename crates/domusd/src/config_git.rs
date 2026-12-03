use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use domus_agent::validate_declarative_rel_path;
use domus_core::GitMode;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

const MAX_DIFF_FILES: usize = 32;
const MAX_DIFF_BLOB_BYTES: usize = 256 * 1024;
const MAX_DIFF_PATCH_BYTES: usize = 512 * 1024;
const MAX_DIFF_TREE_BYTES: usize = 256 * 1024;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigDiffFile {
    pub path: String,
    pub old_content: String,
    pub new_content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigCommitDiff {
    pub hash: String,
    pub timestamp: String,
    pub author: String,
    pub message: String,
    pub patch: String,
    pub files: Vec<ConfigDiffFile>,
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

pub fn commit_diff(dir: &Path, hash: &str) -> anyhow::Result<ConfigCommitDiff> {
    let trimmed = hash.trim();
    if trimmed.len() < 4 || trimmed.len() > 40 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("invalid commit hash '{trimmed}'");
    }
    if !dir.join(".git").exists() {
        anyhow::bail!("config directory is not a git repository");
    }

    let meta_out = Command::new("git")
        .args([
            "show",
            "--no-patch",
            "--pretty=format:%H%x1f%aI%x1f%an%x1f%s",
            trimmed,
        ])
        .current_dir(dir)
        .output()?;
    if !meta_out.status.success() {
        anyhow::bail!(
            "commit '{trimmed}' not found: {}",
            String::from_utf8_lossy(&meta_out.stderr).trim()
        );
    }
    let meta_line = String::from_utf8_lossy(&meta_out.stdout);
    let mut parts = meta_line.trim_end().split('\x1f');
    let full_hash = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("malformed git metadata for '{trimmed}'"))?
        .to_string();
    let timestamp = parts.next().unwrap_or_default().to_string();
    let author = parts.next().unwrap_or_default().to_string();
    let message = parts.next().unwrap_or_default().to_string();

    // Use `--raw --no-renames -r -z -m --first-parent --root` so merge commits
    // diff cleanly against their first parent, NUL-delimited paths avoid Git
    // quoting, and entry modes let us reject symlinks, trees, and submodules.
    let (raw_bytes, _) = run_git_bounded(
        dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff-tree",
            "--no-commit-id",
            "--raw",
            "--no-renames",
            "-r",
            "-z",
            "-m",
            "--first-parent",
            "--root",
            &full_hash,
        ],
        MAX_DIFF_TREE_BYTES,
    )?;

    let mut all_paths: HashSet<String> = HashSet::new();
    let mut entries: Vec<(String, String, String, String, String)> = Vec::new();
    let mut tokens = raw_bytes.split(|&b| b == 0);
    while let Some(meta_tok) = tokens.next() {
        if meta_tok.is_empty() {
            continue;
        }
        let Some(path_tok) = tokens.next() else {
            break;
        };
        let meta_str = String::from_utf8_lossy(meta_tok);
        let path_str = String::from_utf8_lossy(path_tok).into_owned();
        all_paths.insert(path_str.clone());

        let Some(rest) = meta_str.strip_prefix(':') else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        let (Some(old_mode), Some(new_mode), Some(old_sha), Some(new_sha)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !is_regular_or_absent_mode(old_mode) || !is_regular_or_absent_mode(new_mode) {
            continue;
        }
        if validate_declarative_rel_path(&path_str).is_err() {
            continue;
        }
        entries.push((
            path_str,
            old_mode.to_string(),
            new_mode.to_string(),
            old_sha.to_string(),
            new_sha.to_string(),
        ));
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.dedup_by(|a, b| a.0 == b.0);
    entries.truncate(MAX_DIFF_FILES);

    let mut files = Vec::with_capacity(entries.len());
    let mut safe_patch_paths = Vec::with_capacity(entries.len());
    for (path, old_mode, new_mode, old_sha, new_sha) in &entries {
        let old_content = if old_mode != "000000" {
            git_read_blob_bounded(dir, old_sha, MAX_DIFF_BLOB_BYTES)
        } else {
            String::new()
        };
        let new_content = if new_mode != "000000" {
            git_read_blob_bounded(dir, new_sha, MAX_DIFF_BLOB_BYTES)
        } else {
            String::new()
        };
        files.push(ConfigDiffFile {
            path: path.clone(),
            old_content,
            new_content,
        });
        // Never pass a pathspec to `git show --patch` when the commit also
        // touches a descendant under `<path>/` (e.g. a file replaced by a dir).
        let prefix = format!("{path}/");
        if !all_paths.iter().any(|p| p.starts_with(&prefix)) {
            safe_patch_paths.push(path.clone());
        }
    }

    let patch = if safe_patch_paths.is_empty() {
        String::new()
    } else {
        let mut args: Vec<String> = vec![
            "--literal-pathspecs".to_string(),
            "-c".to_string(),
            "core.quotepath=false".to_string(),
            "show".to_string(),
            "-m".to_string(),
            "--first-parent".to_string(),
            "--format=".to_string(),
            "--patch".to_string(),
            "--root".to_string(),
            full_hash.clone(),
            "--".to_string(),
        ];
        args.extend(safe_patch_paths);
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match run_git_bounded(dir, &arg_refs, MAX_DIFF_PATCH_BYTES) {
            Ok((bytes, truncated)) => {
                let mut text = String::from_utf8_lossy(&bytes).into_owned();
                if truncated {
                    text.push_str("\n... (diff truncated)\n");
                }
                text
            }
            Err(_) => String::new(),
        }
    };

    Ok(ConfigCommitDiff {
        hash: full_hash,
        timestamp,
        author,
        message,
        patch,
        files,
    })
}

fn is_regular_or_absent_mode(mode: &str) -> bool {
    matches!(mode, "000000" | "100644" | "100755")
}

fn git_read_blob_bounded(dir: &Path, sha: &str, max_bytes: usize) -> String {
    if sha.len() < 4
        || sha.len() > 40
        || !sha.bytes().all(|b| b.is_ascii_hexdigit())
        || sha.bytes().all(|b| b == b'0')
    {
        return String::new();
    }
    match run_git_bounded(dir, &["cat-file", "blob", sha], max_bytes) {
        Ok((bytes, truncated)) => {
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if truncated {
                text.push_str("\n... (truncated)\n");
            }
            text
        }
        Err(_) => String::new(),
    }
}

fn run_git_bounded(dir: &Path, args: &[&str], max_bytes: usize) -> anyhow::Result<(Vec<u8>, bool)> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut buf = Vec::new();
    let mut truncated = false;
    if let Some(stdout) = child.stdout.take() {
        let mut reader = stdout.take((max_bytes as u64).saturating_add(1));
        reader.read_to_end(&mut buf)?;
        if buf.len() > max_bytes {
            buf.truncate(max_bytes);
            truncated = true;
            let _ = child.kill();
        }
    }
    let status = child.wait()?;
    if !status.success() && !truncated {
        anyhow::bail!("git command failed with status {status}");
    }
    Ok((buf, truncated))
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

        let diff = commit_diff(&dir, &hash.unwrap()).unwrap();
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].path, "automations/rule.star");
        assert_eq!(diff.files[0].old_content, "");
        assert!(diff.files[0].new_content.contains("def reconcile"));
        assert!(diff.patch.contains("automations/rule.star"));
        assert!(commit_diff(&dir, "--all").is_err());

        // Security regression: replacing domusd.toml with a directory holding
        // secrets.env must NEVER leak secrets.env in either `files` or `patch`.
        std::fs::remove_file(dir.join("domusd.toml")).unwrap();
        std::fs::create_dir_all(dir.join("domusd.toml")).unwrap();
        std::fs::write(dir.join("domusd.toml/secrets.env"), "SECRET=do-not-leak\n").unwrap();
        assert!(
            Command::new("git")
                .args(["add", "-A"])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@localhost",
                    "commit",
                    "-m",
                    "test: replace domusd.toml with dir",
                ])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success()
        );
        let head = head_hash(&dir).unwrap();
        let dir_diff = commit_diff(&dir, &head).unwrap();
        assert!(!dir_diff.patch.contains("SECRET=do-not-leak"));
        assert!(
            dir_diff
                .files
                .iter()
                .all(|f| !f.new_content.contains("SECRET=do-not-leak"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

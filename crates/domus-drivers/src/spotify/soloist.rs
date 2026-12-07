//! Managed install of Spotify Soloist, Spotify's official headless Linux client.
//!
//! Mirrors Music Assistant's `SoloistBinaryManager`: Spotify ships Soloist only as a tarball on
//! its CDN, so the binary is downloaded, validated (archive layout, ELF architecture, a working
//! `--version`), and installed atomically with rollback. Builds expire 90 days after their build
//! date (the client then exits with code 10); a build nearing expiry is replaced ahead of time,
//! and a still-valid build is kept when a refresh fails.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use tracing::{info, warn};

/// Soloist exits with this code once its build passed the 90-day expiry.
pub const EXIT_CODE_BUILD_EXPIRED: i32 = 10;

const CDN_BASE_URL: &str = "https://soloist-builds.spotifycdn.com";
/// A download may redirect, but only within Spotify's own infrastructure.
const TRUSTED_DOWNLOAD_DOMAINS: &[&str] = &["spotifycdn.com", "spotify.com"];
const MAX_REDIRECTS: usize = 5;
/// Release archives are a few tens of MB; cap them so a bad response cannot fill the disk.
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 128 * 1024 * 1024;

const BUILD_LIFETIME_SECS: u64 = 90 * 24 * 3600;
/// Look for a replacement once a build has less than this left.
pub const REFRESH_BEFORE_EXPIRY_DAYS: u64 = 14;
const REFRESH_BEFORE_EXPIRY_SECS: u64 = REFRESH_BEFORE_EXPIRY_DAYS * 24 * 3600;

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);

const BINARY_NAME: &str = "soloist";
const PREVIOUS_NAME: &str = "soloist.prev";
const METADATA_NAME: &str = "soloist.json";

/// Architectures Spotify publishes Soloist builds for (that domusd runs on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoloistArch {
    X86_64,
    Arm64,
}

impl SoloistArch {
    /// The build matching the running host, if Spotify publishes one.
    pub fn host() -> Option<Self> {
        if std::env::consts::OS != "linux" {
            return None;
        }
        match std::env::consts::ARCH {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Arm64),
            _ => None,
        }
    }

    fn cdn_name(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Arm64 => "arm64",
        }
    }

    /// ELF `e_machine` of this architecture's binaries (both are 64-bit little-endian).
    fn elf_machine(self) -> u16 {
        match self {
            Self::X86_64 => 0x3E,
            Self::Arm64 => 0xB7,
        }
    }

    pub fn download_url(self) -> String {
        format!("{CDN_BASE_URL}/soloist_release_{}.tar.gz", self.cdn_name())
    }
}

/// How hard [`SoloistInstaller::ensure`] tries to replace the installed build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshMode {
    /// Install only when the binary is missing, broken, or expired.
    InstallOnly,
    /// Also replace a build within [`REFRESH_BEFORE_EXPIRY_DAYS`] of expiry when the CDN has a
    /// different one.
    IfDue,
    /// Look for a different build now (the client itself reported it expires soon).
    Due,
    /// The client exited with [`EXIT_CODE_BUILD_EXPIRED`]: download a replacement now.
    Expired,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct InstallMetadata {
    sha256: String,
    etag: Option<String>,
    version: String,
    build_timestamp: Option<u64>,
    installed_at: u64,
}

/// Single shared Soloist install under `dir`, serialized by an install lock.
pub struct SoloistInstaller {
    dir: PathBuf,
    arch: SoloistArch,
    client: reqwest::Client,
    lock: Mutex<()>,
}

impl SoloistInstaller {
    pub fn new(dir: PathBuf) -> anyhow::Result<Self> {
        let arch = SoloistArch::host().ok_or_else(|| {
            anyhow::anyhow!(
                "Spotify publishes no Soloist build for {}/{}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS {
                    attempt.error("too many redirects")
                } else if let Err(err) = validate_download_url(attempt.url()) {
                    attempt.error(err.to_string())
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        Ok(Self {
            dir,
            arch,
            client,
            lock: Mutex::new(()),
        })
    }

    pub fn binary_path(&self) -> PathBuf {
        self.dir.join(BINARY_NAME)
    }

    /// Return a runnable Soloist binary, installing or refreshing it as `mode` asks.
    ///
    /// A failed refresh keeps a build that has not expired yet.
    pub async fn ensure(&self, mode: RefreshMode) -> anyhow::Result<PathBuf> {
        let _guard = self.lock.lock().await;
        let path = self.binary_path();
        let (code, version) = match probe_version(&path).await {
            Some((code, version)) if code == 0 || code == EXIT_CODE_BUILD_EXPIRED => {
                (code, version)
            }
            _ => {
                self.install().await.context("installing Spotify Soloist")?;
                return Ok(path);
            }
        };
        let metadata = self.read_metadata().await;
        let build_timestamp = parse_build_timestamp(&version).or_else(|| {
            metadata
                .as_ref()
                .map(|m| m.build_timestamp.unwrap_or(m.installed_at))
        });
        let now = unix_now();
        let expired = code == EXIT_CODE_BUILD_EXPIRED
            || mode == RefreshMode::Expired
            || build_timestamp.is_some_and(|ts| build_expired(ts, now));
        if !expired {
            let due = match mode {
                RefreshMode::InstallOnly => false,
                RefreshMode::Due => true,
                RefreshMode::IfDue | RefreshMode::Expired => {
                    build_timestamp.is_none_or(|ts| refresh_due(ts, now))
                }
            };
            if !due || !self.update_available(metadata.as_ref()).await {
                return Ok(path);
            }
        }
        match self.install().await {
            Ok(()) => Ok(path),
            Err(err) if expired => Err(err.context(
                "the Spotify Soloist build expired and no replacement could be installed",
            )),
            Err(err) => {
                warn!(error = %format!("{err:#}"), "Soloist update failed; keeping the current build");
                Ok(path)
            }
        }
    }

    /// Whether the CDN serves a different build than the installed one.
    async fn update_available(&self, metadata: Option<&InstallMetadata>) -> bool {
        let resp = self
            .client
            .head(self.arch.download_url())
            .timeout(HEAD_TIMEOUT)
            .send()
            .await;
        match resp {
            Ok(resp) if resp.status().is_success() => {
                let etag = resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok());
                match (etag, metadata.and_then(|m| m.etag.as_deref())) {
                    (Some(remote), Some(local)) => remote != local,
                    // No validator to compare: let the validated download decide.
                    _ => true,
                }
            }
            Ok(resp) => {
                warn!(status = %resp.status(), "Soloist update check failed");
                false
            }
            Err(err) => {
                warn!(error = %err, "Soloist update check failed");
                false
            }
        }
    }

    async fn install(&self) -> anyhow::Result<()> {
        tokio::fs::create_dir_all(&self.dir)
            .await
            .with_context(|| format!("creating {}", self.dir.display()))?;
        let staging = self
            .dir
            .join(format!(".download-{}", super::new_stream_token()));
        tokio::fs::create_dir(&staging).await?;
        let result = self.install_from(&staging).await;
        let _ = tokio::fs::remove_dir_all(&staging).await;
        result
    }

    async fn install_from(&self, staging: &Path) -> anyhow::Result<()> {
        let archive = staging.join("soloist.tar.gz");
        let (sha256, etag) = self.download(&archive).await?;
        let staged_binary = staging.join(BINARY_NAME);
        let arch = self.arch;
        {
            let archive = archive.clone();
            let staged_binary = staged_binary.clone();
            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let file = std::fs::File::open(&archive)?;
                extract_binary(flate2::read::GzDecoder::new(file), &staged_binary)?;
                let mut header = [0u8; 20];
                std::fs::File::open(&staged_binary)?
                    .read_exact(&mut header)
                    .context("Soloist binary is truncated")?;
                validate_elf_header(&header, arch)?;
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged_binary, std::fs::Permissions::from_mode(0o755))?;
                Ok(())
            })
            .await??;
        }

        let binary = self.binary_path();
        let previous = self.dir.join(PREVIOUS_NAME);
        if tokio::fs::try_exists(&binary).await? {
            tokio::fs::rename(&binary, &previous).await?;
        }
        tokio::fs::rename(&staged_binary, &binary).await?;
        let version = match probe_version(&binary).await {
            Some((0, version))
                if !parse_build_timestamp(&version)
                    .is_some_and(|ts| build_expired(ts, unix_now())) =>
            {
                version
            }
            probe => {
                if tokio::fs::try_exists(&previous).await.unwrap_or(false) {
                    let _ = tokio::fs::rename(&previous, &binary).await;
                } else {
                    let _ = tokio::fs::remove_file(&binary).await;
                }
                match probe {
                    Some((EXIT_CODE_BUILD_EXPIRED, _)) | Some((0, _)) => {
                        bail!("the downloaded Soloist build has already expired")
                    }
                    Some((code, _)) => bail!("the downloaded Soloist exited with code {code}"),
                    None => bail!("the downloaded Soloist binary does not run"),
                }
            }
        };
        let _ = tokio::fs::remove_file(&previous).await;
        let metadata = InstallMetadata {
            sha256,
            etag,
            build_timestamp: parse_build_timestamp(&version),
            version,
            installed_at: unix_now(),
        };
        // Advisory only (update hints): never fail an installed, validated binary over it.
        if let Err(err) = self.write_metadata(&metadata).await {
            warn!(error = %err, "failed to record Soloist install metadata");
        }
        info!(version = %metadata.version, "installed Spotify Soloist");
        Ok(())
    }

    /// Stream the release archive to `dest`; returns its SHA-256 and `ETag`.
    async fn download(&self, dest: &Path) -> anyhow::Result<(String, Option<String>)> {
        let url = self.arch.download_url();
        let mut resp = self
            .client
            .get(&url)
            .timeout(DOWNLOAD_TIMEOUT)
            .send()
            .await
            .context("downloading Spotify Soloist")?
            .error_for_status()
            .context("downloading Spotify Soloist")?;
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut file = tokio::fs::File::create(dest).await?;
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = resp.chunk().await.context("downloading Spotify Soloist")? {
            size += chunk.len() as u64;
            if size > MAX_ARCHIVE_BYTES {
                bail!("Soloist archive exceeds {MAX_ARCHIVE_BYTES} bytes");
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        let digest = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok((digest, etag))
    }

    async fn read_metadata(&self) -> Option<InstallMetadata> {
        let raw = tokio::fs::read(self.dir.join(METADATA_NAME)).await.ok()?;
        serde_json::from_slice(&raw).ok()
    }

    async fn write_metadata(&self, metadata: &InstallMetadata) -> anyhow::Result<()> {
        let tmp = self.dir.join(format!("{METADATA_NAME}.tmp"));
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(metadata)?).await?;
        tokio::fs::rename(&tmp, self.dir.join(METADATA_NAME)).await?;
        Ok(())
    }
}

/// Run `soloist --version`; `None` when it cannot run at all.
async fn probe_version(binary: &Path) -> Option<(i32, String)> {
    if !tokio::fs::try_exists(binary).await.unwrap_or(false) {
        return None;
    }
    let output = tokio::time::timeout(
        VERSION_TIMEOUT,
        tokio::process::Command::new(binary)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some((output.status.code()?, text.trim().to_string()))
}

/// Only HTTPS downloads from Spotify's own domains are accepted.
pub fn validate_download_url(url: &reqwest::Url) -> anyhow::Result<()> {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if url.scheme() != "https" || host.is_empty() {
        bail!("refusing insecure Soloist download URL {url}");
    }
    if !TRUSTED_DOWNLOAD_DOMAINS
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
    {
        bail!("refusing Soloist download from untrusted host {host}");
    }
    Ok(())
}

/// Validate a release tarball and extract its single regular `soloist` file to `dest`.
///
/// Sibling files (`CHANGELOG.md`, `THIRD_PARTY_LICENSES.txt`) are skipped; unsafe paths, a
/// non-regular `soloist` entry, duplicates, or oversized contents reject the whole archive.
pub fn extract_binary<R: Read>(archive: R, dest: &Path) -> anyhow::Result<()> {
    let mut tar = tar::Archive::new(archive);
    let mut total = 0u64;
    let mut found = false;
    for entry in tar.entries().context("invalid Soloist archive")? {
        let mut entry = entry.context("invalid Soloist archive")?;
        let path = entry
            .path()
            .context("invalid Soloist archive path")?
            .into_owned();
        if path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            bail!("unsafe path in Soloist archive: {}", path.display());
        }
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        total += entry.size();
        if total > MAX_EXTRACTED_BYTES {
            bail!("Soloist archive exceeds {MAX_EXTRACTED_BYTES} extracted bytes");
        }
        if path.file_name().and_then(|n| n.to_str()) != Some(BINARY_NAME) {
            continue;
        }
        if !kind.is_file() {
            bail!(
                "Soloist archive entry {} is not a regular file",
                path.display()
            );
        }
        if found {
            bail!("Soloist archive contains more than one soloist binary");
        }
        found = true;
        let mut out = std::fs::File::create(dest)?;
        std::io::copy(&mut entry, &mut out)?;
    }
    if !found {
        bail!("Soloist archive does not contain the soloist binary");
    }
    Ok(())
}

/// Check that `header` (the first 20 bytes) is a 64-bit little-endian ELF for `arch`.
pub fn validate_elf_header(header: &[u8], arch: SoloistArch) -> anyhow::Result<()> {
    if header.len() < 20 || &header[..4] != b"\x7fELF" {
        bail!("Soloist binary is not an ELF executable");
    }
    if header[4] != 2 || header[5] != 1 {
        bail!("Soloist binary is not a 64-bit little-endian ELF");
    }
    let machine = u16::from_le_bytes([header[18], header[19]]);
    if machine != arch.elf_machine() {
        bail!("Soloist binary does not match architecture {arch:?}");
    }
    Ok(())
}

/// Build timestamp (unix seconds) from `soloist --version`, e.g.
/// `soloist 2.0.0.6 build 1796601680 (20261207)`; falls back to the `(YYYYMMDD)` date.
pub fn parse_build_timestamp(version: &str) -> Option<u64> {
    let mut words = version.split_whitespace();
    while let Some(word) = words.next() {
        if word == "build"
            && let Some(epoch) = words.next().and_then(|w| w.parse::<u64>().ok())
            && (1_500_000_000..=4_100_000_000).contains(&epoch)
        {
            return Some(epoch);
        }
    }
    version.split_whitespace().find_map(|word| {
        let digits = word.strip_prefix('(')?.strip_suffix(')')?;
        if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let date = chrono::NaiveDate::parse_from_str(digits, "%Y%m%d").ok()?;
        u64::try_from(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp()).ok()
    })
}

/// Days left from a Soloist log line such as `client expires in 89 days`.
pub fn parse_expires_in_days(line: &str) -> Option<u64> {
    let lower = line.to_ascii_lowercase();
    let rest = &lower[lower.find("expires in ")? + "expires in ".len()..];
    let mut words = rest.split_whitespace();
    let days = words.next()?.parse().ok()?;
    words.next()?.starts_with("day").then_some(days)
}

/// Unix time at which a build expires.
pub fn build_expires_at(build_timestamp: u64) -> u64 {
    build_timestamp.saturating_add(BUILD_LIFETIME_SECS)
}

fn build_expired(build_timestamp: u64, now: u64) -> bool {
    build_expires_at(build_timestamp) <= now
}

fn refresh_due(build_timestamp: u64, now: u64) -> bool {
    build_expires_at(build_timestamp).saturating_sub(REFRESH_BEFORE_EXPIRY_SECS) <= now
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = "soloist 2.0.0.6 build 1796601680 (20261207)";
    const DAY: u64 = 24 * 3600;

    #[test]
    fn parses_build_timestamp_and_expiry() {
        assert_eq!(parse_build_timestamp(VERSION), Some(1_796_601_680));
        assert_eq!(build_expires_at(1_796_601_680), 1_796_601_680 + 90 * DAY);
        // Falls back to the build date when the epoch is missing or implausible.
        assert_eq!(
            parse_build_timestamp("soloist 2.0.0.6 build 42 (20261207)"),
            Some(1_796_601_600)
        );
        assert_eq!(parse_build_timestamp("soloist 2.0.0.6"), None);

        let built = 1_796_601_680;
        assert!(!refresh_due(built, built + 75 * DAY));
        assert!(refresh_due(built, built + 77 * DAY));
        assert!(!build_expired(built, built + 89 * DAY));
        assert!(build_expired(built, built + 90 * DAY));
    }

    #[test]
    fn parses_client_expiry_log_line() {
        assert_eq!(parse_expires_in_days("client expires in 89 days"), Some(89));
        assert_eq!(
            parse_expires_in_days("[info] Client expires in 1 day"),
            Some(1)
        );
        assert_eq!(parse_expires_in_days("token expires in 3600 seconds"), None);
        assert_eq!(parse_expires_in_days("playing spotify:track:x"), None);
    }

    #[test]
    fn only_trusts_spotify_https_downloads() {
        let ok = |u: &str| validate_download_url(&reqwest::Url::parse(u).unwrap()).is_ok();
        assert!(ok(&SoloistArch::X86_64.download_url()));
        assert!(ok("https://download.spotify.com/x.tar.gz"));
        assert!(!ok("http://soloist-builds.spotifycdn.com/x.tar.gz"));
        assert!(!ok("https://spotifycdn.com.example.com/x.tar.gz"));
        assert!(!ok("https://example.com/soloist.tar.gz"));
        assert_eq!(
            SoloistArch::Arm64.download_url(),
            "https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz"
        );
    }

    fn elf_header(class: u8, data: u8, machine: u16) -> Vec<u8> {
        let mut h = vec![0u8; 20];
        h[..4].copy_from_slice(b"\x7fELF");
        h[4] = class;
        h[5] = data;
        h[18..20].copy_from_slice(&machine.to_le_bytes());
        h
    }

    #[test]
    fn validates_elf_architecture() {
        assert!(validate_elf_header(&elf_header(2, 1, 0x3E), SoloistArch::X86_64).is_ok());
        assert!(validate_elf_header(&elf_header(2, 1, 0xB7), SoloistArch::Arm64).is_ok());
        assert!(validate_elf_header(&elf_header(2, 1, 0xB7), SoloistArch::X86_64).is_err());
        assert!(validate_elf_header(&elf_header(1, 1, 0x3E), SoloistArch::X86_64).is_err());
        assert!(validate_elf_header(b"#!/bin/sh\necho soloist", SoloistArch::X86_64).is_err());
    }

    fn tarball(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_entry_type(tar::EntryType::Regular);
            builder.append_data(&mut header, path, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn extract(archive: &[u8]) -> anyhow::Result<Vec<u8>> {
        let dir = std::env::temp_dir().join(format!(
            "domusd-soloist-test-{}",
            super::super::new_stream_token()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("soloist");
        let result = extract_binary(archive, &dest).map(|()| std::fs::read(&dest).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        result
    }

    #[test]
    fn extracts_only_the_soloist_binary() {
        let archive = tarball(&[
            ("CHANGELOG.md", b"notes"),
            ("soloist", b"\x7fELF-binary"),
            ("THIRD_PARTY_LICENSES.txt", b"licenses"),
        ]);
        assert_eq!(extract(&archive).unwrap(), b"\x7fELF-binary");

        let missing = tarball(&[("CHANGELOG.md", b"notes")]);
        assert!(extract(&missing).is_err());

        let twice = tarball(&[("soloist", b"a"), ("bin/soloist", b"b")]);
        assert!(extract(&twice).is_err());
    }

    #[test]
    fn rejects_unsafe_archive_paths() {
        // tar::Builder refuses `..` paths, so write the raw header name directly.
        let mut header = tar::Header::new_gnu();
        header.as_gnu_mut().unwrap().name[..10].copy_from_slice(b"../soloist");
        header.set_size(1);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        let mut archive = header.as_bytes().to_vec();
        archive.extend_from_slice(b"x");
        archive.resize(archive.len() + 511, 0);
        archive.resize(archive.len() + 1024, 0);
        let err = extract(&archive).unwrap_err().to_string();
        assert!(err.contains("unsafe path"), "{err}");
    }
}

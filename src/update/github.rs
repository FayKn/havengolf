use std::{
    env,
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::Channel;

const REPO: &str = "FayKn/havengolf";
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub published: DateTime<Utc>,
    pub notes: String,
    pub prerelease: bool,
    asset: Option<Asset>,
}

impl Release {
    pub fn downloadable(&self) -> bool {
        self.asset.is_some()
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/v{}", self.version)
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Asset {
    id: u64,
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

impl Asset {
    fn valid(&self, name: &str) -> bool {
        self.name == name
            && self.state == "uploaded"
            && self.size > 0
            && self.size <= MAX_ARCHIVE
            && self
                .digest
                .as_deref()
                .and_then(|value| value.strip_prefix("sha256:"))
                .is_some_and(|digest| {
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    published_at: Option<String>,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

fn archive_name() -> String {
    let platform = match env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    };
    let architecture = if env::consts::ARCH == "aarch64" {
        "arm64"
    } else {
        env::consts::ARCH
    };
    let extension = if platform == "linux" { "tar.gz" } else { "zip" };
    format!("havengolf-{platform}-{architecture}.{extension}")
}

pub fn check(channel: Channel) -> Result<Option<Release>> {
    let output = gh()?
        .args(["--paginate", &format!("repos/{REPO}/releases?per_page=100")])
        .output()
        .context("Could not run GitHub CLI")?;
    ensure!(
        output.status.success(),
        "GitHub could not list releases. Check your connection and sign in to GitHub CLI with access to the HavenGolf repository."
    );
    let mut releases = Vec::new();
    for page in
        serde_json::Deserializer::from_slice(&output.stdout).into_iter::<Vec<GitHubRelease>>()
    {
        releases.extend(page.context("GitHub returned an unreadable release list")?);
    }
    Ok(select(releases, channel, &archive_name()))
}

fn select(releases: Vec<GitHubRelease>, channel: Channel, archive: &str) -> Option<Release> {
    releases
        .into_iter()
        .filter(|release| !release.draft && (channel == Channel::Nightly || !release.prerelease))
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
            let published = DateTime::parse_from_rfc3339(release.published_at.as_deref()?)
                .ok()?
                .with_timezone(&Utc);
            Some(Release {
                version,
                published,
                prerelease: release.prerelease,
                notes: release
                    .body
                    .unwrap_or_default()
                    .chars()
                    .take(24000)
                    .collect(),
                asset: release
                    .assets
                    .into_iter()
                    .find(|asset| asset.valid(archive)),
            })
        })
        .max_by(|a, b| {
            a.published
                .cmp(&b.published)
                .then(a.version.cmp(&b.version))
        })
}

pub fn download(release: &Release, path: &Path, mut progress: impl FnMut(f32)) -> Result<()> {
    let asset = release
        .asset
        .as_ref()
        .context("This release has no verified archive for your system")?;
    let mut file = File::create(path)?;
    let mut child = gh()?
        .args([
            "-H",
            "Accept: application/octet-stream",
            &format!("repos/{REPO}/releases/assets/{}", asset.id),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start the GitHub download")?;
    let result = (|| {
        let mut reader = child
            .stdout
            .take()
            .context("GitHub CLI did not expose the download")?
            .take(asset.size + 1);
        let mut received = 0;
        let mut last_percent = 0;
        let mut digest = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let size = reader.read(&mut buffer)?;
            if size == 0 {
                break;
            }
            received += size as u64;
            ensure!(
                received <= asset.size,
                "The download exceeds its published size"
            );
            digest.update(&buffer[..size]);
            file.write_all(&buffer[..size])?;
            let percent = received * 100 / asset.size;
            if percent != last_percent {
                progress(percent as f32 / 100.0);
                last_percent = percent;
            }
        }
        ensure!(
            received == asset.size,
            "GitHub returned an incomplete download"
        );
        let downloaded = format!("sha256:{:x}", digest.finalize());
        ensure!(
            asset
                .digest
                .as_deref()
                .is_some_and(|expected| expected.eq_ignore_ascii_case(&downloaded)),
            "The download failed its SHA-256 verification"
        );
        file.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    result?;
    ensure!(status?.success(), "GitHub could not download this release");
    Ok(())
}

fn gh() -> Result<Command> {
    let name = if cfg!(windows) { "gh.exe" } else { "gh" };
    let paths = env::var_os("PATH").unwrap_or_default();
    let mut candidates: Vec<_> = env::split_paths(&paths)
        .filter(|path| path.is_absolute())
        .map(|path| path.join(name))
        .collect();
    if cfg!(target_os = "macos") {
        candidates.extend(["/opt/homebrew/bin/gh".into(), "/usr/local/bin/gh".into()]);
    }
    if cfg!(windows) {
        for variable in ["PROGRAMFILES", "PROGRAMFILES(X86)"] {
            if let Some(root) = env::var_os(variable) {
                candidates.push(std::path::PathBuf::from(root).join("GitHub CLI/gh.exe"));
            }
        }
    }
    let executable = candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .context("Install GitHub CLI and sign in to enable updates for this private repository")?;
    let mut command = hidden_command(&executable);
    command
        .args(["api", "--hostname", "github.com"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null());
    Ok(command)
}

pub(super) fn hidden_command(path: &Path) -> Command {
    let command = Command::new(path);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    };
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, day: u8, draft: bool, prerelease: bool) -> GitHubRelease {
        GitHubRelease {
            tag_name: format!("v{version}"),
            published_at: Some(format!("2026-03-{day:02}T00:00:00Z")),
            body: Some("Test release".into()),
            draft,
            prerelease,
            assets: vec![Asset {
                id: 1,
                name: "test.zip".into(),
                state: "uploaded".into(),
                size: 12,
                digest: Some(format!("sha256:{}", "a".repeat(64))),
            }],
        }
    }

    #[test]
    fn channels_follow_publication_order_and_github_stability() {
        let releases = || {
            vec![
                release("1.2.0", 1, false, false),
                release("1.1.9", 2, false, false),
                release("1.3.0-nightly.1", 3, false, true),
                release("1.4.0", 4, true, false),
            ]
        };
        let stable = select(releases(), Channel::Stable, "test.zip").unwrap();
        assert_eq!(stable.version.to_string(), "1.1.9");
        let nightly = select(releases(), Channel::Nightly, "test.zip").unwrap();
        assert_eq!(nightly.version.to_string(), "1.3.0-nightly.1");
        assert!(nightly.downloadable());
        assert!(
            !select(releases(), Channel::Nightly, "unavailable.zip")
                .unwrap()
                .downloadable()
        );
    }
}

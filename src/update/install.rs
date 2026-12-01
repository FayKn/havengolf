use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::github::{self, Release};

const MAX_UNPACKED: u64 = 256 * 1024 * 1024;
const STAGE_PREFIX: &str = ".havengolf-update-";
const JOB_FILE: &str = "job.json";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Platform {
    Linux,
    Mac,
    Windows,
}

impl Platform {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Linux => "havengolf",
            Self::Mac => "Contents/MacOS/havengolf",
            Self::Windows => "HavenGolf.exe",
        }
    }

    fn helper(self) -> &'static str {
        if self == Self::Windows {
            "update-helper.exe"
        } else {
            "update-helper"
        }
    }
}

struct Installation {
    path: PathBuf,
    executable: PathBuf,
    platform: Platform,
}

impl Installation {
    fn running() -> Result<Self> {
        ensure!(
            option_env!("HAVENGOLF_RELEASE_BUILD") == Some("1"),
            "In-app installation is available in packaged GitHub builds"
        );
        let exe = std::env::current_exe()?.canonicalize()?;
        let platform = Platform::current();
        let path = if platform == Platform::Mac {
            let bundle = exe
                .ancestors()
                .nth(3)
                .context("Could not find the HavenGolf app bundle")?;
            ensure!(
                bundle.extension().is_some_and(|ext| ext == "app")
                    && bundle.join(platform.executable()) == exe,
                "This HavenGolf app bundle layout cannot be updated in place"
            );
            bundle.to_path_buf()
        } else {
            exe.clone()
        };
        Ok(Self {
            path,
            executable: exe,
            platform,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Job {
    install: PathBuf,
    original_sha: String,
    replacement_sha: String,
}

pub struct Staged {
    dir: tempfile::TempDir,
    platform: Platform,
}

pub fn supported() -> bool {
    Installation::running().is_ok()
}

pub fn stage(release: &Release, progress: impl FnMut(f32)) -> Result<Staged> {
    let install = Installation::running()?;
    let parent = install
        .path
        .parent()
        .context("Installation has no parent folder")?;
    let dir = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempdir_in(parent)
        .context(
            "The installation folder is not writable. Extract HavenGolf to a folder you can edit.",
        )?;
    let archive_path = dir.path().join("download");
    github::download(release, &archive_path, progress)?;
    let payload = dir.path().join(replacement_name(install.platform));
    extract(install.platform, File::open(&archive_path)?, &payload)?;
    let replacement_exe = payload_exe(install.platform, &payload);
    let replacement_sha = hash_file(&replacement_exe)?;
    if install.platform == Platform::Mac {
        let status = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&payload)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        ensure!(
            status.success(),
            "The downloaded macOS app failed its signature check"
        );
    }
    fs::remove_file(&archive_path)?;
    let job = Job {
        install: install.path,
        original_sha: hash_file(&install.executable)?,
        replacement_sha,
    };
    crate::model::write_atomic(&dir.path().join(JOB_FILE), &serde_json::to_vec(&job)?)?;
    fs::copy(
        &install.executable,
        dir.path().join(install.platform.helper()),
    )?;
    Ok(Staged {
        dir,
        platform: install.platform,
    })
}

impl Staged {
    // The returned handle holds the gate closed until the desktop process exits.
    pub fn restart(self) -> Result<File> {
        let gate = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(self.dir.path().join("parent.lock"))?;
        gate.lock()?;
        github::hidden_command(&self.dir.path().join(self.platform.helper()))
            .arg("--havengolf-apply-update")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not start the update installer")?;
        let _ = self.dir.keep();
        Ok(gate)
    }
}

pub fn run_helper() {
    if let Err(error) = apply() {
        super::save_receipt(format!("{error:#}"));
    }
}

fn apply() -> Result<()> {
    let platform = Platform::current();
    let helper = std::env::current_exe()?.canonicalize()?;
    let stage = helper
        .parent()
        .context("Update helper has no staging folder")?;
    ensure!(
        helper
            .file_name()
            .is_some_and(|name| name == platform.helper())
            && is_stage(stage),
        "The update installer must be started by HavenGolf"
    );
    let job: Job = serde_json::from_slice(&crate::model::read_limited(
        &stage.join(JOB_FILE),
        32 * 1024,
    )?)?;
    ensure!(
        job.install.parent() == stage.parent(),
        "Update target is outside the installation folder"
    );
    let parent_gate = OpenOptions::new()
        .read(true)
        .write(true)
        .open(stage.join("parent.lock"))?;
    wait_lock(&parent_gate).context("HavenGolf did not close in time to apply the update")?;

    let install_key = format!(
        "{:x}",
        Sha256::digest(job.install.as_os_str().as_encoded_bytes())
    );
    let data_dir = super::data_dir().context("No application data folder is available")?;
    fs::create_dir_all(&data_dir)?;
    let exclusive = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data_dir.join(format!("updating-{install_key}.lock")))?;
    wait_lock(&exclusive).context("Another update is applying to this installation")?;

    let original_exe = payload_exe(platform, &job.install);
    let candidate = stage.join(replacement_name(platform));
    let candidate_exe = payload_exe(platform, &candidate);
    let backup = stage.join("backup");
    let result = (|| {
        ensure!(
            hash_file(&original_exe)? == job.original_sha,
            "This installation changed while the update was downloading"
        );
        ensure!(
            hash_file(&candidate_exe)? == job.replacement_sha,
            "The staged executable changed before installation"
        );
        replace(platform, &job.install, &candidate, &backup)?;
        if let Err(error) = restart(&original_exe, Some(stage)) {
            if platform == Platform::Mac {
                fs::rename(&job.install, &candidate).with_context(|| {
                    format!(
                        "HavenGolf failed to restart. The previous installation is at {}",
                        backup.display()
                    )
                })?;
            }
            restore(&backup, &job.install)?;
            return Err(error);
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            if remove_payload(platform, &backup).is_ok() {
                finish_cleanup(stage);
            }
            Ok(())
        }
        Err(error) => {
            super::save_receipt(format!("{error:#}"));
            if hash_file(&original_exe).is_ok_and(|hash| hash == job.original_sha) {
                let _ = restart(&original_exe, Some(stage));
                if !backup.exists() || remove_payload(platform, &backup).is_ok() {
                    finish_cleanup(stage);
                }
            }
            Ok(())
        }
    }
}

fn replace(platform: Platform, install: &Path, candidate: &Path, backup: &Path) -> Result<()> {
    if platform != Platform::Mac {
        fs::copy(install, backup).context("Could not keep a backup of the current executable")?;
        return fs::rename(candidate, install)
            .context("Could not replace the executable. Close any other HavenGolf windows.");
    }
    fs::rename(install, backup).context("Could not move the existing HavenGolf app bundle")?;
    if let Err(error) =
        fs::rename(candidate, install).context("Could not place the new HavenGolf app bundle")
    {
        restore(backup, install)?;
        return Err(error);
    }
    Ok(())
}

fn finish_cleanup(stage: &Path) {
    // Unix can unlink the running helper. Windows lets the restarted app retry after this process exits.
    if cfg!(windows) {
        let _ = File::create(stage.join("cleanup.ready"));
    } else {
        let _ = fs::remove_dir_all(stage);
    }
}

fn restart(exe: &Path, cleanup: Option<&Path>) -> Result<()> {
    let mut command = Command::new(exe);
    if let Some(path) = cleanup {
        command.arg("--havengolf-update-cleanup").arg(path);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not restart HavenGolf")?;
    thread::sleep(Duration::from_millis(650));
    ensure!(
        child.try_wait()?.is_none(),
        "HavenGolf exited during restart"
    );
    Ok(())
}

fn restore(backup: &Path, original: &Path) -> Result<()> {
    fs::rename(backup, original).with_context(|| {
        format!(
            "Could not restore the previous installation from {}",
            backup.display()
        )
    })
}

fn wait_lock(file: &File) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(120))
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn is_stage(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(STAGE_PREFIX))
        && path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
}

pub fn cleanup(path: PathBuf) {
    thread::spawn(move || {
        let Ok(current) = Installation::running() else {
            return;
        };
        let Ok(path) = path.canonicalize() else {
            return;
        };
        if !is_stage(&path) || current.path.parent() != path.parent() {
            return;
        }
        let Ok(bytes) = crate::model::read_limited(&path.join(JOB_FILE), 32 * 1024) else {
            return;
        };
        let Ok(job) = serde_json::from_slice::<Job>(&bytes) else {
            return;
        };
        if job.install != current.path {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut ready = false;
        while Instant::now() < deadline {
            ready |= path.join("cleanup.ready").is_file() && !path.join("backup").exists();
            if ready && fs::remove_dir_all(&path).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(220));
        }
    });
}

fn remove_payload(platform: Platform, path: &Path) -> std::io::Result<()> {
    if platform == Platform::Mac {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn replacement_name(platform: Platform) -> &'static str {
    if platform == Platform::Mac {
        "replacement.app"
    } else {
        "replacement"
    }
}

fn payload_exe(platform: Platform, payload: &Path) -> PathBuf {
    if platform == Platform::Mac {
        payload.join(platform.executable())
    } else {
        payload.to_path_buf()
    }
}

fn hash_file(path: &Path) -> Result<String> {
    let mut input = File::open(path)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut input, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn extract(platform: Platform, archive: File, output: &Path) -> Result<()> {
    if platform == Platform::Linux {
        let architecture = if std::env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            std::env::consts::ARCH
        };
        let name = PathBuf::from(format!("havengolf-linux-{architecture}/havengolf"));
        let mut archive =
            tar::Archive::new(flate2::read::GzDecoder::new(archive).take(MAX_UNPACKED));
        for entry in archive.entries()? {
            let mut entry = entry?;
            if entry.path()?.as_ref() == name {
                ensure!(
                    entry.header().entry_type().is_file(),
                    "The release executable is not a regular file"
                );
                return copy_payload(&mut entry, output, true, MAX_UNPACKED);
            }
        }
        bail!("The release archive has no HavenGolf executable");
    }
    extract_zip(platform, archive, output)
}

fn extract_zip(platform: Platform, archive: impl Read + Seek, output: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(archive)?;
    ensure!(
        zip.len() <= 4000,
        "The release archive has too many entries"
    );
    if platform == Platform::Windows {
        return copy_payload(
            &mut zip.by_name(platform.executable())?,
            output,
            true,
            MAX_UNPACKED,
        );
    }
    fs::create_dir(output)?;
    let mut remaining = MAX_UNPACKED;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let Some(path) = entry.enclosed_name() else {
            bail!("The release archive has an unsafe path")
        };
        let Ok(relative) = path.strip_prefix("HavenGolf.app") else {
            continue;
        };
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "The release app bundle has an unsafe path"
        );
        ensure!(
            !entry.is_symlink(),
            "The release app bundle contains a symbolic link"
        );
        let target = output.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            let size = entry.size();
            ensure!(
                size <= remaining,
                "The release app bundle exceeds its unpacked size limit"
            );
            remaining -= size;
            fs::create_dir_all(target.parent().context("An archive entry has no parent")?)?;
            let executable = relative == Path::new(platform.executable());
            copy_payload(&mut entry, &target, executable, size)?;
        }
    }
    ensure!(
        payload_exe(platform, output).is_file() && output.join("Contents/Info.plist").is_file(),
        "The release archive has no complete HavenGolf app bundle"
    );
    Ok(())
}

fn copy_payload(input: &mut impl Read, path: &Path, executable: bool, max: u64) -> Result<()> {
    let mut out = OpenOptions::new().create_new(true).write(true).open(path)?;
    let copied = std::io::copy(&mut input.take(max + 1), &mut out)?;
    ensure!(
        copied <= max,
        "An extracted file exceeds the unpacked size limit"
    );
    if executable {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
    }
    out.flush()?;
    out.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;

    #[test]
    fn mac_updates_preserve_the_bundle_and_ignore_sibling_files() -> Result<()> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            (
                "HavenGolf.app/Contents/MacOS/havengolf",
                b"executable".as_slice(),
            ),
            ("HavenGolf.app/Contents/Info.plist", b"plist"),
            (
                "HavenGolf.app/Contents/_CodeSignature/CodeResources",
                b"signature",
            ),
            ("README.md", b"readme"),
        ] {
            writer.start_file(name, SimpleFileOptions::default())?;
            writer.write_all(data)?;
        }
        let temp = tempfile::tempdir()?;
        let output = temp.path().join("replacement");
        extract_zip(Platform::Mac, writer.finish()?, &output)?;
        assert_eq!(
            fs::read(payload_exe(Platform::Mac, &output))?,
            b"executable"
        );
        assert!(
            output
                .join("Contents/_CodeSignature/CodeResources")
                .is_file()
        );
        assert!(!output.join("README.md").exists());
        Ok(())
    }
}

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

pub(super) fn quit_application(pid: u32) {
    #[cfg(target_os = "macos")]
    if let Ok(pid) = i32::try_from(pid)
        && let Some(application) =
            objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
    {
        let _ = application.terminate();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pid;
}

pub(super) struct ManagedBrowser {
    executable: PathBuf,
    profile: PathBuf,
    companion: PathBuf,
    background_companion: PathBuf,
    signing_key: String,
}

impl ManagedBrowser {
    pub fn prepare(data_dir: &Path) -> Result<Self> {
        let executable = locate()
            .context("Brave or Chromium was not found. Use an existing browser to connect.")?;
        // Keep this directory across compatible releases. Change it when a loaded
        // companion can no longer handshake with the desktop. Chromium forwards
        // new launches to the process that already owns the directory.
        let root = data_dir.join("Portflow desktop browser v3");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&root)
            .context("Could not prepare the sign-in browser profile")?;
        let signing_key = signing_key(&root)?;
        let companion = root.join("companion");
        let background_companion = root.join("background-companion");
        fs::create_dir_all(&companion)?;
        fs::create_dir_all(&background_companion)?;
        super::write_companion(&companion, Some(&signing_key), false)?;
        super::write_companion(&background_companion, Some(&signing_key), true)?;
        let profile = root.join("profile");
        let preferences = profile.join("Default").join("Preferences");
        if !preferences.exists() {
            fs::create_dir_all(profile.join("Default"))?;
            // Chromium owns the session cookies and restores them on a browser restart.
            crate::model::write_atomic(&preferences, br#"{"session":{"restore_on_startup":1}}"#)?;
        }
        Ok(Self {
            executable,
            profile,
            companion,
            background_companion,
            signing_key,
        })
    }

    pub fn proof(&self, address: &str) -> String {
        proof(&self.signing_key, address)
    }

    pub fn open(&self, launch: &str, headless: bool) -> Result<Child> {
        let mut command = Command::new(&self.executable);
        let companion = if headless {
            &self.background_companion
        } else {
            &self.companion
        };
        command
            .arg(path_option("--user-data-dir=", &self.profile))
            .arg(path_option("--load-extension=", companion))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-mode",
                "--new-window",
            ]);
        if headless {
            command.args([
                "--headless=new",
                "--window-size=1280,900",
                "--restore-last-session",
            ]);
        }
        command
            .arg(launch)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not start the Portflow browser")
    }
}

fn proof(key: &str, address: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
    mac.update(address.as_bytes());
    format!("{:x}", mac.finalize().into_bytes())
}

fn path_option(option: &str, path: &Path) -> std::ffi::OsString {
    let mut result = std::ffi::OsString::from(option);
    result.push(path);
    result
}

fn signing_key(root: &Path) -> Result<String> {
    let file = root.join("launch-key");
    if !file.is_file() {
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        write!(
            temp,
            "{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        )?;
        if let Err(error) = temp.persist_noclobber(&file)
            && error.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(error.error.into());
        }
    }
    let key = fs::read_to_string(file)?;
    ensure!(
        key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Invalid sign-in profile key. Use an existing browser to connect."
    );
    Ok(key)
}

fn locate() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "linux")]
    if let Some(paths) = std::env::var_os("PATH") {
        for name in [
            "brave-browser",
            "brave-browser-stable",
            "brave",
            "chromium",
            "chromium-browser",
        ] {
            candidates.extend(
                std::env::split_paths(&paths)
                    .filter(|path| path.is_absolute())
                    .map(|path| path.join(name)),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut roots = vec![PathBuf::from("/Applications")];
        if let Some(dirs) = directories::BaseDirs::new() {
            roots.push(dirs.home_dir().join("Applications"));
        }
        for root in roots {
            candidates.push(root.join("Brave Browser.app/Contents/MacOS/Brave Browser"));
            candidates.push(root.join("Chromium.app/Contents/MacOS/Chromium"));
        }
    }
    #[cfg(target_os = "windows")]
    for variable in [
        "LOCALAPPDATA",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "ProgramW6432",
    ] {
        if let Some(root) = std::env::var_os(variable).map(PathBuf::from) {
            candidates.push(root.join("BraveSoftware/Brave-Browser/Application/brave.exe"));
            candidates.push(root.join("Chromium/Application/chrome.exe"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_launch_proof_is_bound_to_the_exact_loopback_address() {
        let first = proof("test-key", "http://127.0.0.1:8000/sync/key");
        assert_eq!(first.len(), 64);
        assert_ne!(first, proof("test-key", "http://127.0.0.1:8001/sync/key"));
        assert_ne!(
            first,
            proof("another-key", "http://127.0.0.1:8000/sync/key")
        );
    }
}

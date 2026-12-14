//! Establishes the SSH session and starts `wezterm cli proxy` on the
//! remote host, yielding a byte stream that speaks the mux protocol.
//! This mirrors what wezterm itself does for an `ssh_domain` with
//! `multiplexing = "WezTerm"`.

use crate::types::{ConnectionConfig, ConnectionState};
use anyhow::{anyhow, bail, Context};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wezterm_ssh::{FileDescriptor, Session, SessionEvent};

/// How long to wait for the TCP connection and SSH handshake
const CONNECT_TIMEOUT_SECS: u64 = 20;
/// Overall deadline for establishing the session, including auth
const SESSION_DEADLINE: Duration = Duration::from_secs(60);

/// Common install locations, so that the default works on a Mac where
/// the app bundle is not on the PATH of non-interactive ssh sessions.
const WEZTERM_CANDIDATES: &[&str] = &[
    "\"$(command -v wezterm)\"",
    "/Applications/WezTerm.app/Contents/MacOS/wezterm",
    "\"$HOME/Applications/WezTerm.app/Contents/MacOS/wezterm\"",
    "/opt/homebrew/bin/wezterm",
    "/usr/local/bin/wezterm",
    "/usr/bin/wezterm",
    "\"$HOME/.local/bin/wezterm\"",
    "\"$HOME/.cargo/bin/wezterm\"",
];

/// Decisions that need the user, made on behalf of the session
pub trait SessionUi {
    fn state(&self, state: ConnectionState, detail: Option<String>);
    /// Returns true if the user trusts the host
    fn verify_host(&self, message: &str) -> bool;
}

pub struct ProxyConnection {
    /// Keeps the SSH session alive
    pub session: Session,
    pub stdin: FileDescriptor,
    pub stdout: FileDescriptor,
    /// Collected stderr output of the remote proxy command; used to
    /// explain failures
    pub stderr: Arc<Mutex<String>>,
}

/// Key material written to disk for the duration of authentication only.
/// libssh discovers `<identity>-cert.pub` next to the identity file.
struct StagedIdentity {
    dir: PathBuf,
    identity: PathBuf,
}

impl StagedIdentity {
    fn new(work_dir: &str, private_key: &str, certificate: Option<&str>) -> anyhow::Result<Self> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = Path::new(work_dir).join(format!("auth-{}-{nonce}", std::process::id()));
        create_private_dir(&dir)?;
        let staged = Self {
            identity: dir.join("id"),
            dir,
        };
        write_private_file(&staged.identity, private_key)?;
        if let Some(cert) = certificate.filter(|c| !c.trim().is_empty()) {
            write_private_file(&staged.dir.join("id-cert.pub"), cert)?;
        }
        Ok(staged)
    }
}

impl Drop for StagedIdentity {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.dir) {
            log::error!(
                "failed to remove staged identity {}: {err}",
                self.dir.display()
            );
        }
    }
}

fn create_private_dir(dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private_file(path: &Path, contents: &str) -> anyhow::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let contents = contents.trim();
    file.write_all(contents.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
}

/// Single-quotes `s` for a POSIX shell
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The command that is run on the remote host
pub fn proxy_command(config: &ConnectionConfig) -> String {
    let mut args = vec!["cli"];
    if config.prefer_mux {
        args.push("--prefer-mux");
    }
    // Never spawn a new mux server: there would be nothing in it to watch
    args.push("--no-auto-start");
    args.push("proxy");
    let args = args.join(" ");

    let path = config.remote_wezterm_path.trim();
    if !path.is_empty() {
        return format!("{} {args}", shell_quote(path));
    }

    // Auto-detect. This runs under `sh` explicitly so that the syntax
    // works regardless of the user's login shell; the single quotes
    // pass through bash, zsh and fish unmodified.
    let script = format!(
        "for w in {}; do if [ -x \"$w\" ]; then exec \"$w\" {args}; fi; done; \
         echo 'wezterm was not found on the remote host; set its path in the connection settings' >&2; \
         exit 127",
        WEZTERM_CANDIDATES.join(" ")
    );
    format!("sh -c {}", shell_quote(&script))
}

fn ssh_config(config: &ConnectionConfig, identity: &Path) -> wezterm_ssh::ConfigMap {
    let mut ssh = wezterm_ssh::Config::new();
    ssh.set_option("hostname", &config.host);
    ssh.set_option("port", config.port.to_string());
    ssh.set_option("user", &config.username);
    ssh.set_option("identityfile", identity.to_string_lossy());
    ssh.set_option("identitiesonly", "yes");
    ssh.set_option("userknownhostsfile", &config.known_hosts_path);
    ssh.set_option("connecttimeout", CONNECT_TIMEOUT_SECS.to_string());
    ssh.set_option("serveraliveinterval", "30");
    ssh.set_option("wezterm_ssh_backend", "libssh");
    ssh.for_host(&config.host)
}

/// Answers an authentication prompt from libssh
fn answer_prompt(config: &ConnectionConfig, prompt: &str) -> String {
    let lower = prompt.to_lowercase();
    if lower.contains("passphrase") {
        config.passphrase.clone().unwrap_or_default()
    } else if lower.contains("password") {
        config.password.clone().unwrap_or_default()
    } else {
        String::new()
    }
}

pub fn connect(config: &ConnectionConfig, ui: &dyn SessionUi) -> anyhow::Result<ProxyConnection> {
    ui.state(
        ConnectionState::Connecting,
        Some(format!("Connecting to {}:{}", config.host, config.port)),
    );
    let staged = StagedIdentity::new(
        &config.work_dir,
        &config.private_key,
        config.certificate.as_deref(),
    )?;
    if let Some(parent) = Path::new(&config.known_hosts_path).parent() {
        create_private_dir(parent)?;
    }

    let (session, events) = Session::connect(ssh_config(config, &staged.identity))?;
    let deadline = Instant::now() + SESSION_DEADLINE;
    let mut answered_auth_prompts = 0;

    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| anyhow!("timed out connecting to {}", config.host))?;
        let event = smol::block_on(async {
            smol::future::or(async { Some(events.recv().await) }, async {
                smol::Timer::after(remaining).await;
                None
            })
            .await
        })
        .ok_or_else(|| anyhow!("timed out connecting to {}", config.host))?
        .map_err(|_| anyhow!("ssh session ended before authenticating"))?;

        match event {
            SessionEvent::Banner(banner) => {
                if let Some(banner) = banner {
                    log::debug!("ssh banner: {banner}");
                }
            }
            SessionEvent::HostVerify(verify) => {
                let trusted = ui.verify_host(&verify.message);
                smol::block_on(verify.answer(trusted))?;
            }
            SessionEvent::Authenticate(auth) => {
                ui.state(
                    ConnectionState::Authenticating,
                    Some("Authenticating".into()),
                );
                answered_auth_prompts += 1;
                if answered_auth_prompts > 6 {
                    bail!("authentication failed: the server kept asking for credentials");
                }
                let answers = auth
                    .prompts
                    .iter()
                    .map(|p| answer_prompt(config, &p.prompt))
                    .collect();
                smol::block_on(auth.answer(answers))?;
            }
            SessionEvent::HostVerificationFailed(failed) => {
                bail!(
                    "The host key for {} has changed (now {}). If this is expected, \
                     forget the saved host key in the connection settings.",
                    failed.remote_address,
                    failed.key
                );
            }
            SessionEvent::Error(err) => bail!("{err}"),
            SessionEvent::Authenticated => break,
        }
    }
    // Key material is no longer needed on disk
    drop(staged);

    let command = proxy_command(config);
    log::info!("running {command}");
    let exec =
        smol::block_on(session.exec(&command, None)).context("starting wezterm cli proxy")?;
    let mut stdin = exec.stdin;
    let mut stdout = exec.stdout;
    stdin.set_non_blocking(false)?;
    stdout.set_non_blocking(false)?;

    let stderr = Arc::new(Mutex::new(String::new()));
    {
        let stderr = Arc::clone(&stderr);
        let mut pipe = exec.stderr;
        pipe.set_non_blocking(false).ok();
        std::thread::Builder::new()
            .name("proxy-stderr".into())
            .spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let text = String::from_utf8_lossy(&buf[..n]);
                    log::warn!("remote stderr: {text}");
                    let mut collected = stderr.lock().unwrap();
                    collected.push_str(&text);
                    // Keep the most recent output only
                    if collected.len() > 4096 {
                        let cut = collected.len() - 4096;
                        let cut = (cut..collected.len())
                            .find(|&i| collected.is_char_boundary(i))
                            .unwrap_or(collected.len());
                        collected.drain(..cut);
                    }
                }
            })?;
    }
    // Reap the child so that the channel is closed once it exits
    let mut child = exec.child;
    std::thread::Builder::new()
        .name("proxy-child".into())
        .spawn(move || {
            use wezterm_ssh::Child;
            match child.wait() {
                Ok(status) => log::info!("remote proxy exited: {status:?}"),
                Err(err) => log::warn!("waiting for remote proxy: {err:#}"),
            }
        })?;

    Ok(ProxyConnection {
        session,
        stdin,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod test {
    use super::*;

    fn config(path: &str, prefer_mux: bool) -> ConnectionConfig {
        ConnectionConfig {
            host: "h".into(),
            port: 22,
            username: "u".into(),
            private_key: String::new(),
            passphrase: None,
            certificate: None,
            password: None,
            known_hosts_path: String::new(),
            work_dir: String::new(),
            remote_wezterm_path: path.into(),
            prefer_mux,
            client_name: "phone".into(),
            idle_after_secs: 30,
            suppress_when_active_secs: 120,
        }
    }

    #[test]
    fn explicit_path_is_quoted() {
        assert_eq!(
            proxy_command(&config("/Applications/My Apps/wezterm", true)),
            "'/Applications/My Apps/wezterm' cli --prefer-mux --no-auto-start proxy"
        );
    }

    #[test]
    fn auto_detect_script_runs_under_sh() {
        let cmd = proxy_command(&config("", false));
        assert!(cmd.starts_with("sh -c '"), "{cmd}");
        // A PATH that has a shell, but no wezterm
        let bin = std::env::temp_dir().join(format!("companion-path-{}", std::process::id()));
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join("sh")).ok();
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(cmd.replace("cli --no-auto-start proxy", "--version"))
            .env("PATH", &bin)
            .env("HOME", "/nonexistent")
            .output()
            .unwrap();
        std::fs::remove_dir_all(&bin).ok();
        // Either a wezterm is installed in a well known location, or we
        // get the explanatory error.
        if !output.status.success() {
            assert_eq!(output.status.code(), Some(127));
            assert!(String::from_utf8_lossy(&output.stderr).contains("was not found"));
        }
    }

    #[test]
    fn staged_identity_is_private_and_removed() {
        let dir = std::env::temp_dir().join(format!("companion-test-{}", std::process::id()));
        let staged = StagedIdentity::new(dir.to_str().unwrap(), "KEY", Some("CERT")).unwrap();
        let id = staged.identity.clone();
        assert_eq!(std::fs::read_to_string(&id).unwrap(), "KEY\n");
        assert_eq!(
            std::fs::read_to_string(staged.dir.join("id-cert.pub")).unwrap(),
            "CERT\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&id).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(staged);
        assert!(!id.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}

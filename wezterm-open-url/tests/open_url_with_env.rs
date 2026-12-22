#![cfg(all(unix, not(target_os = "macos")))]

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn create() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "wezterm-open-url-test-{}-{}-{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

// Verify extra environment variables reach the launched handler without leaking to plain calls.
#[test]
fn open_url_with_env_passes_env_to_handler() {
    if let Some(dir) = std::env::var_os("WEZTERM_OPEN_URL_TEST_DIR") {
        let dir = PathBuf::from(dir);

        wezterm_open_url::open_url_with_env(
            "https://example.com/with",
            &[
                ("XDG_ACTIVATION_TOKEN", "tok-123"),
                ("WEZTERM_TEST_EXTRA", "val-456"),
            ],
        );
        wait_for_file(&dir.join("with.done"));
        let with_out = fs::read_to_string(dir.join("with.out")).unwrap();
        assert_eq!(with_out, "https://example.com/with\ntok-123\nval-456\n");

        wezterm_open_url::open_url("https://example.com/plain");
        wait_for_file(&dir.join("plain.done"));
        let plain_out = fs::read_to_string(dir.join("plain.out")).unwrap();
        assert_eq!(plain_out, "https://example.com/plain\n<unset>\n<unset>\n");
        return;
    }

    let dir = TempDir::create();
    let script_path = dir.path().join("xdg-open");
    let script = r#"#!/bin/sh
set -eu
case "$1" in
    https://example.com/with) name=with ;;
    https://example.com/plain) name=plain ;;
    *) exit 1 ;;
esac
{
    echo "$1"
    echo "${XDG_ACTIVATION_TOKEN-<unset>}"
    echo "${WEZTERM_TEST_EXTRA-<unset>}"
} > "$WEZTERM_OPEN_URL_TEST_DIR/$name.out"
: > "$WEZTERM_OPEN_URL_TEST_DIR/$name.done"
exit 0
"#;
    {
        let mut file = File::create(&script_path).unwrap();
        file.write_all(script.as_bytes()).unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o755))
            .unwrap();
    }

    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "open_url_with_env_passes_env_to_handler",
            "--nocapture",
        ])
        .env("PATH", dir.path())
        .env("WEZTERM_OPEN_URL_TEST_DIR", dir.path())
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("WEZTERM_TEST_EXTRA")
        .status()
        .unwrap();
    assert!(status.success(), "child test process failed: {status}");
    assert!(dir.path().join("with.done").exists());
    assert!(dir.path().join("plain.done").exists());
}

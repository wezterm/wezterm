use std::convert::TryFrom;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;

struct TestFile(PathBuf);

impl TestFile {
    fn create(contents: &[u8]) -> (Self, File) {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let path = std::env::temp_dir().join(format!(
            "portable-pty-{}-{}",
            std::process::id(),
            nonce.as_nanos()
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&path)
            .unwrap();
        let guard = Self(path);
        file.write_all(contents).unwrap();
        (guard, file)
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn pty_spawn_reports_missing_interpreter() {
    let interpreter = "/dev/portable-pty-test-missing-interpreter";
    assert!(!std::path::Path::new(interpreter).exists());
    let (script, file) = TestFile::create(format!("#!{interpreter}\n").as_bytes());
    drop(file);
    let pty = UnixPtySystem::default()
        .openpty(PtySize::default())
        .unwrap();

    match pty.slave.spawn_command(CommandBuilder::new(&script.0)) {
        Err(err) => assert_eq!(
            err.downcast_ref::<io::Error>()
                .and_then(io::Error::raw_os_error),
            Some(libc::ENOENT),
            "{err:#}"
        ),
        Ok(mut child) => panic!("expected an exec error, got child exit {:?}", child.wait()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn enumeration_marks_descriptors_opened_after_preparation() {
    let mut descriptors = DescriptorScan::prepare().unwrap();
    // Leave nothing for the brute-force range so only enumeration can find
    // the descriptor.
    descriptors.scan_end = 2;
    let (_path, file) = TestFile::create(b"");
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, high_fd_target()) };
    assert!(fd >= 3, "{}", io::Error::last_os_error());
    let _opened_late = unsafe { File::from_raw_fd(fd) };
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC,
        0
    );

    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "{}", io::Error::last_os_error());
    if pid == 0 {
        let marked = descriptors.mark_enumerated_fds().is_ok()
            && unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC != 0;
        unsafe { libc::_exit(if marked { 0 } else { 1 }) };
    }
    let mut status = 0;
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "status {:#x}",
        status
    );
}

fn high_fd_target() -> RawFd {
    let mut limit = mem::MaybeUninit::<libc::rlimit>::uninit();
    let soft_limit = unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()), 0);
        limit.assume_init().rlim_cur
    };
    RawFd::try_from(soft_limit.saturating_sub(1))
        .unwrap_or(RawFd::MAX)
        .min(512)
}

#[test]
fn pty_spawn_does_not_inherit_extra_descriptors() {
    let (path, file) = TestFile::create(b"");
    // Place the leaked descriptor well above the low numbers so the
    // non-close_range fallback must reach the highest open descriptor.
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, high_fd_target()) };
    assert!(fd >= 3, "{}", io::Error::last_os_error());
    let _leaked = unsafe { File::from_raw_fd(fd) };
    // The child check is negated, so make sure `/dev/fd/N` would identify an
    // inherited descriptor; otherwise the test could pass vacuously.
    let via_dev_fd = std::fs::metadata(format!("/dev/fd/{fd}")).unwrap();
    let original = std::fs::metadata(&path.0).unwrap();
    assert_eq!(
        (via_dev_fd.dev(), via_dev_fd.ino()),
        (original.dev(), original.ino())
    );
    let pty = UnixPtySystem::default()
        .openpty(PtySize::default())
        .unwrap();
    let mut command = CommandBuilder::new("/bin/sh");
    command.args(["-c", "! test \"$1\" -ef \"$2\"", "sh"]);
    command.arg(format!("/dev/fd/{fd}"));
    command.arg(&path.0);

    assert!(pty
        .slave
        .spawn_command(command)
        .unwrap()
        .wait()
        .unwrap()
        .success());
}

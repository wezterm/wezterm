use super::WinChild;
use crate::cmdbuilder::CommandBuilder;
use crate::win::procthreadattr::ProcThreadAttributeList;
use anyhow::{bail, ensure, Error};
use filedescriptor::{FileDescriptor, OwnedHandle};
use lazy_static::lazy_static;
use shared_library::shared_library;
use std::ffi::OsString;
use std::io::Error as IoError;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::{mem, ptr};
use windows_sys::core::HRESULT;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, S_OK};
use windows_sys::Win32::System::Console::COORD;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

pub type HPCON = HANDLE;

pub const PSEUDOCONSOLE_INHERIT_CURSOR: u32 = 0x1;
pub const PSEUDOCONSOLE_RESIZE_QUIRK: u32 = 0x2;
pub const PSEUDOCONSOLE_WIN32_INPUT_MODE: u32 = 0x4;
#[allow(dead_code)]
pub const PSEUDOCONSOLE_PASSTHROUGH_MODE: u32 = 0x8;

shared_library!(ConPtyFuncs,
    pub fn CreatePseudoConsole(
        size: COORD,
        hInput: HANDLE,
        hOutput: HANDLE,
        flags: u32,
        hpc: *mut HPCON
    ) -> HRESULT,
    pub fn ResizePseudoConsole(hpc: HPCON, size: COORD) -> HRESULT,
    pub fn ClosePseudoConsole(hpc: HPCON),
);

fn load_default_conpty() -> ConPtyFuncs {
    // If the kernel doesn't export these functions then their system is
    // too old and we cannot run.
    let kernel = ConPtyFuncs::open(Path::new("kernel32.dll")).expect(
        "this system does not support conpty.  Windows 10 October 2018 or newer is required",
    );

    // We prefer to use a sideloaded conpty.dll and openconsole.exe host deployed
    // alongside the application.  We check for this after checking for kernel
    // support so that we don't try to proceed and do something crazy.
    if let Ok(sideloaded) = ConPtyFuncs::open(Path::new("conpty.dll")) {
        sideloaded
    } else {
        kernel
    }
}

/// A conpty implementation, and how to create pseudo consoles with it.
#[derive(Clone)]
struct ConPty {
    funcs: Arc<ConPtyFuncs>,
    extra_flags: u32,
}

impl ConPty {
    fn load_default() -> Self {
        Self {
            funcs: Arc::new(load_default_conpty()),
            extra_flags: 0,
        }
    }
}

lazy_static! {
    /// The implementation that new pseudo consoles are created with.
    static ref CURRENT_CONPTY: Mutex<ConPty> = Mutex::new(ConPty::load_default());
}

/// Use the `conpty.dll` at `path` for the pseudo consoles created from now on.
/// Pseudo consoles that already exist keep the implementation they were
/// created with.
///
/// `path` may be just a file name, which is then looked up in the standard
/// `LoadLibrary` search order. That includes the current directory and the
/// `PATH`, so prefer a full path.
///
/// The matching `OpenConsole.exe` should be deployed next to the `conpty.dll`.
/// If it is missing, `conpty.dll` falls back to the `conhost.exe` of the system.
///
/// `extra_flags` are passed to `CreatePseudoConsole` in addition to the usual
/// ones. The flags that a redistributable `conpty.dll` knows depend on its
/// version; see `winconpty.h` in the Windows Terminal repository.
pub fn set_conpty_impl(path: &Path, extra_flags: u32) -> Result<(), shared_library::LoadingError> {
    let funcs = Arc::new(ConPtyFuncs::open(path)?);
    *CURRENT_CONPTY.lock().unwrap() = ConPty { funcs, extra_flags };
    Ok(())
}

/// Undo `set_conpty_impl`: the pseudo consoles created from now on use the
/// default implementation again, until another one is set.
///
/// The default is a `conpty.dll` deployed alongside the application if there is
/// one, and otherwise the implementation in `kernel32.dll`.
pub fn reset_conpty_impl() {
    *CURRENT_CONPTY.lock().unwrap() = ConPty::load_default();
}

pub struct PseudoCon {
    con: HPCON,
    funcs: Arc<ConPtyFuncs>,
}

unsafe impl Send for PseudoCon {}
unsafe impl Sync for PseudoCon {}

impl Drop for PseudoCon {
    fn drop(&mut self) {
        unsafe { (self.funcs.ClosePseudoConsole)(self.con) };
    }
}

impl PseudoCon {
    pub fn new(size: COORD, input: FileDescriptor, output: FileDescriptor) -> Result<Self, Error> {
        let mut con: HPCON = INVALID_HANDLE_VALUE;
        let ConPty { funcs, extra_flags } = CURRENT_CONPTY.lock().unwrap().clone();
        let result = unsafe {
            (funcs.CreatePseudoConsole)(
                size,
                input.as_raw_handle(),
                output.as_raw_handle(),
                PSEUDOCONSOLE_INHERIT_CURSOR
                    | PSEUDOCONSOLE_RESIZE_QUIRK
                    | PSEUDOCONSOLE_WIN32_INPUT_MODE
                    | extra_flags,
                &mut con,
            )
        };
        ensure!(
            result == S_OK,
            "failed to create pseudo console: HRESULT {}",
            result
        );
        Ok(Self { con, funcs })
    }

    pub fn resize(&self, size: COORD) -> Result<(), Error> {
        let result = unsafe { (self.funcs.ResizePseudoConsole)(self.con, size) };
        ensure!(
            result == S_OK,
            "failed to resize console to {}x{}: HRESULT: {}",
            size.X,
            size.Y,
            result
        );
        Ok(())
    }

    pub fn spawn_command(&self, cmd: CommandBuilder) -> anyhow::Result<WinChild> {
        let mut si: STARTUPINFOEXW = unsafe { mem::zeroed() };
        si.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
        // Explicitly set the stdio handles as invalid handles otherwise
        // we can end up with a weird state where the spawned process can
        // inherit the explicitly redirected output handles from its parent.
        // For example, when daemonizing wezterm-mux-server, the stdio handles
        // are redirected to a log file and the spawned process would end up
        // writing its output there instead of to the pty we just created.
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;

        let mut attrs = ProcThreadAttributeList::with_capacity(1)?;
        attrs.set_pty(self.con)?;
        si.lpAttributeList = attrs.as_mut_ptr();

        let mut pi: PROCESS_INFORMATION = unsafe { mem::zeroed() };

        let (mut exe, mut cmdline) = cmd.cmdline()?;
        let cmd_os = OsString::from_wide(&cmdline);

        let cwd = cmd.current_directory();

        let res = unsafe {
            CreateProcessW(
                exe.as_mut_slice().as_mut_ptr(),
                cmdline.as_mut_slice().as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                cmd.environment_block().as_mut_slice().as_mut_ptr() as *mut _,
                cwd.as_ref()
                    .map(|c| c.as_slice().as_ptr())
                    .unwrap_or(ptr::null()),
                &mut si.StartupInfo,
                &mut pi,
            )
        };
        if res == 0 {
            let err = IoError::last_os_error();
            let msg = format!(
                "CreateProcessW `{:?}` in cwd `{:?}` failed: {}",
                cmd_os,
                cwd.as_ref().map(|c| OsString::from_wide(c)),
                err
            );
            log::error!("{}", msg);
            bail!("{}", msg);
        }

        // Make sure we close out the thread handle so we don't leak it;
        // we do this simply by making it owned
        let _main_thread = unsafe { OwnedHandle::from_raw_handle(pi.hThread as _) };
        let proc = unsafe { OwnedHandle::from_raw_handle(pi.hProcess as _) };

        Ok(WinChild {
            proc: Mutex::new(proc),
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::{native_pty_system, PtySize};

    fn current_funcs() -> Arc<ConPtyFuncs> {
        CURRENT_CONPTY.lock().unwrap().funcs.clone()
    }

    /// The implementation is shared by the whole process, so one test does it all.
    #[test]
    fn select_conpty() {
        let default = current_funcs();
        assert!(set_conpty_impl(Path::new("no-such-conpty.dll"), 0).is_err());
        assert!(
            Arc::ptr_eq(&default, &current_funcs()),
            "a library that does not load leaves the current one alone"
        );

        // kernel32 exports the same functions, so it can stand in for a
        // redistributable.
        set_conpty_impl(Path::new("kernel32.dll"), 0).unwrap();
        let selected = current_funcs();
        assert!(!Arc::ptr_eq(&default, &selected));
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();

        reset_conpty_impl();
        assert!(!Arc::ptr_eq(&selected, &current_funcs()));

        // The existing pty still works with the library that made it.
        pair.master
            .resize(PtySize {
                rows: 30,
                cols: 100,
                ..PtySize::default()
            })
            .unwrap();
    }
}

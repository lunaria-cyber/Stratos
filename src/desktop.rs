//! The few things that need Windows itself: safe token storage, shortcuts,
//! and bringing the running window forward.

use std::path::{Path, PathBuf};

use anyhow::Result;

pub const WINDOW_TITLE: &str = "Stratos";

/// `%LOCALAPPDATA%\Programs\Stratos`, the usual place for per-user programs.
pub fn install_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("Programs").join("Stratos"))
}

/// True when Stratos already runs from its installed place.
pub fn is_installed() -> bool {
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else {
        return false;
    };
    match (exe.parent().and_then(|p| p.canonicalize().ok()), dir.canonicalize()) {
        (Some(here), Ok(there)) => here == there,
        _ => false,
    }
}

/// "C:" for a path on that disk.
pub fn disk_name(path: &Path) -> String {
    let first = path.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
    first.map_or_else(|| "this disk".into(), |n| if n == "/" { "this disk".into() } else { n.to_uppercase() })
}

#[cfg(windows)]
mod imp {
    use super::*;
    use anyhow::Context;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

    const TARGET: &str = "Stratos/github-token";

    /// Kept in Windows Credential Manager, never in a file.
    pub fn store_token(token: &str) -> Result<()> {
        let mut target: Vec<u16> = HSTRING::from(TARGET).to_vec();
        target.push(0);
        let mut user: Vec<u16> = HSTRING::from("github").to_vec();
        user.push(0);
        let mut blob = token.as_bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&credential, 0) }.context("Windows would not save the token")
    }

    pub fn load_token() -> Option<String> {
        let mut found = std::ptr::null_mut();
        unsafe {
            CredReadW(&HSTRING::from(TARGET), CRED_TYPE_GENERIC, None, &mut found).ok()?;
            let credential = &*found;
            let bytes = std::slice::from_raw_parts(credential.CredentialBlob, credential.CredentialBlobSize as usize);
            let token = String::from_utf8(bytes.to_vec()).ok();
            CredFree(found as *const _);
            token.filter(|t| !t.is_empty())
        }
    }

    pub fn forget_token() -> Result<()> {
        match unsafe { CredDeleteW(&HSTRING::from(TARGET), CRED_TYPE_GENERIC, None) } {
            Err(error) if error.code() != ERROR_NOT_FOUND.to_hresult() => {
                Err(error).context("Windows would not remove the token")
            }
            _ => Ok(()),
        }
    }

    fn shortcut(at: &Path, target: &Path) -> Result<()> {
        let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let exe = wide(target);
            link.SetPath(PCWSTR(exe.as_ptr()))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(PCWSTR(wide(dir).as_ptr()))?;
            }
            link.SetDescription(windows::core::w!("Stratos game launcher"))?;
            let file: IPersistFile = link.cast()?;
            file.Save(PCWSTR(wide(at).as_ptr()), true)?;
        }
        Ok(())
    }

    /// Copies Stratos to its permanent place and adds Start menu and desktop
    /// shortcuts. Returns the installed program.
    pub fn install_to_pc() -> Result<PathBuf> {
        let dir = install_dir().context("could not find your programs folder")?;
        std::fs::create_dir_all(&dir)?;
        let exe = dir.join("Stratos.exe");
        if !is_installed() {
            std::fs::copy(std::env::current_exe()?, &exe).context("could not copy Stratos into place")?;
        }
        let menu = dirs::config_dir()
            .context("could not find the Start menu")?
            .join("Microsoft\\Windows\\Start Menu\\Programs");
        std::fs::create_dir_all(&menu)?;
        shortcut(&menu.join("Stratos.lnk"), &exe).context("could not add the Start menu shortcut")?;
        if let Some(desktop) = dirs::desktop_dir() {
            shortcut(&desktop.join("Stratos.lnk"), &exe).context("could not add the desktop shortcut")?;
        }
        Ok(exe)
    }

    /// Bytes this person can still use on the disk that holds `path`.
    pub fn free_space(path: &Path) -> Option<u64> {
        let folder = path.ancestors().find(|p| p.is_dir())?;
        let mut free = 0;
        let folder = HSTRING::from(folder.as_os_str());
        unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&folder, Some(&mut free), None, None) }
            .ok()?;
        Some(free)
    }

    /// Keeps the PC from going to sleep by itself while this exists.
    pub struct Awake;

    impl Awake {
        pub fn new() -> Self {
            use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            Self
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }

    /// The Stratos window, so that a dialog opens in front of it and not behind.
    pub struct Window(raw_window_handle::Win32WindowHandle);

    impl raw_window_handle::HasWindowHandle for Window {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            // The window lives as long as the program does.
            Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0.into()) })
        }
    }

    impl raw_window_handle::HasDisplayHandle for Window {
        fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Ok(raw_window_handle::DisplayHandle::windows())
        }
    }

    pub fn dialog() -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new();
        let window = unsafe { FindWindowW(windows::core::w!("Window Class"), &HSTRING::from(WINDOW_TITLE)) };
        match window.ok().and_then(|w| std::num::NonZeroIsize::new(w.0 as isize)) {
            Some(handle) => dialog.set_parent(&Window(raw_window_handle::Win32WindowHandle::new(handle))),
            None => dialog,
        }
    }

    pub fn focus_running() {
        unsafe {
            if let Ok(window) = FindWindowW(windows::core::w!("Window Class"), &HSTRING::from(WINDOW_TITLE)) {
                let _ = ShowWindow(window, SW_RESTORE);
                let _ = SetForegroundWindow(window);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn store_token(_: &str) -> Result<()> {
        anyhow::bail!("on this system, set the STRATOS_TOKEN environment variable instead")
    }
    pub fn load_token() -> Option<String> {
        std::env::var("STRATOS_TOKEN").ok().filter(|t| !t.is_empty())
    }
    pub fn forget_token() -> Result<()> {
        Ok(())
    }
    pub fn install_to_pc() -> Result<PathBuf> {
        anyhow::bail!("shortcuts are only available on Windows")
    }
    pub struct Awake;
    impl Awake {
        pub fn new() -> Self {
            Self
        }
    }
    pub fn free_space(_: &Path) -> Option<u64> {
        None
    }
    pub fn dialog() -> rfd::FileDialog {
        rfd::FileDialog::new()
    }
    pub fn focus_running() {}
}

pub use imp::*;

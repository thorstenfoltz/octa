//! Platform / packaging detection.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// True when Octa is running as an MSIX package installed from the Microsoft
/// Store. Store packages always live under a `WindowsApps` directory; nothing
/// else does, so a path check is sufficient and needs no Windows API. Cached
/// for the process lifetime (packaging never changes mid-run).
///
// ponytail: path heuristic; swap to GetCurrentPackageFullName (windows-sys)
// if it ever misfires.
pub fn is_store_packaged() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        std::env::current_exe()
            .map(|p| path_is_packaged(&p))
            .unwrap_or(false)
    })
}

/// Nanoseconds since 1970, never the same twice in one process: the stamp
/// in every fresh id. The macOS clock ticks in microseconds, so two ids
/// minted back to back read the same time there and one library hid the
/// other; a repeat is moved one past the last stamp handed out.
pub fn unique_nanos() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let last = LAST.update(Ordering::Relaxed, Ordering::Relaxed, |l| now.max(l + 1));
    now.max(last + 1)
}

/// Octa's own page in the Microsoft Store app. It shows an **Update** button
/// when a newer version is out, so a Store copy can be updated at once rather
/// than whenever the Store gets round to it. Opening it sends no request from
/// Octa, unlike the GitHub check a Store copy has to do without.
pub const STORE_PAGE_URI: &str = "ms-windows-store://pdp/?ProductId=9PF9BVRT9PX4";

fn path_is_packaged(path: &Path) -> bool {
    // Substring match (not Path::components) so the test is portable: on Linux
    // a backslash path is a single component, but a lowercased substring scan
    // works regardless of separator, and on Windows current_exe() yields a real
    // `...\WindowsApps\...` path.
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains(r"\windowsapps\") || lower.contains("/windowsapps/")
}

/// `<PackageFamilyName>!Octa` when running from the Store package, the id its
/// toasts and taskbar entry carry. `None` for the zip / installer copy.
#[cfg(windows)]
pub fn package_app_id() -> Option<String> {
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    let mut len: u32 = 0;
    // SAFETY: a null buffer with length 0 asks for the required length; an
    // unpackaged process gets APPMODEL_ERROR_NO_PACKAGE instead.
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, std::ptr::null_mut()) };
    if rc != ERROR_INSUFFICIENT_BUFFER || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` UTF-16 units, the size the first call asked for.
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, buf.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    let family = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
    Some(format!("{family}!Octa"))
}

/// Register an app identity for toasts from an unpackaged exe:
/// `HKCU\Software\Classes\AppUserModelId\<id>` with `DisplayName` and
/// `IconUri`. Per user, no admin.
#[cfg(windows)]
pub fn register_app_user_model_id(
    id: &str,
    display_name: &str,
    icon: Option<&Path>,
) -> std::io::Result<()> {
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    reg_set_sz(&key, "DisplayName", display_name)?;
    if let Some(icon) = icon {
        reg_set_sz(&key, "IconUri", &icon.to_string_lossy())?;
    }
    Ok(())
}

#[cfg(windows)]
fn reg_set_sz(subkey: &str, name: &str, value: &str) -> std::io::Result<()> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (k, n, v) = (wide(subkey), wide(name), wide(value));
    // SAFETY: three NUL-terminated UTF-16 buffers that outlive the call; the
    // size is in bytes and includes the terminator, as REG_SZ requires.
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ptr(),
            REG_SZ,
            v.as_ptr().cast(),
            (v.len() * 2) as u32,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(rc as i32))
    }
}

/// Set the window's *large* icon, the one the Windows taskbar and Alt+Tab
/// show. egui sets only the small (title-bar) one, so without this the
/// taskbar keeps the icon baked into octa.exe whatever colour the user picked.
/// Windows ignores it for the Store copy, whose taskbar icon comes from the
/// package. No-op on other platforms.
pub fn set_taskbar_icon(
    window: &impl raw_window_handle::HasWindowHandle,
    rgba: &[u8],
    width: u32,
    height: u32,
) {
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateIcon, ICON_BIG, SendMessageW, WM_SETICON,
        };
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        // winit's own recipe (`RgbaIcon::into_windows_icon`): BGRA colour
        // bits plus an AND mask derived from the alpha.
        let mut bgra = rgba.to_vec();
        let mut and_mask = Vec::with_capacity(bgra.len() / 4);
        for px in bgra.as_chunks_mut::<4>().0 {
            and_mask.push(px[3].wrapping_sub(u8::MAX));
            px.swap(0, 2);
        }
        // SAFETY: both buffers live across the call and hold width * height
        // pixels, as CreateIcon expects for 32 bits per pixel.
        let icon = unsafe {
            CreateIcon(
                std::ptr::null_mut(),
                width as i32,
                height as i32,
                1,
                32,
                and_mask.as_ptr(),
                bgra.as_ptr(),
            )
        };
        if icon.is_null() {
            return;
        }
        // ponytail: the previous big icon is not destroyed, one small HICON
        // per colour change for the life of the process.
        // SAFETY: a valid HWND from the live window and an HICON just created.
        unsafe {
            SendMessageW(
                win.hwnd.get() as _,
                WM_SETICON,
                ICON_BIG as usize,
                icon as isize,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (window, rgba, width, height);
    }
}

/// Open a web address, a `mailto:` or a file or folder with whatever the
/// system opens it with. The error only says the opener could not be
/// started; what it does next is out of sight.
#[cfg(not(target_os = "windows"))]
pub fn open_with_system(target: &str) -> std::io::Result<()> {
    let bin = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(bin)
        .arg(target)
        .spawn()
        .map(drop)
}

/// [`open_with_system`] on Windows hands the target to the shell directly.
/// Never through `cmd /C start`: Rust quotes an argument only when it holds a
/// space, and cmd.exe reads `&` as "next command", so every sign-in address
/// (its parameters are joined by `&`) arrived cut off after the first one.
#[cfg(target_os = "windows")]
pub fn open_with_system(target: &str) -> std::io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (verb, file) = (wide("open"), wide(target));
    // SAFETY: two NUL-terminated UTF-16 buffers that outlive the call; the
    // other pointers may be null.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    // Above 32 is success. Below, the shell's own codes, which Windows only
    // explains (in the user's language) as the error numbers they stand for.
    let os_error = match code {
        33.. => return Ok(()),
        0 | 8 => 8,            // out of memory
        26 => 32,              // SE_ERR_SHARE: ERROR_SHARING_VIOLATION
        27 | 31 => 1155,       // SE_ERR_ASSOCINCOMPLETE, SE_ERR_NOASSOC: ERROR_NO_ASSOCIATION
        28..=30 => 1156,       // SE_ERR_DDE*: ERROR_DDE_FAIL
        32 => 1157,            // SE_ERR_DLLNOTFOUND: ERROR_DLL_NOT_FOUND
        other => other as i32, // 2, 3, 5, 11 are error numbers already
    };
    Err(std::io::Error::from_raw_os_error(os_error))
}

/// Show `path` in the system's file manager, never waited for. Finder and
/// Explorer select it. On Linux the freedesktop file-manager interface
/// selects it in Files, Dolphin, Nemo, Thunar, Caja and the others that
/// offer it; where none answers, or `dbus-send` is missing, the folder opens
/// with nothing selected.
pub fn reveal_in_file_manager(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(drop)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // One raw piece in explorer's documented form: Rust's own quoting
        // would wrap `/select,` in the quotes too. A Windows path holds no `"`.
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(drop)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let folder = path.parent().unwrap_or(path).to_path_buf();
        let open_folder = move || open_with_system(&folder.to_string_lossy());
        let Some(item) = show_items_arg(path) else {
            return open_folder();
        };
        let show = std::process::Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.FileManager1",
                "--type=method_call",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
            ])
            .arg(item)
            .arg("string:")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let Ok(mut show) = show else {
            return open_folder();
        };
        // Waited for on a thread of its own: a file manager that is not
        // running yet is started first, which takes a moment.
        std::thread::spawn(move || {
            if !show.wait().is_ok_and(|status| status.success()) {
                let _ = open_folder();
            }
        });
        Ok(())
    }
}

/// `dbus-send`'s spelling of a one-item list holding `path`'s `file://`
/// address. Its list syntax splits on commas, so they are escaped too.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn show_items_arg(path: &Path) -> Option<String> {
    let uri = url::Url::from_file_path(path).ok()?;
    Some(format!("array:string:{}", uri.as_str().replace(',', "%2C")))
}

/// A [`Command`] for a command-line tool (`az`, `git`, `claude`). Every tool
/// Octa runs starts here, for two Windows reasons:
///
/// - Many are installed as `<name>.cmd` (`az`, `gcloud`, whatever npm puts
///   there), and `Command` looks for `<name>.exe` alone.
/// - A console program started by a windowed one opens a console window,
///   which flashes up even when its output is captured.
pub fn tool_command(name: &str) -> Command {
    let mut cmd = if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        Command::new(windows_tool_name(name, &dirs))
    } else {
        Command::new(name)
    };
    hide_console(&mut cmd);
    cmd
}

/// `<name>.cmd` when `dirs` hold that and no `<name>.exe`, else `name`.
fn windows_tool_name(name: &str, dirs: &[PathBuf]) -> String {
    let there = |file: &str| dirs.iter().any(|d| d.join(file).is_file());
    let wrapper = format!("{name}.cmd");
    if !there(&format!("{name}.exe")) && there(&wrapper) {
        wrapper
    } else {
        name.to_string()
    }
}

fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Bytes of memory a large result may still take, `None` when the system does
/// not say. Asking for more than there is ends the whole program, so a table
/// that can grow without bound is measured against this before it is made.
#[cfg(target_os = "linux")]
pub fn free_memory() -> Option<u64> {
    let free = available(&std::fs::read_to_string("/proc/meminfo").ok()?)?;
    // A container may be allowed less than the machine has ("max" = as much).
    // Its own use is no help: it counts cached files, which can be given back.
    let limit = std::fs::read_to_string("/sys/fs/cgroup/memory.max").ok();
    let limit = limit.and_then(|max| max.trim().parse().ok());
    Some(free.min(limit.unwrap_or(u64::MAX)))
}

/// `MemAvailable` of `/proc/meminfo`, in bytes: free memory plus what the
/// system gives back when asked.
#[cfg(target_os = "linux")]
fn available(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// See the Linux one. All memory of the machine: macOS writes what does not fit
/// to disk instead of refusing it, and has no plain figure for what is left.
#[cfg(all(unix, not(target_os = "linux")))]
pub fn free_memory() -> Option<u64> {
    // SAFETY: `sysconf` takes a constant and touches no memory of ours.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    u64::try_from(pages)
        .ok()?
        .checked_mul(u64::try_from(size).ok()?)
}

/// See the Linux one.
#[cfg(windows)]
pub fn free_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a struct of plain numbers, for which all zeros is a valid value.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `status` is a live MEMORYSTATUSEX that names its own length.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status.ullAvailPhys)
}

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;

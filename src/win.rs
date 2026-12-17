//! Thin, safe-ish wrappers over the Win32 / Shell APIs PadPortal needs.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Foundation::{CloseHandle, HANDLE, SIZE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    HGDIOBJ, ReleaseDC,
};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegSetValueExW,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetExitCodeProcess, GetProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_Programs, IEnumShellItems, IShellItem, IShellItem2,
    IShellItemImageFactory, IShellLinkW, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS,
    SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetKnownFolderItem, SHGetKnownFolderPath, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR};

/// Initialise COM (STA) for the calling thread. Safe to call repeatedly.
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

pub fn start_menu_programs() -> Option<PathBuf> {
    com_init();
    unsafe {
        SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok().map(|p| PathBuf::from(take_pwstr(p)))
    }
}

pub fn create_shortcut(
    lnk: &Path,
    target: &Path,
    args: &str,
    icon: &Path,
    description: &str,
) -> windows::core::Result<()> {
    com_init();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        link.SetArguments(&HSTRING::from(args))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
        link.SetDescription(&HSTRING::from(description))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Start menu apps (the shell "Apps" folder: same list as All apps in Start)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct StartApp {
    pub name: String,
    /// Apps-folder parsing name: "Family_publisher!AppId" for packaged apps,
    /// or a (known-folder relative) path / AUMID for desktop apps.
    pub id: String,
    /// Resolved target for desktop shortcuts, if any.
    pub target: Option<PathBuf>,
}

impl StartApp {
    pub fn package_family(&self) -> Option<&str> {
        package_family_of(&self.id)
    }
}

pub fn package_family_of(id: &str) -> Option<&str> {
    let (fam, _) = id.split_once('!')?;
    fam.contains('_').then_some(fam)
}

// PKEY_Link_TargetParsingPath {B9B4B3FC-2B51-4A42-B5D8-324146AFCF25}, 2
const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25), pid: 2 };

fn apps_item(id: &str) -> windows::core::Result<IShellItem> {
    com_init();
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(format!("shell:AppsFolder\\{id}")), None) }
}

pub fn list_start_apps() -> Vec<StartApp> {
    com_init();
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return out;
        };
        loop {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else { break };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
            let id = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_pwstr).unwrap_or_default();
            if name.is_empty() || id.is_empty() {
                continue;
            }
            let target = item
                .cast::<IShellItem2>()
                .ok()
                .and_then(|i2| i2.GetString(&PKEY_LINK_TARGET_PARSING_PATH).ok())
                .map(take_pwstr)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            out.push(StartApp { name, id, target });
        }
    }
    out
}

/// Look up a single Start menu app by id (used when launching a wrapped game).
pub fn find_start_app(id: &str) -> Option<StartApp> {
    let item = apps_item(id).ok()?;
    unsafe {
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
        let target = item
            .cast::<IShellItem2>()
            .ok()
            .and_then(|i2| i2.GetString(&PKEY_LINK_TARGET_PARSING_PATH).ok())
            .map(take_pwstr)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        Some(StartApp { name, id: id.to_string(), target })
    }
}

/// Premultiplied RGBA image.
#[derive(Clone)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// The app's icon as shown by the shell, at (at least) `size` pixels.
pub fn app_icon(id: &str, size: i32) -> Option<Rgba> {
    let item = apps_item(id).ok()?;
    unsafe {
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = hbitmap_to_rgba(hbm);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        img
    }
}

unsafe fn hbitmap_to_rgba(hbm: HBITMAP) -> Option<Rgba> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(HGDIOBJ(hbm.0), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, hbm, 0, h as u32, Some(bgra.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
        // Some shell bitmaps are straight alpha rather than premultiplied: detect and fix.
        let straight = has_alpha && bgra.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        let mut rgba = Vec::with_capacity(bgra.len());
        for p in bgra.chunks_exact(4) {
            let a = if has_alpha { p[3] } else { 255 };
            let pm = |c: u8| if straight { ((c as u16 * a as u16 + 127) / 255) as u8 } else { c };
            rgba.extend_from_slice(&[pm(p[2]), pm(p[1]), pm(p[0]), a]);
        }
        Some(Rgba { width: w as u32, height: h as u32, data: rgba })
    }
}

/// Launch a Start menu app exactly like clicking it. Returns the process id when Windows gives one.
pub fn launch_app(id: &str) -> Result<Option<u32>, String> {
    com_init();
    let file = HSTRING::from(format!("shell:AppsFolder\\{id}"));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut sei).map_err(|e| e.message())?;
        if sei.hProcess.is_invalid() || sei.hProcess.0.is_null() {
            return Ok(None);
        }
        let pid = GetProcessId(sei.hProcess);
        let _ = CloseHandle(sei.hProcess);
        Ok((pid != 0).then_some(pid))
    }
}

/// Run a program elevated (UAC prompt) and wait for it. Returns its exit code.
pub fn run_elevated_and_wait(exe: &Path, params: &str) -> Result<u32, String> {
    com_init();
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    let verb = HSTRING::from("runas");
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut sei).map_err(|e| e.message())?;
        if sei.hProcess.is_invalid() || sei.hProcess.0.is_null() {
            return Ok(0);
        }
        WaitForSingleObject(sei.hProcess, u32::MAX);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(sei.hProcess, &mut code);
        let _ = CloseHandle(sei.hProcess);
        Ok(code)
    }
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

pub struct ProcInfo {
    pub pid: u32,
    pub parent: u32,
    pub exe_name: String,
}

pub fn processes() -> Vec<ProcInfo> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(ProcInfo {
                    pid: e.th32ProcessID,
                    parent: e.th32ParentProcessID,
                    exe_name: String::from_utf16_lossy(&e.szExeFile[..len]),
                });
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Full image path and package family name (if packaged) of a process.
pub fn process_identity(pid: u32) -> (Option<PathBuf>, Option<String>) {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (None, None) };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let path = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()
            .map(|_| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
        let mut fbuf = vec![0u16; 256];
        let mut flen = fbuf.len() as u32;
        let fam = (GetPackageFamilyName(h, &mut flen, Some(PWSTR(fbuf.as_mut_ptr()))).0 == 0)
            .then(|| String::from_utf16_lossy(&fbuf[..(flen as usize).saturating_sub(1)]));
        let _ = CloseHandle(h);
        (path, fam)
    }
}

// ---------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------

/// A named mutex; `try_own` succeeds for exactly one process at a time.
pub struct NamedMutex(HANDLE);

impl NamedMutex {
    pub fn new(name: &str) -> Option<NamedMutex> {
        unsafe { CreateMutexW(None, false, &HSTRING::from(name)).ok().map(NamedMutex) }
    }
    pub fn try_own(&self, wait_ms: u32) -> bool {
        let r = unsafe { WaitForSingleObject(self.0, wait_ms) };
        r == WAIT_OBJECT_0 || r == WAIT_ABANDONED
    }
    pub fn release(&self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
        }
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn message_box(title: &str, text: &str, warning: bool) {
    let icon = if warning { MB_ICONWARNING } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | icon);
    }
}

/// Yes/No question; true if the user picked Yes.
pub fn confirm(title: &str, text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// Create/overwrite a key under HKEY_CURRENT_USER with the given values.
pub fn write_user_reg_key(subkey: &str, strings: &[(&str, String)], dwords: &[(&str, u32)]) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let r = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        if r.is_err() {
            return Err(format!("registry error {}", r.0));
        }
        for (name, value) in strings {
            let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let _ = RegSetValueExW(key, &HSTRING::from(*name), None, REG_SZ, Some(bytes));
        }
        for (name, value) in dwords {
            let _ = RegSetValueExW(key, &HSTRING::from(*name), None, REG_DWORD, Some(&value.to_le_bytes()));
        }
        let _ = RegCloseKey(key);
    }
    Ok(())
}

pub fn delete_user_reg_key(subkey: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(subkey));
    }
}

/// Delete `file` (and then the folder `dir`, if empty) a few seconds after this process exits.
pub fn delete_after_exit(file: &Path, dir: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into());
    let script =
        format!("/d /c ping -n 4 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"", file.display(), dir.display());
    let _ = std::process::Command::new(comspec)
        .raw_arg(script)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Let `padportal.exe --something` print to the terminal it was started from.
pub fn attach_parent_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

use eframe::egui::Rect;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::BTreeMap, time::Duration};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetShellWindow, GetWindow,
    GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

/// Use the registered Windows HTTPS handler. No profile, path or user input
/// is passed to the shell.
pub const CREATE_APP_URL: &str = "https://discord.com/developers/applications?new_application=true";

pub fn open_developer_portal() -> bool {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::core::{HSTRING, w};
    let url = HSTRING::from(CREATE_APP_URL);
    let result = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

fn hwnd_for(window: &impl HasWindowHandle) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(HWND(raw.hwnd.get() as *mut _))
}

pub fn remove_frame(window: &impl HasWindowHandle) {
    let Some(hwnd) = hwnd_for(window) else {
        return;
    };
    // Windows 11 can draw a one-pixel outline even on an undecorated window.
    for (attr, value) in [
        (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
        (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32),
    ] {
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                attr,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            );
        }
    }
}

/// Keep transparent space beside the friend from intercepting desktop clicks.
#[derive(Default)]
pub struct WindowShape {
    previous: Option<([i32; 4], Option<[i32; 4]>)>,
}

impl WindowShape {
    pub fn update(&mut self, frame: &eframe::Frame, scale: f32, body: Rect, friend: Option<Rect>) {
        let pixels = |r: Rect| {
            [
                (r.left() * scale).floor() as i32,
                (r.top() * scale).floor() as i32,
                (r.right() * scale).ceil() as i32,
                (r.bottom() * scale).ceil() as i32,
            ]
        };
        let bounds = (pixels(body), friend.map(pixels));
        if self.previous == Some(bounds) {
            return;
        }
        let Some(hwnd) = hwnd_for(frame) else {
            return;
        };
        unsafe {
            let [x, y, right, bottom] = bounds.0;
            let region = CreateRectRgn(x, y, right, bottom);
            if region.0.is_null() {
                return;
            }
            if let Some([x, y, right, bottom]) = bounds.1 {
                let extra = CreateRectRgn(x, y, right, bottom);
                if !extra.0.is_null() {
                    CombineRgn(Some(region), Some(region), Some(extra), RGN_OR);
                    let _ = DeleteObject(extra.into());
                }
            }
            // Windows takes ownership of the region only on success.
            if SetWindowRgn(hwnd, Some(region), true) != 0 {
                self.previous = Some(bounds);
            } else {
                let _ = DeleteObject(region.into());
            }
        }
    }
}

pub struct ForegroundApp {
    pub executable: String,
    pub title: String,
    pub pid: u32,
    pub hwnd: HWND,
}

pub fn foreground_app() -> Option<ForegroundApp> {
    let hwnd = unsafe { GetForegroundWindow() };
    let (executable, pid) = executable_for(hwnd)?;
    Some(ForegroundApp {
        executable,
        title: window_title(hwnd),
        pid,
        hwnd,
    })
}

fn window_title(hwnd: HWND) -> String {
    unsafe {
        let mut title_buf = [0u16; 1024];
        let len = GetWindowTextW(hwnd, &mut title_buf);
        String::from_utf16_lossy(&title_buf[..len.max(0) as usize])
    }
}

fn executable_for(hwnd: HWND) -> Option<(String, u32)> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        Some((
            std::path::Path::new(&path)
                .file_stem()?
                .to_string_lossy()
                .into_owned(),
            pid,
        ))
    }
}

/// Enumerate desktop windows, including minimized ones. No window titles are
/// retained; RPC selects an executable, so multiple windows share one entry.
pub fn open_apps() -> windows::core::Result<Vec<String>> {
    Ok(open_windows(&[])?
        .into_values()
        .map(|app| app.executable)
        .collect())
}

/// EnumWindows visits the topmost window first. Only read titles for
/// executables explicitly requested by the active sharing mode.
pub fn open_windows(titles: &[&str]) -> windows::core::Result<BTreeMap<String, ForegroundApp>> {
    type Apps = BTreeMap<String, ForegroundApp>;
    struct Scan<'a> {
        titles: &'a [&'a str],
        apps: Apps,
    }
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || hwnd == GetShellWindow() {
                return BOOL(1);
            }
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if style & WS_EX_TOOLWINDOW.0 != 0
                || (style & WS_EX_APPWINDOW.0 == 0 && GetWindow(hwnd, GW_OWNER).is_ok())
            {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            if cloaked == 0
                && GetWindowTextLengthW(hwnd) > 0
                && let Some((executable, pid)) = executable_for(hwnd)
            {
                // EnumWindows invokes callbacks synchronously on this thread.
                let scan = &mut *(data.0 as *mut Scan<'_>);
                scan.apps
                    .entry(executable.to_ascii_lowercase())
                    .or_insert_with(|| {
                        let title = if scan
                            .titles
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(&executable))
                        {
                            window_title(hwnd)
                        } else {
                            String::new()
                        };
                        ForegroundApp {
                            executable,
                            pid,
                            title,
                            hwnd,
                        }
                    });
            }
            BOOL(1)
        }
    }
    let mut scan = Scan {
        titles,
        apps: Apps::new(),
    };
    unsafe {
        EnumWindows(Some(collect), LPARAM((&raw mut scan) as isize))?;
    }
    Ok(scan.apps)
}

pub fn idle_time() -> Duration {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if !GetLastInputInfo(&mut info).as_bool() {
            return Duration::ZERO;
        }
        let elapsed = GetTickCount().wrapping_sub(info.dwTime);
        Duration::from_millis(elapsed as u64)
    }
}

/// Only called by the tracking thread when an editor has no document in
/// its caption. Read selected tab names only, never the document contents.
pub fn selected_document(app: &ForegroundApp) -> Option<String> {
    use std::sync::{LazyLock, mpsc};
    // A third-party accessibility provider can stall. Limit outstanding work
    // to one worker and never hold up presence clearing or the settings UI.
    type Request = (usize, u32, mpsc::Sender<Option<String>>);
    static WORKER: LazyLock<mpsc::SyncSender<Request>> = LazyLock::new(|| {
        let (tx, rx) = mpsc::sync_channel::<Request>(1);
        std::thread::spawn(move || {
            for (handle, pid, reply) in rx {
                let _ = reply.send(read_document_tab(HWND(handle as *mut _), pid));
            }
        });
        tx
    });
    if app.hwnd.0.is_null() {
        return None;
    }
    let (reply, rx) = mpsc::channel();
    WORKER
        .try_send((app.hwnd.0 as usize, app.pid, reply))
        .ok()?;
    rx.recv_timeout(Duration::from_millis(400)).ok().flatten()
}

fn read_document_tab(hwnd: HWND, expected_pid: u32) -> Option<String> {
    use windows::Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation2, TreeScope_Descendants, UIA_ControlTypePropertyId,
            UIA_SelectionItemIsSelectedPropertyId, UIA_TabItemControlTypeId,
        },
    };
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0 || pid != expected_pid {
            return None;
        }
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _com = Com;
        let uia: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = uia.SetConnectionTimeout(300);
        let _ = uia.SetTransactionTimeout(300);
        let window = uia.ElementFromHandle(hwnd).ok()?;
        let condition = uia
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &UIA_TabItemControlTypeId.0.into(),
            )
            .ok()?;
        let selected = uia
            .CreatePropertyCondition(UIA_SelectionItemIsSelectedPropertyId, &true.into())
            .ok()?;
        let selected_tab = uia.CreateAndCondition(&condition, &selected).ok()?;
        let tab = window
            .FindFirst(TreeScope_Descendants, &selected_tab)
            .ok()?;
        let name = String::from_utf16_lossy(&tab.CurrentName().ok()?);
        crate::editor::document_tab(&name).then_some(name)
    }
}

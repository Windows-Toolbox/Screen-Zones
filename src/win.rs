//! Every Windows call about other programs' windows: finding them, taking their frame, placing them, giving
//! everything back. Only the normal window functions of Windows – nothing is injected into a game, the same
//! technique as Borderless Gaming.
//!
//! A window is kept as a number (`Hwnd`) – Windows' handle, which is only a name and may be handed between threads.

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HWND, LPARAM, POINT, RECT, SetLastError};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

use crate::zones::Rect;

pub type Hwnd = isize;

fn h(hwnd: Hwnd) -> HWND {
    hwnd as HWND
}

/// The frame: title bar, sizing border, system menu, minimise and maximise buttons (WS_OVERLAPPEDWINDOW).
const FRAME: isize = (WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as isize;
/// The extended styles that draw an edge around the window.
const EDGES: isize = (WS_EX_DLGMODALFRAME | WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE) as isize;
/// A window smaller than this is no game window: splash screens, launchers' small windows, helpers.
const MIN_W: i32 = 200;
const MIN_H: i32 = 150;
/// Windows of the desktop and the taskbar – never a game.
const SHELL: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
/// Programs whose windows are no program of their own (the frame of every Store app belongs to it).
const NOT_A_PROGRAM: [&str; 1] = ["applicationframehost.exe"];

/// A window that could be a game: what the list "Add a game" shows and what a game's entry is matched against.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub hwnd: Hwnd,
    pub pid: u32,
    /// The program's file name, as Windows writes it ("Rayman Legends.exe").
    pub exe: String,
    pub title: String,
    pub area: i64,
}

/// The file name of a process' program – `None` if Windows does not tell (the process ended meanwhile).
pub fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        ok.then(|| path.rsplit('\\').next().unwrap_or(&path).to_string())
    }
}

/// When a process was started (Windows' own counting) – `None` once it has ended. Together with its number it names
/// one run of a program: Windows gives the number of an ended process to a new one.
pub fn process_start(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes};
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut code = 0;
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [start, exit, kernel, user] = &mut t;
        // An ended process stays known as long as somebody holds it open: its exit code tells.
        let ok = GetExitCodeProcess(process, &mut code) != 0 && code == STILL_ACTIVE as u32 && GetProcessTimes(process, start, exit, kernel, user) != 0;
        CloseHandle(process);
        ok.then(|| (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64)
    }
}

pub fn pid_of(hwnd: Hwnd) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h(hwnd), &mut pid) };
    pid
}

pub fn title(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h(hwnd), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The name of its window class – for the log: it tells a launcher from the game, and is never something private.
pub fn class(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h(hwnd), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_rect(hwnd: Hwnd) -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(h(hwnd), &mut r) } != 0).then(|| Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// The rectangle one sees: without the invisible border Windows 10/11 puts around a framed window for resizing.
pub fn visible_rect(hwnd: Hwnd) -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    let ok = unsafe { DwmGetWindowAttribute(h(hwnd), DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32) } == 0;
    if ok { Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)) } else { window_rect(hwnd) }
}

fn cloaked(hwnd: Hwnd) -> bool {
    let mut value: u32 = 0;
    let ok = unsafe { DwmGetWindowAttribute(h(hwnd), DWMWA_CLOAKED as u32, (&mut value as *mut u32).cast(), 4) } == 0;
    ok && value != 0
}

/// The top-level window a window belongs to.
pub fn root(hwnd: Hwnd) -> Hwnd {
    unsafe { GetAncestor(h(hwnd), GA_ROOT) as Hwnd }
}

/// The window if it could be a game: a visible top-level window of its own (no owner, no tool window, not hidden
/// by Windows), big enough, not part of the desktop – `None` otherwise.
pub fn window(hwnd: Hwnd) -> Option<Window> {
    unsafe {
        if hwnd == 0 || IsWindowVisible(h(hwnd)) == 0 || root(hwnd) != hwnd || !GetWindow(h(hwnd), GW_OWNER).is_null() {
            return None;
        }
        if GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0 || cloaked(hwnd) {
            return None;
        }
    }
    let rect = window_rect(hwnd)?;
    if rect.w < MIN_W || rect.h < MIN_H || SHELL.contains(&class(hwnd).as_str()) {
        return None;
    }
    let pid = pid_of(hwnd);
    if pid == std::process::id() {
        return None;
    }
    let exe = exe_of(pid)?;
    if NOT_A_PROGRAM.contains(&exe.to_lowercase().as_str()) {
        return None;
    }
    Some(Window { hwnd, pid, exe, title: title(hwnd), area: rect.w as i64 * rect.h as i64 })
}

/// Every window that could be a game, front to back.
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list as *mut Vec<Hwnd>) };
        list.push(hwnd as Hwnd);
        1
    }
    let mut all: Vec<Hwnd> = vec![];
    unsafe { EnumWindows(Some(each), &mut all as *mut Vec<Hwnd> as LPARAM) };
    all.into_iter().filter_map(window).collect()
}

pub fn exists(hwnd: Hwnd) -> bool {
    unsafe { IsWindow(h(hwnd)) != 0 }
}

pub fn visible(hwnd: Hwnd) -> bool {
    unsafe { IsWindowVisible(h(hwnd)) != 0 }
}

/// The program does not answer right now (a game that is loading, or one that hangs). Changing its window would wait
/// for its answer – so it is left alone until it answers again. Windows itself says so only after 5 seconds; so it is
/// asked, too, with a short limit: to be used right before a change, not at every look.
pub fn hung(hwnd: Hwnd) -> bool {
    use windows_sys::Win32::Foundation::ERROR_TIMEOUT;
    unsafe {
        if IsHungAppWindow(h(hwnd)) != 0 {
            return true;
        }
        SetLastError(0);
        // Only no answer in time counts: a program with administrator rights refuses at once, and that is another state.
        // SMTO_BLOCK: otherwise the limit starts anew with every window event that arrives during the wait – on a busy
        // PC it never ran out (measured 2026-12-22).
        SendMessageTimeoutW(h(hwnd), WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 200, std::ptr::null_mut()) == 0 && GetLastError() == ERROR_TIMEOUT
    }
}

/// Its style and extended style – for the log.
pub fn styles(hwnd: Hwnd) -> (u32, u32) {
    unsafe { (GetWindowLongPtrW(h(hwnd), GWL_STYLE) as u32, GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE) as u32) }
}

pub fn minimized(hwnd: Hwnd) -> bool {
    unsafe { IsIconic(h(hwnd)) != 0 }
}

pub fn foreground() -> Hwnd {
    unsafe { GetForegroundWindow() as Hwnd }
}

/// Is `held` the active window – or does the active window belong to it? Some programs put a window of their own
/// over the held one (Citrix: an overlay of a second process, owned by the viewer); clicking into it must not
/// count as leaving the game.
pub fn is_active(held: Hwnd, foreground: Hwnd) -> bool {
    let mut w = if foreground == 0 { 0 } else { root(foreground) };
    for _ in 0..8 {
        if w == 0 {
            return false;
        }
        if w == held {
            return true;
        }
        w = unsafe { GetWindow(h(w), GW_OWNER) as Hwnd };
    }
    false
}

/// Is the window "always on top" right now? A program may take that away by itself (Citrix does).
pub fn topmost(hwnd: Hwnd) -> bool {
    unsafe { GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0 }
}

/// Windows' own surfaces that open over the programs and close again: the taskbar and what opens from it, the Start
/// menu, search, the window switcher, the quick settings, the lock screen – and the desktop. Not the Explorer's folder windows.
const SURFACES: [&str; 10] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "MultitaskingViewFrame",
    "TaskListThumbnailWnd",
    "ForegroundStaging",
];
const SURFACE_PROGRAMS: [&str; 6] = ["lockapp.exe", "startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe", "shellexperiencehost.exe", "shellhost.exe"];

/// Is this one of Windows' own surfaces?
pub fn shell(hwnd: Hwnd) -> bool {
    if hwnd == 0 {
        return false;
    }
    let hwnd = root(hwnd);
    SURFACES.contains(&class(hwnd).as_str()) || exe_of(pid_of(hwnd)).is_some_and(|e| SURFACE_PROGRAMS.contains(&e.to_lowercase().as_str()))
}

/// Something that is only there for a moment: one of Windows' own surfaces, or a window nobody sees – programs make a
/// hidden window the active one while the menu of their tray icon is open.
pub fn passing(hwnd: Hwnd) -> bool {
    let hwnd = root(hwnd);
    !visible(hwnd) || cloaked(hwnd) || shell(hwnd)
}

/// The window that covers `area` when `active` was chosen: itself, or the one it belongs to – a dialog may lie beside
/// the game while its program's main window lies over it. The lowest of them.
pub fn cover(active: Hwnd, area: Rect) -> Option<Hwnd> {
    let (mut w, mut found) = (root(active), None);
    for _ in 0..8 {
        if w == 0 {
            break;
        }
        if visible(w) && !cloaked(w) && visible_rect(w).is_some_and(|r| overlaps(r, area)) {
            found = Some(w);
        }
        w = unsafe { GetWindow(h(w), GW_OWNER) as Hwnd };
    }
    found
}

/// Do two rectangles cover each other? A strip of a few pixels does not count: windows side by side often share one.
pub fn overlaps(a: Rect, b: Rect) -> bool {
    const SHARED: i32 = 16;
    (a.x + a.w).min(b.x + b.w) - a.x.max(b.x) > SHARED && (a.y + a.h).min(b.y + b.h) - a.y.max(b.y) > SHARED
}

/// Where the mouse is, in screen pixels.
pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Does the mouse point at the taskbar or something that opened from it (a preview, a list)? Not the desktop.
pub fn over_taskbar(x: i32, y: i32) -> bool {
    let at = root(unsafe { WindowFromPoint(POINT { x, y }) } as Hwnd);
    shell(at) && !["Progman", "WorkerW"].contains(&class(at).as_str())
}

fn monitor_rect(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Rect {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(monitor, &mut info) };
    let r = info.rcMonitor;
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

/// The screen a window is on (most of it) – its zone is worked out on that screen.
pub fn screen_of(hwnd: Hwnd) -> Rect {
    monitor_rect(unsafe { MonitorFromWindow(h(hwnd), MONITOR_DEFAULTTONEAREST) })
}

/// The main screen – for the sizes the page names.
pub fn main_screen() -> Rect {
    monitor_rect(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

/// The height of the taskbar at the bottom of a screen (0 if it is elsewhere or hides itself).
fn taskbar(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> i32 {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(monitor, &mut info) };
    (info.rcMonitor.bottom - info.rcWork.bottom).max(0)
}

/// The taskbar's height on the screen a window is on.
pub fn taskbar_of(hwnd: Hwnd) -> i32 {
    taskbar(unsafe { MonitorFromWindow(h(hwnd), MONITOR_DEFAULTTONEAREST) })
}

/// The taskbar's height on the main screen – for the picture of the screen on the page.
pub fn main_taskbar() -> i32 {
    taskbar(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

/// How a window was before it was taken – to give it back exactly so.
#[derive(Clone, Copy)]
pub struct Original {
    style: isize,
    ex_style: isize,
    placement: WINDOWPLACEMENT,
}
// Only numbers inside.
unsafe impl Send for Original {}

pub fn original(hwnd: Hwnd) -> Original {
    // Still on its way back (`give_back` waits for its program): what it was, not how it stands there now.
    if let Some(o) = pending().get(&hwnd) {
        return *o;
    }
    unsafe {
        let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
        placement.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(h(hwnd), &mut placement);
        Original { style: GetWindowLongPtrW(h(hwnd), GWL_STYLE), ex_style: GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE), placement }
    }
}

/// Windows refused: the game runs with admin rights, and a normal program may not change its window.
#[derive(Debug, PartialEq)]
pub struct Denied;

/// `SetWindowLongPtr` returns the old value, which may be 0 – only the error code tells a refusal.
fn set_long(hwnd: Hwnd, index: WINDOW_LONG_PTR_INDEX, value: isize) -> Result<(), Denied> {
    unsafe {
        SetLastError(0);
        if SetWindowLongPtrW(h(hwnd), index, value) == 0 && GetLastError() == ERROR_ACCESS_DENIED {
            return Err(Denied);
        }
    }
    Ok(())
}

/// Puts a window into `zone`: without its frame (`borderless`) the window is exactly the zone; with its frame,
/// the visible frame lines up with the zone. Not activated, not brought to the front.
pub fn place(hwnd: Hwnd, zone: Rect, borderless: bool) -> Result<(), Denied> {
    unsafe {
        if IsZoomed(h(hwnd)) != 0 {
            // A maximised window ignores its size; back to normal first – without activating it.
            ShowWindow(h(hwnd), SW_SHOWNOACTIVATE);
        }
        let target = if borderless {
            let style = GetWindowLongPtrW(h(hwnd), GWL_STYLE);
            if style & FRAME != 0 {
                set_long(hwnd, GWL_STYLE, style & !FRAME)?;
            }
            let ex = GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE);
            if ex & EDGES != 0 {
                set_long(hwnd, GWL_EXSTYLE, ex & !EDGES)?;
            }
            zone
        } else {
            // The window's rectangle includes an invisible border; make the visible part the zone.
            let (outer, seen) = (window_rect(hwnd).unwrap_or(zone), visible_rect(hwnd).unwrap_or(zone));
            let (left, top) = (seen.x - outer.x, seen.y - outer.y);
            let (right, bottom) = (outer.x + outer.w - seen.x - seen.w, outer.y + outer.h - seen.y - seen.h);
            Rect::new(zone.x - left, zone.y - top, zone.w + left + right, zone.h + top + bottom)
        };
        SetLastError(0);
        let flags = SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
        if SetWindowPos(h(hwnd), std::ptr::null_mut(), target.x, target.y, target.w, target.h, flags) == 0 && GetLastError() == ERROR_ACCESS_DENIED {
            return Err(Denied);
        }
    }
    Ok(())
}

/// Is the window where `place` puts it – frame gone (if `borderless`), position and size right?
pub fn fits(hwnd: Hwnd, zone: Rect, borderless: bool) -> bool {
    if borderless {
        let style = unsafe { GetWindowLongPtrW(h(hwnd), GWL_STYLE) };
        style & (WS_CAPTION | WS_THICKFRAME) as isize == 0 && window_rect(hwnd) == Some(zone)
    } else {
        visible_rect(hwnd) == Some(zone)
    }
}

/// "Always on top" – the only way to stay in front of the taskbar for a window that does not fill the whole
/// screen (Windows treats only those as full screen).
///
/// Looked at and set again: Windows can ignore the call and report success all the same (seen in tests while several
/// windows were reordered at once, never with windows of two programs). The watcher looks again a moment later, too.
pub fn set_topmost(hwnd: Hwnd, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    for _ in 0..3 {
        unsafe { SetWindowPos(h(hwnd), after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        if topmost(hwnd) == on {
            return;
        }
    }
}

/// Is `a` in front of `b`? `false` if one of them is gone.
pub fn in_front(a: Hwnd, b: Hwnd) -> bool {
    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { &mut *(list as *mut Vec<Hwnd>) }.push(hwnd as Hwnd);
        1
    }
    let mut all: Vec<Hwnd> = vec![];
    unsafe { EnumWindows(Some(each), &mut all as *mut Vec<Hwnd> as LPARAM) };
    let at = |w: Hwnd| all.iter().position(|x| *x == w);
    matches!((at(a), at(b)), (Some(a), Some(b)) if a < b)
}

/// No longer "on top", and right behind `other` – the window one switched to. Only taking "on top" away is not enough:
/// Windows then puts the window in front of all normal ones, `other` included.
pub fn put_behind(hwnd: Hwnd, other: Hwnd) {
    if topmost(other) {
        // Behind a window that is "on top" it would become "on top" itself – and as a normal one it is behind already.
        set_topmost(hwnd, false);
    } else {
        // In one step: putting it behind a normal window takes "on top" away as well.
        unsafe { SetWindowPos(h(hwnd), h(other), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// The inside of a window (without frame and title bar), in screen pixels – where the mouse is kept.
pub fn client_rect(hwnd: Hwnd) -> Option<Rect> {
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    let mut r: RECT = unsafe { std::mem::zeroed() };
    let mut corner = POINT { x: 0, y: 0 };
    let ok = unsafe { GetClientRect(h(hwnd), &mut r) != 0 && ClientToScreen(h(hwnd), &mut corner) != 0 };
    (ok && r.right > 0 && r.bottom > 0).then(|| Rect::new(corner.x, corner.y, r.right, r.bottom))
}

/// Where the mouse may go right now – the whole desktop if nobody holds it.
pub fn clip() -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetClipCursor(&mut r) } != 0).then(|| Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// Keeps the mouse inside `rect` – `None` lets it go everywhere again.
pub fn set_clip(rect: Option<Rect>) {
    match rect {
        Some(r) => {
            let r = RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
            unsafe { ClipCursor(&r) };
        }
        None => unsafe {
            ClipCursor(std::ptr::null());
        },
    }
}

/// The fence of `fence`: the rect and the window it belongs to.
static FENCE: std::sync::Mutex<Option<(Rect, Hwnd)>> = std::sync::Mutex::new(None);
/// The thread of the mouse hook while there is one.
static FENCE_THREAD: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);

/// Keeps the mouse inside `rect` of `held` with a low-level mouse hook, besides `set_clip` – for games that let go of
/// every clip at once: They Are Billions calls `ClipCursor` with the whole desktop every frame (measured 2026-12-09:
/// 1371 changes in 15 s); the mouse slipped out between two frames and was pulled back, a jitter. With the hook a
/// move that would leave the rect never happens: it is swallowed, and the mouse is put on the edge instead – so it
/// still slides along it. While another window is active (Alt+Tab, the Windows key) the hook lets everything
/// through at once, without waiting for the watcher. `None` takes the hook away. It runs on a thread of its own that
/// only waits for Windows: a busy watcher must never slow down the mouse of the whole PC.
pub fn fence(rect: Option<(Rect, Hwnd)>) {
    *FENCE.lock().unwrap_or_else(|e| e.into_inner()) = rect;
    let mut thread = FENCE_THREAD.lock().unwrap_or_else(|e| e.into_inner());
    match (rect.is_some(), *thread) {
        (true, None) => {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                // The queue exists from the first look into it – before `fence(None)` posts its WM_QUIT.
                unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 0) };
                let module = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
                let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) };
                if hook.is_null() {
                    kit::app::log("the mouse hook could not be set – only the clip holds the mouse");
                    let _ = tx.send(None);
                    return;
                }
                let _ = tx.send(Some(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }));
                while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {}
                unsafe { UnhookWindowsHookEx(hook) };
            });
            *thread = rx.recv().ok().flatten();
        }
        (false, Some(tid)) => {
            unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
            *thread = None;
        }
        _ => {}
    }
}

/// Every mouse event of the PC, before it happens: a move out of the fence becomes a move to its edge.
unsafe extern "system" fn on_mouse(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == HC_ACTION as i32 && wparam as u32 == WM_MOUSEMOVE {
        let fence = *FENCE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((r, held)) = fence {
            let pt = unsafe { (*(lparam as *const MSLLHOOKSTRUCT)).pt };
            if let Some((x, y)) = to_edge(pt.x, pt.y, r)
                && is_active(held, unsafe { GetForegroundWindow() } as Hwnd)
            {
                unsafe { SetCursorPos(x, y) };
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// A point outside `r` moved onto its edge – `None` if it is inside (the right and bottom edge are not part of `r`,
/// as with `ClipCursor`).
fn to_edge(x: i32, y: i32, r: Rect) -> Option<(i32, i32)> {
    let to = (x.clamp(r.x, r.x + r.w - 1), y.clamp(r.y, r.y + r.h - 1));
    (to != (x, y)).then_some(to)
}

/// Frame, styles, position and size as they were before the window was taken. A minimised window stays
/// minimised; nothing is activated (except a window that was maximised – Windows has no quiet "maximise").
pub fn give_back(hwnd: Hwnd, original: &Original) {
    give_back_all(vec![(hwnd, *original)]);
}

/// Windows that wait for their program to answer until they are really given back.
static PENDING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<Hwnd, Original>>> = std::sync::LazyLock::new(Default::default);

fn pending() -> std::sync::MutexGuard<'static, std::collections::HashMap<Hwnd, Original>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// `give_back` for several windows. A program that does not answer gets its window back on a thread of its own, as soon
/// as it answers; all of them together are waited for only a moment – so a hanging game cannot keep Screen Zones from
/// stopping, and cannot keep the other windows from getting their frames.
pub fn give_back_all(windows: Vec<(Hwnd, Original)>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut waiting = 0;
    for (hwnd, original) in windows {
        // A window of this very thread (in the tests) can only be changed here.
        let own = unsafe { GetWindowThreadProcessId(h(hwnd), std::ptr::null_mut()) == windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        if own {
            give_back_now(hwnd, &original);
            continue;
        }
        pending().insert(hwnd, original);
        waiting += 1;
        let tx = tx.clone();
        std::thread::spawn(move || {
            give_back_now(hwnd, &original);
            pending().remove(&hwnd);
            let _ = tx.send(());
        });
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
    for _ in 0..waiting {
        if rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())).is_err() {
            return;
        }
    }
}

fn give_back_now(hwnd: Hwnd, original: &Original) {
    if !exists(hwnd) {
        return;
    }
    unsafe {
        // Shown, minimised and maximised are part of the style, too – those stay as they are now: a window the game hid
        // meanwhile must not appear again. The placement below takes care of them.
        const NOW: isize = (WS_VISIBLE | WS_MINIMIZE | WS_MAXIMIZE) as isize;
        let _ = set_long(hwnd, GWL_STYLE, original.style & !NOW | GetWindowLongPtrW(h(hwnd), GWL_STYLE) & NOW);
        let _ = set_long(hwnd, GWL_EXSTYLE, original.ex_style);
        SetWindowPos(h(hwnd), HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let mut placement = original.placement;
        placement.showCmd = if IsWindowVisible(h(hwnd)) == 0 {
            SW_HIDE as u32 // first of all: a window its program hid stays hidden, whatever it was before
        } else if IsIconic(h(hwnd)) != 0 {
            SW_SHOWMINNOACTIVE as u32
        } else if placement.showCmd == SW_SHOWMAXIMIZED as u32 {
            SW_SHOWMAXIMIZED as u32
        } else {
            SW_SHOWNOACTIVATE as u32
        };
        SetWindowPlacement(h(hwnd), &placement);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    /// A program of a test, without a console window: that would pop up and take the keyboard from whoever uses the PC.
    pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new(program);
        c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        c
    }

    /// A framed window of this test process that is never shown – nothing pops up (Toolbox\DESIGN.md 13).
    pub fn hidden_window() -> Hwnd {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Screen Zones test\0".encode_utf16().collect();
        unsafe {
            // Windows gives every thread with windows a hidden helper for typing, owned by one of them. Two windows of one
            // thread share it, and it now and then drags one along when their order changes – two programs never do that.
            windows_sys::Win32::UI::Input::Ime::ImmDisableIME(0);
            CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, 100, 100, 800, 600, std::ptr::null_mut(), std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null()) as Hwnd
        }
    }

    #[test]
    fn take_and_give_back_a_window() {
        let hwnd = hidden_window();
        assert_ne!(hwnd, 0);
        let before = original(hwnd);
        let zone = Rect::new(-30000, -30000, 640, 360);
        assert!(!fits(hwnd, zone, true));
        assert_eq!(place(hwnd, zone, true), Ok(()));
        assert!(fits(hwnd, zone, true), "without frame and exactly the zone");
        let style = unsafe { GetWindowLongPtrW(h(hwnd), GWL_STYLE) };
        assert_eq!(style & FRAME, 0);
        assert_eq!(unsafe { IsWindowVisible(h(hwnd)) }, 0, "placing does not show the window");

        give_back(hwnd, &before);
        let style = unsafe { GetWindowLongPtrW(h(hwnd), GWL_STYLE) };
        assert_eq!(style & FRAME, FRAME, "the frame is back");
        assert_eq!(window_rect(hwnd), Some(Rect::new(100, 100, 800, 600)), "and the old place");
        assert_eq!(unsafe { IsWindowVisible(h(hwnd)) }, 0);

        // With its frame, only the place changes.
        assert_eq!(place(hwnd, zone, false), Ok(()));
        assert_eq!(unsafe { GetWindowLongPtrW(h(hwnd), GWL_STYLE) } & FRAME, FRAME);
        unsafe { DestroyWindow(h(hwnd)) };
        assert!(!exists(hwnd));
    }

    /// A window owned by the held one (Citrix's overlay) counts as the held one being active; "on top" is read
    /// from the window itself.
    #[test]
    fn active_through_an_owned_window_and_on_top() {
        let (held, other) = (hidden_window(), hidden_window());
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let owned = unsafe { CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 300, 200, h(held), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) as Hwnd };
        assert_eq!(unsafe { GetWindow(h(owned), GW_OWNER) as Hwnd }, held);
        assert!(is_active(held, held) && is_active(held, owned));
        assert!(!is_active(held, other) && !is_active(held, 0) && !is_active(owned, held));
        // Read on a window without owned ones: Windows sometimes leaves "on top" off for a hidden owner of a
        // popup – one more reason the regular look checks the real flag.
        assert!(soon(|| set_topmost(other, true), || topmost(other)));
        assert!(soon(|| set_topmost(other, false), || !topmost(other)));
        assert_eq!(unsafe { IsWindowVisible(h(held)) }, 0, "nothing was shown");
        unsafe {
            DestroyWindow(h(owned));
            DestroyWindow(h(held));
            DestroyWindow(h(other));
        }
    }

    /// The fence puts a point that would leave it on its edge – right and bottom edge not included, as `ClipCursor`.
    #[test]
    fn a_move_out_of_the_fence_ends_on_its_edge() {
        let r = Rect::new(0, 0, 2560, 1440);
        assert_eq!(to_edge(1200, 700, r), None, "inside: let through");
        assert_eq!(to_edge(2559, 1439, r), None, "the last pixel is inside");
        assert_eq!(to_edge(2560, 700, r), Some((2559, 700)), "one past the right edge");
        assert_eq!(to_edge(3154, 1005, r), Some((2559, 1005)), "far out on the next screen half");
        assert_eq!(to_edge(-5, 1500, r), Some((0, 1439)), "out at a corner: slides into the corner");
    }

    /// Holding the mouse and letting it go – inside the whole desktop, so the real mouse is not stopped anywhere.
    #[test]
    fn hold_the_mouse_and_let_go() {
        let all = clip().unwrap();
        set_clip(Some(all));
        assert_eq!(clip(), Some(all));
        set_clip(None);
        assert_eq!(clip(), Some(all), "free: the whole desktop");
        let hwnd = hidden_window();
        let inside = client_rect(hwnd).unwrap();
        assert!(inside.w < 800 && inside.h < 600, "without the frame: {inside:?}");
        unsafe { DestroyWindow(h(hwnd)) };
    }

    #[test]
    fn a_hidden_window_is_no_game() {
        let hwnd = hidden_window();
        assert_eq!(window(hwnd), None);
        assert!(windows().iter().all(|w| w.hwnd != hwnd && w.pid != std::process::id()));
        unsafe { DestroyWindow(h(hwnd)) };
        assert_eq!(exe_of(std::process::id()).map(|e| e.ends_with(".exe")), Some(true));
    }

    /// Brought to the front of the normal windows, as Windows does with a window one switches to.
    pub fn raise(hwnd: Hwnd) {
        unsafe { SetWindowPos(h(hwnd), HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }

    /// A window that counts as visible, although nobody sees it: fully transparent, no taskbar button, never active,
    /// and every click goes through.
    pub fn clear_window(owner: Hwnd) -> Hwnd {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        unsafe {
            windows_sys::Win32::UI::Input::Ime::ImmDisableIME(0);
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let w = CreateWindowExW(ex, class.as_ptr(), class.as_ptr(), WS_POPUP, 100, 100, 400, 300, h(owner), std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null());
            SetLayeredWindowAttributes(w, 0, 0, LWA_ALPHA);
            ShowWindow(w, SW_SHOWNOACTIVATE);
            w as Hwnd
        }
    }

    /// Moves a window of the test, nothing else.
    pub fn move_to(hwnd: Hwnd, x: i32, y: i32) {
        unsafe { SetWindowPos(h(hwnd), std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    /// A dialog beside the game whose program lies over the game: the program's window covers it.
    #[test]
    fn what_covers_a_place() {
        let area = Rect::new(0, 0, 1000, 1000);
        let main = clear_window(0);
        let dialog = clear_window(main);
        move_to(dialog, 1500, 100);
        assert_eq!(cover(dialog, area), Some(main));
        assert_eq!(cover(main, area), Some(main));
        move_to(main, 1500, 100);
        assert_eq!(cover(dialog, area), None);
        move_to(dialog, 100, 100);
        assert_eq!(cover(dialog, area), Some(dialog));
        assert!(!passing(main));
        let hidden = hidden_window();
        assert!(passing(hidden), "the hidden window behind a tray menu");
        assert_eq!(cover(hidden, area), None);
        unsafe {
            DestroyWindow(h(hidden));
            DestroyWindow(h(main)); // its dialog goes with it
        }
    }

    /// Does `act` until `holds` – as the watcher does with its looks: Windows sometimes loses a change of the order while
    /// other windows are reordered (`set_topmost`), and on a PC in use that happens during a test, too.
    pub fn soon(mut act: impl FnMut(), holds: impl Fn() -> bool) -> bool {
        (0..20).any(|i| {
            std::thread::sleep(std::time::Duration::from_millis(i));
            act();
            holds()
        })
    }

    /// Taking "on top" away alone leaves the window in front of the one just switched to; `put_behind` does not.
    #[test]
    fn behind_the_window_switched_to() {
        let (game, other) = (hidden_window(), hidden_window());
        let start = || {
            set_topmost(game, true);
            raise(other);
        };
        assert!(soon(start, || in_front(game, other)));
        assert!(soon(|| { start(); set_topmost(game, false) }, || !topmost(game) && in_front(game, other)), "how Windows does it");
        assert!(soon(|| { start(); put_behind(game, other) }, || !topmost(game) && in_front(other, game)), "behind it");
        // Behind a window that is "on top" itself: the held one must not become one that way.
        assert!(soon(|| { set_topmost(other, true); put_behind(game, other) }, || topmost(other) && !topmost(game) && in_front(other, game)));
        unsafe {
            DestroyWindow(h(game));
            DestroyWindow(h(other));
        }
    }

    /// Given back while it is hidden, minimised, or after it was maximised. Needs a window that is really shown: it is
    /// fully transparent and lets every click through. With the other window tests: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn give_back_a_window_in_every_state() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let zone = Rect::new(2560, 0, 640, 360);
        let open = || unsafe {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            let w = CreateWindowExW(ex, class.as_ptr(), class.as_ptr(), WS_OVERLAPPEDWINDOW, 200, 200, 900, 600, std::ptr::null_mut(), std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null());
            SetLayeredWindowAttributes(w, 0, 0, LWA_ALPHA);
            ShowWindow(w, SW_SHOWNOACTIVATE);
            w as Hwnd
        };
        let old = Some(Rect::new(200, 200, 900, 600));

        let w = open();
        let before = original(w);
        place(w, zone, true).unwrap();
        unsafe { ShowWindow(h(w), SW_HIDE) };
        give_back(w, &before);
        assert!(!visible(w), "hidden stays hidden");
        unsafe { ShowWindow(h(w), SW_SHOWNOACTIVATE) };
        assert_eq!(window_rect(w), old);
        unsafe { DestroyWindow(h(w)) };

        let w = open();
        let before = original(w);
        place(w, zone, true).unwrap();
        unsafe { ShowWindow(h(w), SW_SHOWMINNOACTIVE) };
        give_back(w, &before);
        assert!(minimized(w), "minimised stays minimised");
        unsafe { ShowWindow(h(w), SW_SHOWNOACTIVATE) };
        assert!(!minimized(w));
        assert_eq!(window_rect(w), old, "and comes back at its old place");
        assert_ne!(styles(w).0 & WS_CAPTION, 0);
        unsafe { DestroyWindow(h(w)) };

        let w = open();
        unsafe { ShowWindow(h(w), SW_SHOWMAXIMIZED) };
        let (before, full) = (original(w), window_rect(w));
        place(w, zone, true).unwrap();
        assert_eq!(window_rect(w), Some(zone));
        give_back(w, &before);
        assert!(unsafe { IsZoomed(h(w)) } != 0, "maximised again");
        assert_eq!(window_rect(w), full);
        unsafe { ShowWindow(h(w), SW_SHOWNOACTIVATE) };
        assert_eq!(window_rect(w), old, "and its normal place is the old one");
        unsafe { DestroyWindow(h(w)) };

        // Hidden, and maximised before it was taken – or minimised first: hidden all the same.
        for minimise in [false, true] {
            let w = open();
            unsafe { ShowWindow(h(w), SW_SHOWMAXIMIZED) };
            let before = original(w);
            place(w, zone, true).unwrap();
            if minimise {
                unsafe { ShowWindow(h(w), SW_SHOWMINNOACTIVE) };
            }
            unsafe { ShowWindow(h(w), SW_HIDE) };
            give_back(w, &before);
            assert!(!visible(w), "minimised first: {minimise}");
            assert_ne!(styles(w).0 & WS_CAPTION, 0);
            unsafe { DestroyWindow(h(w)) };
        }
    }

    #[test]
    fn a_process_and_its_start() {
        let own = process_start(std::process::id());
        assert!(own.is_some() && own == process_start(std::process::id()));
        let mut child = quiet("cmd.exe").args(["/c", "exit"]).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // `child` still holds the ended process open – it must count as gone all the same.
        assert_eq!(process_start(pid), None);
    }

    #[test]
    fn windows_side_by_side_do_not_overlap() {
        let game = Rect::new(0, 0, 2560, 1440);
        assert!(!overlaps(Rect::new(2560, 0, 2560, 1380), game), "exactly beside");
        assert!(!overlaps(Rect::new(2552, 0, 2568, 1380), game), "a few pixels of shadow do not count");
        assert!(overlaps(Rect::new(0, 0, 5120, 1380), game), "maximised");
        assert!(overlaps(Rect::new(2300, 300, 900, 600), game), "partly over it");
        assert!(!overlaps(Rect::new(0, 1440, 2560, 1440), game), "a screen below");
    }

    #[test]
    fn the_taskbar_belongs_to_windows() {
        let bar = unsafe { FindWindowW("Shell_TrayWnd\0".encode_utf16().collect::<Vec<u16>>().as_ptr(), std::ptr::null()) } as Hwnd;
        if bar != 0 {
            assert!(shell(bar));
        }
        let hwnd = hidden_window();
        assert!(!shell(hwnd) && !shell(0));
        unsafe { DestroyWindow(h(hwnd)) };
    }
}

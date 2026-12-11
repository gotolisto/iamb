//! THROWAWAY SPIKE. Not product code; it is deleted once the question below is answered.
//!
//! Question: when the user right-clicks a selected word, can lambexpand show an "Add snippet"
//! chip right under the app's own menu, and does a click on it get through (the menu loop may
//! swallow clicks outside itself)?
//!
//! What it does (Windows only):
//!  - an observe-only low-level mouse hook (never blocks or swallows a click, as ADR-0010);
//!  - on right-button DOWN, a worker thread reads the focused control's selection through UI
//!    Automation (TextPattern), before the app's menu can change the focus;
//!  - after the right-button UP it waits for the menu, finds it as the small top-level window
//!    whose corner sits at the cursor, and shows a topmost, never-activating chip below it;
//!  - a click on the chip is detected two ways and both are logged: by the mouse hook (which
//!    sees it even when the menu swallows it) and by the chip's own window procedure.
//!
//! Nothing is stored. The selected word is printed to this console only.

#![allow(clippy::all, clippy::pedantic, missing_docs, unsafe_op_in_unsafe_fn)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, DeleteObject,
    DrawTextW, EndPaint, FillRect, GetMonitorInfoW, HFONT, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, FF_DONTCARE, FW_NORMAL, OUT_DEFAULT_PRECIS,
    CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_CHARSET, FrameRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, HC_ACTION, HHOOK, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
    KillTimer, MA_NOACTIVATE, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MSG, MSLLHOOKSTRUCT,
    MessageBoxW, PostMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetTimer, SetWindowPos,
    SetWindowsHookExW, ShowWindow, TranslateMessage, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const MSG_SHOW: u32 = WM_APP + 1;
const MSG_HIT: u32 = WM_APP + 2;
const MSG_DISMISS: u32 = WM_APP + 3;
const TIMER_POLL: usize = 1;
const CHIP_LIFETIME: Duration = Duration::from_secs(10);

static START: Mutex<Option<Instant>> = Mutex::new(None);
static CHIP_HWND: AtomicIsize = AtomicIsize::new(0);
static CHIP_VISIBLE: AtomicBool = AtomicBool::new(false);
static CHIP_L: AtomicI32 = AtomicI32::new(0);
static CHIP_T: AtomicI32 = AtomicI32::new(0);
static CHIP_R: AtomicI32 = AtomicI32::new(0);
static CHIP_B: AtomicI32 = AtomicI32::new(0);
static MENU_HWND: AtomicIsize = AtomicIsize::new(0);
static RIGHT_UP_SEEN: AtomicBool = AtomicBool::new(false);
static WORKER_BUSY: AtomicBool = AtomicBool::new(false);
static CHIP_TEXT: Mutex<String> = Mutex::new(String::new());
static CHIP_WORD: Mutex<String> = Mutex::new(String::new());
static SHOWN_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn log(msg: &str) {
    let ms = START.lock().unwrap().map_or(0, |s| s.elapsed().as_millis());
    println!("[{ms:>6} ms] {msg}");
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd_from(v: isize) -> HWND {
    HWND(v as *mut core::ffi::c_void)
}

fn scale(px: i32) -> i32 {
    (px as u32 * unsafe { GetDpiForSystem() } / 96) as i32
}

// ---------------------------------------------------------------- the observe-only mouse hook

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let (x, y) = (info.pt.x, info.pt.y);
        let chip = hwnd_from(CHIP_HWND.load(Ordering::Relaxed));
        let visible = CHIP_VISIBLE.load(Ordering::Relaxed);
        let inside = x >= CHIP_L.load(Ordering::Relaxed)
            && x < CHIP_R.load(Ordering::Relaxed)
            && y >= CHIP_T.load(Ordering::Relaxed)
            && y < CHIP_B.load(Ordering::Relaxed);
        match wparam.0 as u32 {
            WM_RBUTTONDOWN => {
                if visible {
                    let _ = PostMessageW(Some(chip), MSG_DISMISS, WPARAM(0), LPARAM(0));
                }
                RIGHT_UP_SEEN.store(false, Ordering::SeqCst);
                if !WORKER_BUSY.swap(true, Ordering::SeqCst) {
                    std::thread::spawn(move || worker(x, y));
                }
            }
            WM_RBUTTONUP => RIGHT_UP_SEEN.store(true, Ordering::SeqCst),
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                if visible {
                    let m = if inside && wparam.0 as u32 == WM_LBUTTONDOWN { MSG_HIT } else { MSG_DISMISS };
                    let _ = PostMessageW(Some(chip), m, WPARAM(0), LPARAM(0));
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(None, code, wparam, lparam) // never swallows
}

// ---------------------------------------------------------------- the worker (one per right-click)

struct Show {
    word: String,
    menu: Option<(isize, RECT, String)>,
    x: i32,
    y: i32,
}

fn worker(x: i32, y: i32) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        run_worker(x, y);
        CoUninitialize();
    }
    WORKER_BUSY.store(false, Ordering::SeqCst);
}

unsafe fn run_worker(x: i32, y: i32) {
    log(&format!("right button down at ({x}, {y})"));
    // 1. The selection, before the app's menu can take the focus.
    let t0 = Instant::now();
    let sel = read_selection();
    log(&format!("selection read at button-down took {} ms: {}", t0.elapsed().as_millis(), describe(&sel)));
    let word = match &sel {
        Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            log("-> no selection exposed, no chip (this is where the clipboard fallback would come in)");
            return;
        }
    };
    // 2. Wait for the button-up, then for the menu to appear.
    let deadline = Instant::now() + Duration::from_secs(2);
    while !RIGHT_UP_SEEN.load(Ordering::SeqCst) {
        if Instant::now() > deadline {
            log("button-up never came, giving up");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(220));
    let menu = find_menu(x, y);
    // 3. For the log only: what does the focus say now that the menu is open?
    log(&format!("selection read with the menu open: {}", describe(&read_selection())));
    let payload = Box::new(Show { word, menu, x, y });
    let chip = hwnd_from(CHIP_HWND.load(Ordering::Relaxed));
    let _ = PostMessageW(Some(chip), MSG_SHOW, WPARAM(Box::into_raw(payload) as usize), LPARAM(0));
}

fn describe(r: &Result<String, String>) -> String {
    match r {
        Ok(s) => format!("{:?} ({} chars)", s, s.chars().count()),
        Err(e) => format!("none ({e})"),
    }
}

unsafe fn read_selection() -> Result<String, String> {
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("UIA: {e}"))?;
    let el = uia.GetFocusedElement().map_err(|e| format!("no focused element: {e}"))?;
    let class = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
    let ctl = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
    let pat: IUIAutomationTextPattern = el
        .GetCurrentPatternAs(UIA_TextPatternId)
        .map_err(|_| format!("focused element has no TextPattern (class {class:?}, control type {ctl})"))?;
    let ranges = pat.GetSelection().map_err(|e| format!("GetSelection: {e}"))?;
    if ranges.Length().unwrap_or(0) == 0 {
        return Err(format!("empty selection (class {class:?})"));
    }
    let text = ranges.GetElement(0).and_then(|r| r.GetText(512)).map_err(|e| format!("GetText: {e}"))?;
    Ok(text.to_string())
}

// ---------------------------------------------------------------- finding the menu

struct Found {
    x: i32,
    y: i32,
    own_pid: u32,
    cands: Vec<(isize, RECT, String)>,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let f = &mut *(lparam.0 as *mut Found);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return true.into();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == f.own_pid {
        return true.into();
    }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return true.into();
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 40 || h < 20 || w > scale(700) || h > scale(1000) {
        return true.into();
    }
    // A menu opens with one of its corners at the cursor (the others when it would run off screen).
    let near = |cx: i32, cy: i32| (cx - f.x).abs() <= scale(24) && (cy - f.y).abs() <= scale(24);
    if near(r.left, r.top) || near(r.right, r.top) || near(r.left, r.bottom) || near(r.right, r.bottom) {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        f.cands.push((hwnd.0 as isize, r, String::from_utf16_lossy(&buf[..n])));
    }
    true.into()
}

unsafe fn find_menu(x: i32, y: i32) -> Option<(isize, RECT, String)> {
    let mut f = Found { x, y, own_pid: std::process::id(), cands: Vec::new() };
    let _ = EnumWindows(Some(enum_proc), LPARAM(&mut f as *mut Found as isize));
    for (h, r, c) in &f.cands {
        log(&format!(
            "  menu candidate: hwnd {h:#x} class {c:?} rect ({}, {}) - ({}, {})",
            r.left, r.top, r.right, r.bottom
        ));
    }
    if f.cands.is_empty() {
        log("  no window with a corner at the cursor: the chip will sit above the cursor instead");
    }
    f.cands.into_iter().next() // EnumWindows walks top to bottom: the first is the topmost
}

// ---------------------------------------------------------------- the chip window

const CHIP_W: i32 = 250;
const CHIP_H: i32 = 34;

unsafe extern "system" fn chip_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        MSG_SHOW => {
            let s = Box::from_raw(wparam.0 as *mut Show);
            show_chip(hwnd, *s);
            LRESULT(0)
        }
        MSG_HIT => {
            let word = CHIP_WORD.lock().unwrap().clone();
            log(&format!("CLICK ON THE CHIP seen by the mouse hook (abbreviation would be {word:?})"));
            hide_chip(hwnd, "clicked");
            std::thread::spawn(move || {
                let text = wide(&format!("The New snippet window would open now.\n\nAbbreviation: {word}"));
                MessageBoxW(
                    None,
                    PCWSTR(text.as_ptr()),
                    w!("lambexpand spike"),
                    MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
                );
            });
            LRESULT(0)
        }
        MSG_DISMISS => {
            if CHIP_VISIBLE.load(Ordering::Relaxed) {
                hide_chip(hwnd, "clicked elsewhere");
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_POLL => {
            if CHIP_VISIBLE.load(Ordering::Relaxed) {
                let m = MENU_HWND.load(Ordering::Relaxed);
                let age = SHOWN_AT.lock().unwrap().map_or(Duration::ZERO, |t| t.elapsed());
                if age > CHIP_LIFETIME {
                    hide_chip(hwnd, "timed out");
                } else if m != 0 && age > Duration::from_millis(400) {
                    let mh = hwnd_from(m);
                    if !IsWindow(Some(mh)).as_bool() || !IsWindowVisible(mh).as_bool() {
                        hide_chip(hwnd, "the menu closed");
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            log("the chip's own window procedure received WM_LBUTTONDOWN");
            LRESULT(0)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_chip(hwnd: HWND, s: Show) {
    let (w, h) = (scale(CHIP_W), scale(CHIP_H));
    let gap = scale(4);
    let mon = MonitorFromPoint(POINT { x: s.x, y: s.y }, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let work = mi.rcWork;
    let (mut px, mut py) = match &s.menu {
        Some((_, r, _)) => {
            let below = r.bottom + gap;
            if below + h <= work.bottom { (r.left, below) } else { (r.left, r.top - h - gap) }
        }
        None => (s.x, s.y - h - gap),
    };
    px = px.clamp(work.left, (work.right - w).max(work.left));
    py = py.clamp(work.top, (work.bottom - h).max(work.top));
    let mut shown: String = s.word.chars().take(18).collect();
    if s.word.chars().count() > 18 {
        shown.push('…');
    }
    *CHIP_TEXT.lock().unwrap() = format!("+  Add snippet \u{201c}{shown}\u{201d}");
    *CHIP_WORD.lock().unwrap() = s.word;
    MENU_HWND.store(s.menu.map_or(0, |(h, _, _)| h), Ordering::Relaxed);
    CHIP_L.store(px, Ordering::Relaxed);
    CHIP_T.store(py, Ordering::Relaxed);
    CHIP_R.store(px + w, Ordering::Relaxed);
    CHIP_B.store(py + h, Ordering::Relaxed);
    *SHOWN_AT.lock().unwrap() = Some(Instant::now());
    CHIP_VISIBLE.store(true, Ordering::Relaxed);
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), px, py, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
    SetTimer(Some(hwnd), TIMER_POLL, 150, None);
    log(&format!("chip shown at ({px}, {py}) size {w}x{h}; click it, click elsewhere, or press Esc to close the menu"));
}

unsafe fn hide_chip(hwnd: HWND, why: &str) {
    CHIP_VISIBLE.store(false, Ordering::Relaxed);
    let _ = KillTimer(Some(hwnd), TIMER_POLL);
    let _ = ShowWindow(hwnd, SW_HIDE);
    log(&format!("chip hidden ({why})"));
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut r = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r);
    let bg = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00_F4_EE_E6)); // BGR: a warm cream
    FillRect(dc, &r, bg);
    let _ = DeleteObject(bg.into());
    let edge = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00_5B_7A_B8)); // BGR
    FrameRect(dc, &r, edge);
    let _ = DeleteObject(edge.into());
    let font: HFONT = CreateFontW(
        -scale(15), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY, FF_DONTCARE.0 as u32, w!("Segoe UI"),
    );
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, windows::Win32::Foundation::COLORREF(0x00_30_30_30));
    let mut text: Vec<u16> = CHIP_TEXT.lock().unwrap().encode_utf16().collect();
    DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    let _ = DeleteObject(font.into());
    let _ = EndPaint(hwnd, &ps);
}

fn main() {
    *START.lock().unwrap() = Some(Instant::now());
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None).unwrap();
        let class = w!("LambExpandChipSpike");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(chip_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("chip"),
            WS_POPUP,
            0,
            0,
            scale(CHIP_W),
            scale(CHIP_H),
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("chip window");
        CHIP_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        let _hook: HHOOK = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(hinst.into()), 0).expect("mouse hook");
        log("spike running. Select a word in any app and right-click it. Ctrl+C here to quit.");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

//! The always-on-top overlay windows that host the Island (or the corner stack).
//!
//! There is one overlay window per screen the user picked (Settings › Screens).
//! `overlay` (from tauri.conf.json) always exists and sits on the first of them;
//! it alone owns the global shortcuts and the sound, so nothing happens twice.
//! Further screens get `overlay-2`, `overlay-3`, … created on demand.
//!
//! Each frontend measures what it needs and reports a logical size; a height of
//! 0 hides its window. The window is anchored on its screen according to the
//! user's position preference. On Windows it is shown without activation, so
//! the overlay never steals focus from the editor or terminal.
//!
//! The window is larger than the island (room for the shadow, the widest card
//! and the resize steps). Each frontend also reports the island's visible size,
//! and clicks outside it pass through to whatever lies underneath.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

use crate::error::Result;
use crate::screens;
use crate::state::AppState;
use crate::store::OverlayPosition;

/// The first overlay window; it receives the shortcuts.
pub const LABEL: &str = "overlay";
/// Asks the overlay to open the recent-activity overview.
pub const EVENT_OVERVIEW: &str = "nod://overview";
/// A revealed window the frontend doesn't claim within this time is hidden again.
const REVEAL_TIMEOUT: Duration = Duration::from_secs(3);
/// How often connected screens are checked (plugged in, removed, rearranged).
const SCREEN_POLL: Duration = Duration::from_secs(3);
/// How often the cursor is checked against the visible islands.
const HIT_POLL: Duration = Duration::from_millis(30);

/// Layout requests per window (see `reveal`).
static LAYOUTS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
/// The screen (Windows device name) each overlay window belongs to.
static SCREENS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
/// Serialises `sync`, so two runs never create the same window.
static SYNC: Mutex<()> = Mutex::new(());
/// The visible island per window (see `set_hit`). No entry: the whole window
/// takes clicks, as it did before the frontend reported anything.
static HITS: LazyLock<Mutex<HashMap<String, Hit>>> = LazyLock::new(Default::default);

/// Where the island is drawn inside its window, in logical px.
#[derive(Clone, Copy, Debug)]
struct Hit {
    width: f64,
    height: f64,
    /// Corner position only: distance from the window's right and bottom edges.
    right: f64,
    bottom: f64,
    position: OverlayPosition,
}

impl Hit {
    /// The island's rectangle in screen pixels for a window at `frame`
    /// (left, top, right, bottom) with the given scale.
    fn rect(&self, frame: (i32, i32, i32, i32), scale: f64) -> (f64, f64, f64, f64) {
        let (left, top, right, bottom) = (
            f64::from(frame.0),
            f64::from(frame.1),
            f64::from(frame.2),
            f64::from(frame.3),
        );
        let (w, h) = (self.width * scale, self.height * scale);
        match self.position {
            // Hangs from the top edge, centred.
            OverlayPosition::Island => {
                let x = left + (right - left - w) / 2.0;
                (x, top, x + w, top + h)
            }
            OverlayPosition::Corner => {
                let x = right - self.right * scale - w;
                let y = bottom - self.bottom * scale - h;
                (x, y, x + w, y + h)
            }
        }
    }

    /// Whether the cursor at `point` (screen pixels) is over the island.
    fn contains(&self, frame: (i32, i32, i32, i32), scale: f64, point: (i32, i32)) -> bool {
        if self.width < 1.0 || self.height < 1.0 {
            return false;
        }
        let (x0, y0, x1, y1) = self.rect(frame, scale);
        let (x, y) = (f64::from(point.0), f64::from(point.1));
        x >= x0 && x < x1 && y >= y0 && y < y1
    }
}

fn is_overlay(label: &str) -> bool {
    label == LABEL || label.starts_with("overlay-")
}

fn label_for(index: usize) -> String {
    if index == 0 {
        LABEL.to_owned()
    } else {
        format!("{LABEL}-{}", index + 1)
    }
}

fn windows(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows()
        .into_values()
        .filter(|w| is_overlay(w.label()))
        .collect()
}

fn layouts(label: &str) -> u64 {
    LAYOUTS
        .lock()
        .expect("layouts lock")
        .get(label)
        .copied()
        .unwrap_or(0)
}

/// The monitor a window belongs to, falling back to the primary one.
fn monitor_of(window: &WebviewWindow) -> Result<Option<Monitor>> {
    let screen = SCREENS
        .lock()
        .expect("screens lock")
        .get(window.label())
        .cloned();
    if let Some(screen) = screen
        && let Some(monitor) = window
            .available_monitors()?
            .into_iter()
            .find(|m| m.name() == Some(&screen))
    {
        return Ok(Some(monitor));
    }
    Ok(window.primary_monitor()?.or(window.current_monitor()?))
}

/// Computes the overlay's physical frame. Spacing to the screen edges is
/// padding inside the (transparent) window, so shadows are never clipped.
fn frame(
    window: &WebviewWindow,
    position: OverlayPosition,
    width: f64,
    height: f64,
) -> Result<Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>> {
    let Some(monitor) = monitor_of(window)? else {
        return Ok(None);
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let width = ((width * scale).round() as u32).min(area.size.width);
    let height = ((height * scale).round() as u32).min(area.size.height);
    let (x, y) = match position {
        OverlayPosition::Island => (
            area.position.x + (area.size.width as i32 - width as i32) / 2,
            area.position.y,
        ),
        OverlayPosition::Corner => (
            area.position.x + area.size.width as i32 - width as i32,
            area.position.y + area.size.height as i32 - height as i32,
        ),
    };
    Ok(Some((
        PhysicalPosition::new(x, y),
        PhysicalSize::new(width, height),
    )))
}

/// The window's current size in logical px.
fn logical_size(window: &WebviewWindow) -> (f64, f64) {
    let scale = window.scale_factor().unwrap_or(1.0);
    window
        .inner_size()
        .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
        .unwrap_or((480.0, 120.0))
}

/// Shows every overlay (if hidden) so the frontends can render and measure new
/// content; WebView2 doesn't render a hidden window.
pub fn reveal(app: &AppHandle) {
    for window in windows(app) {
        reveal_window(app, &window);
    }
}

/// The transparent window catches clicks even where nothing is drawn, so if the
/// frontend doesn't lay it out soon (still loading, or nothing to show), it is
/// hidden again instead of sitting invisibly over the top of the screen.
fn reveal_window(app: &AppHandle, window: &WebviewWindow) {
    if platform::is_visible(window) {
        return;
    }
    let (width, height) = logical_size(window);
    let label = window.label().to_owned();
    let seen = layouts(&label);
    if place(app, window, width, height.max(1.0)).is_err() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(REVEAL_TIMEOUT).await;
        if layouts(&label) != seen {
            return;
        }
        let main = app.clone();
        let _ = app.run_on_main_thread(move || {
            // Re-check on the UI thread: a layout may have arrived meanwhile.
            if layouts(&label) == seen
                && let Some(window) = main.get_webview_window(&label)
            {
                let _ = platform::hide(&window);
            }
        });
    });
}

/// Opens the overview in the island (from the tray), on every chosen screen.
pub fn show_overview(app: &AppHandle) {
    reveal(app);
    for window in windows(app) {
        let _ = app.emit_to(window.label(), EVENT_OVERVIEW, ());
    }
}

/// Resizes and anchors an overlay on its frontend's request; a height below 1
/// hides it.
pub fn layout(app: &AppHandle, window: &WebviewWindow, width: f64, height: f64) -> Result<()> {
    *LAYOUTS
        .lock()
        .expect("layouts lock")
        .entry(window.label().to_owned())
        .or_default() += 1;
    place(app, window, width, height)
}

fn position(app: &AppHandle) -> OverlayPosition {
    app.state::<AppState>()
        .config
        .lock()
        .expect("config lock")
        .prefs
        .position
}

/// Records the island's visible size (logical px) inside `window`; for the
/// corner position also its distance from the window's right and bottom edges.
/// A size of 0 lets every click through.
pub fn set_hit(
    app: &AppHandle,
    window: &WebviewWindow,
    width: f64,
    height: f64,
    right: f64,
    bottom: f64,
) {
    let finite = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let hit = Hit {
        width: finite(width),
        height: finite(height),
        right: finite(right),
        bottom: finite(bottom),
        position: position(app),
    };
    HITS.lock()
        .expect("hits lock")
        .insert(window.label().to_owned(), hit);
}

/// Lets clicks beside the island reach the windows underneath: every visible
/// overlay takes the mouse only while the cursor is over its island.
fn follow_cursor(app: &AppHandle) {
    let Some(cursor) = platform::cursor() else {
        return;
    };
    for window in windows(app) {
        if !platform::is_visible(&window) {
            continue;
        }
        let hit = HITS.lock().expect("hits lock").get(window.label()).copied();
        let Some(hit) = hit else { continue };
        let Some((frame, scale)) = platform::frame(&window) else {
            continue;
        };
        let pass = !hit.contains(frame, scale, cursor);
        if platform::passes_clicks(&window) != pass {
            let target = window.clone();
            let _ = app.run_on_main_thread(move || platform::pass_clicks(&target, pass));
        }
    }
}

fn place(app: &AppHandle, window: &WebviewWindow, width: f64, height: f64) -> Result<()> {
    if !width.is_finite() || !height.is_finite() || height < 1.0 || width < 1.0 {
        return platform::hide(window);
    }
    let position = position(app);
    let Some((origin, size)) = frame(window, position, width, height)? else {
        return Ok(());
    };
    // Every move/resize/show makes WebView2 and the GPU driver rebuild the
    // transparent surface; skip calls that would change nothing.
    let placed =
        || window.outer_position().ok() == Some(origin) && window.outer_size().ok() == Some(size);
    if platform::is_visible(window) && placed() {
        return Ok(());
    }
    platform::show_at(window, origin, size)?;
    // Moving onto a screen with another scale makes Windows resize the window
    // to keep its old logical size; the second call puts the frame back.
    if !placed() {
        platform::show_at(window, origin, size)?;
    }
    Ok(())
}

/// Sets up the first overlay and follows the chosen screens from then on.
pub fn init(app: &AppHandle) -> Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        platform::make_non_activating(&window)?;
    }
    let screens_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let app = screens_app;
        let mut last = String::new();
        loop {
            // Screens plugged in, removed or rearranged: match the windows again.
            let current = signature(&app);
            if current != last {
                sync(&app, !last.is_empty());
                last = current;
            }
            tokio::time::sleep(SCREEN_POLL).await;
        }
    });
    if platform::CLICK_THROUGH {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                follow_cursor(&app);
                tokio::time::sleep(HIT_POLL).await;
            }
        });
    }
    Ok(())
}

/// Describes the connected screens; changes when one is added, removed or moved.
fn signature(app: &AppHandle) -> String {
    screens::monitors(app)
        .iter()
        .map(|m| {
            let area = m.work_area();
            format!(
                "{:?}@{},{} {}x{} {}",
                m.name(),
                area.position.x,
                area.position.y,
                area.size.width,
                area.size.height,
                m.scale_factor()
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Re-matches the overlays after the screen preference changed.
pub fn screens_changed(app: &AppHandle) {
    let app = app.clone();
    // Not inline: creating a window from a synchronous command deadlocks on Windows.
    tauri::async_runtime::spawn(async move { sync(&app, false) });
}

/// One overlay window per chosen screen: creates missing ones, closes the rest
/// and moves visible windows whose screen changed (or all, after the screens
/// themselves changed).
fn sync(app: &AppHandle, replace_all: bool) {
    let _guard = SYNC.lock().expect("sync lock");
    let prefs = app
        .state::<AppState>()
        .config
        .lock()
        .expect("config lock")
        .prefs
        .clone();
    let targets: Vec<Option<String>> = screens::targets(app, &prefs)
        .iter()
        .map(|m| m.name().cloned())
        .collect();
    let count = targets.len().max(1);
    let wanted: Vec<String> = (0..count).map(label_for).collect();

    for window in windows(app) {
        if !wanted.iter().any(|label| label == window.label()) {
            SCREENS.lock().expect("screens lock").remove(window.label());
            LAYOUTS.lock().expect("layouts lock").remove(window.label());
            HITS.lock().expect("hits lock").remove(window.label());
            let _ = window.destroy();
        }
    }

    for (index, label) in wanted.iter().enumerate() {
        let screen = targets.get(index).cloned().flatten();
        let previous = {
            let mut assigned = SCREENS.lock().expect("screens lock");
            match &screen {
                Some(screen) => assigned.insert(label.clone(), screen.clone()),
                None => assigned.remove(label),
            }
        };
        let window = match app.get_webview_window(label) {
            Some(window) => window,
            None => match create(app, label) {
                Ok(window) => window,
                Err(error) => {
                    crate::logger::write("rust", &format!("cannot open overlay {label}: {error}"));
                    continue;
                }
            },
        };
        if (replace_all || previous != screen) && platform::is_visible(&window) {
            let (width, height) = logical_size(&window);
            let _ = place(app, &window, width, height);
        }
    }
}

/// A further overlay window, configured like `overlay` in tauri.conf.json.
fn create(app: &AppHandle, label: &str) -> Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("overlay.html".into()))
        .title("Nod overlay")
        .inner_size(480.0, 120.0)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(false)
        .visible(false)
        .build()?;
    platform::make_non_activating(&window)?;
    Ok(window)
}

/// Gives the island keyboard focus (the user clicked into the reply field),
/// remembering which window had it.
pub fn take_focus(window: &WebviewWindow) -> Result<()> {
    platform::take_focus(window)
}

/// Hands keyboard focus back to the window that had it before.
pub fn release_focus() {
    platform::release_focus();
}

#[cfg(windows)]
mod platform {
    use std::sync::Mutex;

    use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible, SET_WINDOW_POS_FLAGS, SW_HIDE,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };

    use crate::error::Result;

    /// The window that had focus before the island took it (as a raw handle).
    static PREVIOUS: Mutex<Option<isize>> = Mutex::new(None);

    pub const CLICK_THROUGH: bool = true;
    /// Windows skips a window in hit testing only with both bits (as Electron's
    /// and tao's "ignore cursor events" do); other style bits stay untouched.
    const PASS_THROUGH: isize = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;

    /// The cursor in screen pixels.
    pub fn cursor() -> Option<(i32, i32)> {
        let mut point = POINT::default();
        // SAFETY: writes into the local POINT.
        unsafe { GetCursorPos(&mut point) }.ok()?;
        Some((point.x, point.y))
    }

    /// The window's frame (left, top, right, bottom) in screen pixels, and its scale.
    pub fn frame(window: &WebviewWindow) -> Option<((i32, i32, i32, i32), f64)> {
        let hwnd = window.hwnd().ok()?;
        let mut rect = RECT::default();
        // SAFETY: writes into the local RECT.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        let scale = window.scale_factor().ok()?;
        Some(((rect.left, rect.top, rect.right, rect.bottom), scale))
    }

    pub fn passes_clicks(window: &WebviewWindow) -> bool {
        window.hwnd().is_ok_and(|hwnd| {
            // SAFETY: reads a style of our own window.
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
            style & PASS_THROUGH == PASS_THROUGH
        })
    }

    /// Lets clicks through the whole window (`true`) or takes them again.
    pub fn pass_clicks(window: &WebviewWindow, pass: bool) {
        let Ok(hwnd) = window.hwnd() else { return };
        // SAFETY: plain style bit update on our own window (on its UI thread).
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = if pass {
                style | PASS_THROUGH
            } else {
                style & !PASS_THROUGH
            };
            if next != style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    pub fn make_non_activating(window: &WebviewWindow) -> Result<()> {
        let hwnd = window.hwnd()?;
        // SAFETY: plain style bit update on our own window.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
        }
        Ok(())
    }

    pub fn take_focus(window: &WebviewWindow) -> Result<()> {
        let own = window.hwnd()?;
        // SAFETY: querying the foreground window has no preconditions.
        let previous = unsafe { GetForegroundWindow() };
        if previous != own && !previous.is_invalid() {
            *PREVIOUS.lock().expect("focus lock") = Some(previous.0 as isize);
        }
        // Not `window.set_focus()`: tao only activates windows it believes are
        // visible, and the overlay is shown with SetWindowPos behind its back, so
        // that call silently did nothing and keystrokes stayed in the terminal.
        // The click reached WebView2's input window (another process), so Windows
        // may still refuse SetForegroundWindow; sharing the foreground thread's
        // input state for the call lifts that restriction.
        // SAFETY: plain Win32 calls on valid (or harmlessly stale) handles; the
        // command runs on the main thread, which owns the overlay window.
        unsafe {
            if !SetForegroundWindow(own).as_bool() {
                let current = GetCurrentThreadId();
                let foreground = GetWindowThreadProcessId(previous, None);
                let attached = foreground != 0
                    && foreground != current
                    && AttachThreadInput(current, foreground, true).as_bool();
                let _ = SetForegroundWindow(own);
                if attached {
                    let _ = AttachThreadInput(current, foreground, false);
                }
            }
        }
        // Moves keyboard focus into the page itself (WebView2 controller).
        window.as_ref().set_focus()?;
        Ok(())
    }

    pub fn release_focus() {
        if let Some(previous) = PREVIOUS.lock().expect("focus lock").take() {
            // SAFETY: a stale handle just makes the call fail.
            unsafe {
                let _ = SetForegroundWindow(HWND(previous as *mut _));
            }
        }
    }

    pub fn is_visible(window: &WebviewWindow) -> bool {
        window
            .hwnd()
            .is_ok_and(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() })
    }

    pub fn show_at(
        window: &WebviewWindow,
        position: PhysicalPosition<i32>,
        size: PhysicalSize<u32>,
    ) -> Result<()> {
        let hwnd = window.hwnd()?;
        // Only "show" when hidden: re-showing a visible window forces a repaint flash.
        let show = if is_visible(window) {
            SET_WINDOW_POS_FLAGS(0)
        } else {
            // A window that becomes visible while layered may stay blank; it
            // appears clickable and lets clicks through again on the next poll.
            pass_clicks(window, false);
            SWP_SHOWWINDOW
        };
        // One call: move, resize, raise to topmost and show – without activating.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                position.x,
                position.y,
                size.width as i32,
                size.height as i32,
                SWP_NOACTIVATE | show,
            );
        }
        Ok(())
    }

    pub fn hide(window: &WebviewWindow) -> Result<()> {
        if !is_visible(window) {
            return Ok(());
        }
        let hwnd = window.hwnd()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

    use crate::error::Result;

    /// Click-through is only implemented on Windows.
    pub const CLICK_THROUGH: bool = false;

    pub fn cursor() -> Option<(i32, i32)> {
        None
    }

    pub fn frame(_window: &WebviewWindow) -> Option<((i32, i32, i32, i32), f64)> {
        None
    }

    pub fn passes_clicks(_window: &WebviewWindow) -> bool {
        false
    }

    pub fn pass_clicks(_window: &WebviewWindow, _pass: bool) {}

    pub fn make_non_activating(_window: &WebviewWindow) -> Result<()> {
        Ok(())
    }

    pub fn take_focus(window: &WebviewWindow) -> Result<()> {
        Ok(window.set_focus()?)
    }

    pub fn release_focus() {}

    pub fn is_visible(window: &WebviewWindow) -> bool {
        window.is_visible().unwrap_or(false)
    }

    pub fn show_at(
        window: &WebviewWindow,
        position: PhysicalPosition<i32>,
        size: PhysicalSize<u32>,
    ) -> Result<()> {
        window.set_size(size)?;
        window.set_position(position)?;
        window.show()?;
        Ok(())
    }

    pub fn hide(window: &WebviewWindow) -> Result<()> {
        Ok(window.hide()?)
    }
}

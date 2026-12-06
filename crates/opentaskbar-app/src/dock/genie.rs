//! Draws a disposable snapshot around the existing Win32 window action.

mod gpu;

use super::{DockEdge, DockState, effective_edge, layout};
use gpu::{Capture, Gpu, Overlay, Snapshot};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};
use std::time::{Duration, Instant};
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::{
    Foundation::RECT as RawRect,
    Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowDisplayAffinity, GetWindowPlacement,
        GetWindowThreadProcessId, IsIconic, SW_MINIMIZE, ShowWindow, WDA_NONE, WINDOWPLACEMENT,
    },
};

const PREPARE_LIMIT: Duration = Duration::from_millis(200);
const TRAVEL: Duration = Duration::from_millis(360);
/// How long a minimized window's snapshot can be reused for the restore genie.
const SNAPSHOT_LIFETIME: Duration = Duration::from_mins(5);
/// Keep a few windows' snapshots so minimizing several apps in a row does not
/// evict the one the user restores next.
const SNAPSHOT_CACHE_MAX: usize = 3;
static CAPTURE_BUSY: AtomicBool = AtomicBool::new(false);
/// When the current capture worker started, so a hung one cannot disable Genie
/// until the next restart.
static CAPTURE_STARTED: Mutex<Option<Instant>> = Mutex::new(None);
static RENDERER: Mutex<Renderer> = Mutex::new(Renderer::Disabled);
/// Last renderer preparation attempt, used to retry a failed or stuck init.
static RENDERER_LAST_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);

fn foreground_hwnd() -> usize {
    // SAFETY: GetForegroundWindow takes no input pointers.
    unsafe { GetForegroundWindow() as usize }
}

enum Renderer {
    Disabled,
    Preparing(Receiver<windows::core::Result<Arc<Gpu>>>),
    Ready(Arc<Gpu>),
    Unavailable,
}

pub(super) fn update_renderer(settings: &opentaskbar_core::settings::DockSettings) {
    let mut renderer = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !settings.genie_effect || !settings.animations_enabled || settings.focus_mode {
        *renderer = Renderer::Disabled;
        return;
    }
    let now = Instant::now();
    // Poll a prepared result first: a completed init must not be mistaken for a
    // stalled one and restarted. Only an empty channel older than the backoff is
    // treated as stuck.
    if let Renderer::Preparing(receive) = &*renderer {
        match receive.try_recv() {
            Ok(Ok(gpu)) => *renderer = Renderer::Ready(gpu),
            Ok(Err(error)) => {
                log_error("preparing GPU", &error);
                *renderer = Renderer::Unavailable;
            }
            Err(TryRecvError::Disconnected) => *renderer = Renderer::Unavailable,
            Err(TryRecvError::Empty) => {}
        }
    }
    let stale = {
        let guard = RENDERER_LAST_ATTEMPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (*guard).is_none_or(|attempt| now.duration_since(attempt) >= Duration::from_secs(10))
    };
    match &*renderer {
        Renderer::Ready(_) => return,
        Renderer::Preparing(_) | Renderer::Unavailable if !stale => return,
        // Disabled, a stuck preparation, or a failed init past the backoff:
        // (re)start below.
        _ => {}
    }
    let (send, receive) = channel();
    *renderer = match std::thread::Builder::new()
        .name("genie-renderer".into())
        .spawn(move || drop(send.send(Gpu::new().map(Arc::new))))
    {
        Ok(_) => Renderer::Preparing(receive),
        Err(error) => {
            opentaskbar_core::log::warn(format!("Genie: starting renderer preparation: {error}"));
            Renderer::Unavailable
        }
    };
    if let Ok(mut slot) = RENDERER_LAST_ATTEMPT.lock() {
        *slot = Some(now);
    }
}

/// Rebuilds the device after a display loss. A suspended session can invalidate
/// the D3D device before any draw reports it, so a half-dead renderer would
/// otherwise keep failing and disable Genie permanently.
pub(super) fn reset_renderer(settings: &opentaskbar_core::settings::DockSettings) {
    CAPTURE_BUSY.store(false, Ordering::Release);
    *CAPTURE_STARTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Renderer::Disabled;
    update_renderer(settings);
}

fn renderer() -> Option<Arc<Gpu>> {
    let mut renderer = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Renderer::Preparing(receive) = &*renderer {
        *renderer = match receive.try_recv() {
            Ok(Ok(gpu)) => Renderer::Ready(gpu),
            Ok(Err(error)) => {
                log_error("preparing GPU", &error);
                Renderer::Unavailable
            }
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Renderer::Unavailable,
        };
    }
    match &*renderer {
        Renderer::Ready(gpu) => Some(Arc::clone(gpu)),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
    hwnd: usize,
    pid: u32,
}

impl Window {
    fn hwnd(self) -> HWND {
        HWND(self.hwnd as _)
    }

    fn live(self) -> bool {
        let mut pid = 0;
        // SAFETY: the OS validates the handle and writes into a local PID.
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd().0, &raw mut pid) };
        thread != 0 && self.pid == pid
    }

    fn minimized(self) -> bool {
        // SAFETY: Win32 accepts invalid handles and reports a false result.
        unsafe { IsIconic(self.hwnd().0) != 0 }
    }

    fn foreground(self) -> bool {
        foreground_hwnd() == self.hwnd
    }

    fn capture_excluded(self) -> bool {
        let mut affinity = WDA_NONE;
        // SAFETY: Win32 validates the HWND and writes into a local value.
        let read = unsafe { GetWindowDisplayAffinity(self.hwnd().0, &raw mut affinity) };
        read != 0 && affinity != WDA_NONE
    }

    fn normal_position(self) -> Option<RECT> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is initialized to its documented size before Win32 fills it.
        let success = unsafe { GetWindowPlacement(self.hwnd().0, &raw mut placement) };
        let rect = placement.rcNormalPosition;
        (success != 0).then_some(RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    fn minimize(self) {
        if self.live() && !self.minimized() && self.foreground() {
            // SAFETY: the HWND's process and current window state were just checked.
            unsafe {
                ShowWindow(self.hwnd().0, SW_MINIMIZE);
            }
        }
    }

    fn class_name(self) -> String {
        let mut buf = [0u16; 128];
        // SAFETY: Win32 writes at most `buf.len()` UTF-16 units into the buffer.
        let len = unsafe { GetClassNameW(self.hwnd().0, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }

    fn bounds(self) -> Option<RECT> {
        let mut bounds = RawRect::default();
        // SAFETY: the documented attribute writes a RECT into a local output buffer.
        let status = unsafe {
            DwmGetWindowAttribute(
                self.hwnd().0,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut bounds).cast(),
                std::mem::size_of::<RawRect>() as u32,
            )
        };
        (status >= 0 && bounds.left < bounds.right && bounds.top < bounds.bottom).then_some(RECT {
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
        })
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    rect: RECT,
    point: (i32, i32),
    edge: DockEdge,
}

impl Geometry {
    fn surface(self) -> RECT {
        // Leave room around an icon outside the source bounds for the shader's neck.
        const MOUTH_MARGIN: i32 = 20;
        let (x_margin, y_margin) = match self.edge {
            DockEdge::Bottom => (MOUTH_MARGIN, 0),
            DockEdge::Left | DockEdge::Right => (0, MOUTH_MARGIN),
        };
        RECT {
            left: self.rect.left.min(self.point.0 - x_margin),
            top: self.rect.top.min(self.point.1 - y_margin),
            right: self.rect.right.max(self.point.0 + x_margin + 1),
            bottom: self.rect.bottom.max(self.point.1 + y_margin + 1),
        }
    }
}

#[derive(Clone)]
struct Image {
    gpu: Arc<Gpu>,
    snapshot: Snapshot,
    rect: RECT,
    normal_position: RECT,
}

enum Stage {
    Capturing {
        result: Receiver<windows::core::Result<Option<Image>>>,
        geometry: Geometry,
        deadline: Instant,
    },
    Minimizing {
        image: Image,
        overlay: Overlay,
        geometry: Geometry,
        start: Instant,
    },
    Cached {
        image: Image,
        expires: Instant,
    },
    Restoring {
        image: Image,
        overlay: Overlay,
        geometry: Geometry,
        start: Instant,
        foreground: usize,
    },
}

pub(super) struct Transition {
    window: Window,
    monitor: RECT,
    stage: Stage,
    /// When this transition started, used to abandon a stalled one instead of
    /// swallowing clicks forever.
    started: Instant,
}

/// A transition that has not finished in this time is treated as stalled (VSync
/// stopped, capture hung, window wedged) and a new click may replace it.
const TRANSITION_TIMEOUT: Duration = Duration::from_millis(1500);

/// Snapshot kept after a minimize so restoring the same window can animate.
pub(super) struct CachedImage {
    window: Window,
    monitor: RECT,
    image: Image,
    expires: Instant,
}

fn start_capture(
    window: Window,
    rect: RECT,
    deadline: Instant,
) -> Option<Receiver<windows::core::Result<Option<Image>>>> {
    let Some(gpu) = renderer() else {
        opentaskbar_core::log::info("Genie: renderer not ready");
        return None;
    };
    struct CapturePermit;
    impl Drop for CapturePermit {
        fn drop(&mut self) {
            CAPTURE_BUSY.store(false, Ordering::Release);
        }
    }
    let now = Instant::now();
    let stale = {
        let guard = CAPTURE_STARTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (*guard).is_some_and(|started| now.duration_since(started) >= Duration::from_secs(2))
    };
    if CAPTURE_BUSY.swap(true, Ordering::Acquire) {
        if !stale {
            opentaskbar_core::log::info("Genie: previous capture still running");
            return None;
        }
        // A worker is stuck (hung window or GPU call). Free the gate so the next
        // attempt can capture instead of disabling Genie until restart.
        CAPTURE_BUSY.store(false, Ordering::Release);
        opentaskbar_core::log::warn("Genie: reset a stuck capture worker");
        return None;
    }
    *CAPTURE_STARTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(now);
    let permit = CapturePermit;
    let (send, receive) = channel();
    let worker = std::thread::Builder::new()
        .name("genie-capture".into())
        .spawn(move || {
            let _permit = permit;
            // SAFETY: this thread owns the COM apartment and balances successful initialization.
            let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
            let initialized = apartment.is_ok();
            let result = apartment.and_then(|()| capture_image(gpu, window, rect, deadline));
            drop(send.send(result));
            if initialized {
                // SAFETY: balances CoInitializeEx on the same thread after the capture closed.
                unsafe { CoUninitialize() };
            }
        });
    match worker {
        Ok(_) => Some(receive),
        Err(error) => {
            opentaskbar_core::log::warn(format!("Genie: could not start capture worker: {error}"));
            None
        }
    }
}

fn capture_image(
    gpu: Arc<Gpu>,
    window: Window,
    rect: RECT,
    deadline: Instant,
) -> windows::core::Result<Option<Image>> {
    if !GraphicsCaptureSession::IsSupported()? {
        return Ok(None);
    }
    if Instant::now() >= deadline
        || !window.live()
        || !window.foreground()
        || window.minimized()
        || window.capture_excluded()
    {
        return Ok(None);
    }
    let Some(normal_position) = window.normal_position() else {
        return Ok(None);
    };
    // UWP/ApplicationFrameHost windows are not reliably capturable with
    // `CreateForWindow`; likewise some elevated/custom-hosted windows. Fall back
    // to capturing the monitor and cropping the window rect, which works for
    // anything visible on screen.
    let capture = if window
        .class_name()
        .eq_ignore_ascii_case("ApplicationFrameWindow")
    {
        Capture::start_monitor(&gpu, window.hwnd(), rect)?
    } else {
        match Capture::start(&gpu, window.hwnd()) {
            Ok(capture) => capture,
            Err(error) => {
                log_error("window capture; trying monitor capture", &error);
                Capture::start_monitor(&gpu, window.hwnd(), rect)?
            }
        }
    };
    while Instant::now() < deadline {
        if let Some(snapshot) = capture.snapshot(&gpu)? {
            return Ok(Some(Image {
                gpu,
                snapshot,
                rect,
                normal_position,
            }));
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    Ok(None)
}

/// Smoothstep time curve: soft acceleration out of the dock and a soft landing
/// back into it. Monotonic, so restore (1 -> 0) reverses cleanly.
fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// DWM bounds can drift by a pixel or two between the capture start and the
/// frame; treat that as the same geometry instead of dropping the animation.
fn rects_close(a: RECT, b: RECT) -> bool {
    const TOLERANCE: i32 = 2;
    (a.left - b.left).abs() <= TOLERANCE
        && (a.top - b.top).abs() <= TOLERANCE
        && (a.right - b.right).abs() <= TOLERANCE
        && (a.bottom - b.bottom).abs() <= TOLERANCE
}

impl DockState {
    fn genie_enabled(&self) -> bool {
        self.settings.genie_effect
            && self.animations_effective()
            && super::win32::client_area_animations_enabled()
            && !self.is_suspended()
    }

    fn genie_monitor(&self) -> RECT {
        RECT {
            left: self.monitor.left,
            top: self.monitor.top,
            right: self.monitor.right,
            bottom: self.monitor.bottom,
        }
    }

    fn genie_target(&self, index: usize) -> Option<((i32, i32), DockEdge)> {
        let slot = self.slots.get(index)?;
        let (pill_left, pill_top, pill_width, pill_height) = self.live_pill_geometry();
        let pill = (
            pill_left,
            pill_top,
            pill_left + pill_width,
            pill_top + pill_height,
        );
        let edge = effective_edge(&self.settings);
        let axis = layout::axis_for_edge(edge);
        let scroll = self.live_scroll_metrics();
        let center = self.slot_centers(&scroll, false)[index] + slot.slide_x;
        if slot.is_exiting() || center < scroll.vp_left || center > scroll.vp_right {
            return None;
        }
        let icon_size = self.size_profile().icon;
        let (cross_start, cross_end) = axis.cross_span(pill);
        let cross_center = if axis == layout::DockAxis::Vertical {
            (cross_start + cross_end) * 0.5 + layout::bounce_direction(edge) * self.slot_lift(slot)
        } else {
            let (_, icon_bottom, _) =
                super::app_icon_vertical_metrics(pill_top, pill_height, icon_size);
            icon_bottom - self.slot_lift(slot) - icon_size * slot.scale * 0.5
        };
        let (left, top, right, bottom) = self.dock_screen_rect();
        let (local_x, local_y) = axis.point(center, cross_center);
        let x =
            left + ((local_x * self.dpi).round() + self.dcomp.root_x.get().unwrap_or(0.0)) as i32;
        let y =
            top + ((local_y * self.dpi).round() + self.dcomp.root_y.get().unwrap_or(0.0)) as i32;

        // The native window clips the DirectComposition tree, including on side docks.
        // A slot outside that clip cannot serve as the visible end of the animation.
        let monitor = self.genie_monitor();
        (left.max(monitor.left) <= x
            && x < right.min(monitor.right)
            && top.max(monitor.top) <= y
            && y < bottom.min(monitor.bottom))
        .then_some(((x, y), edge))
    }

    pub(super) fn cancel_genie(&mut self, finish_pending: bool) {
        if let Some(transition) = self.genie.take()
            && finish_pending
        {
            match transition.stage {
                Stage::Capturing { .. } => transition.window.minimize(),
                Stage::Restoring { foreground, .. }
                    if transition.window.live()
                        && transition.window.minimized()
                        && foreground == foreground_hwnd() =>
                {
                    super::tracker::activate_window(transition.window.hwnd);
                }
                _ => {}
            }
        }
    }

    pub(super) fn forget_genie_window(&mut self, hwnd: usize) {
        if self
            .genie
            .as_ref()
            .is_some_and(|transition| transition.window.hwnd == hwnd)
        {
            self.cancel_genie(false);
        }
        self.genie_cache.retain(|cached| cached.window.hwnd != hwnd);
    }

    fn take_cached_image(
        &mut self,
        window: Window,
        monitor: RECT,
        now: Instant,
    ) -> Option<CachedImage> {
        let index = self.genie_cache.iter().position(|cached| {
            cached.window == window && cached.monitor == monitor && cached.expires > now
        })?;
        Some(self.genie_cache.remove(index))
    }

    fn cache_image(&mut self, window: Window, monitor: RECT, image: Image, expires: Instant) {
        self.genie_cache.retain(|cached| cached.window != window);
        if self.genie_cache.len() >= SNAPSHOT_CACHE_MAX {
            self.genie_cache.remove(0);
        }
        self.genie_cache.push(CachedImage {
            window,
            monitor,
            image,
            expires,
        });
    }

    pub(super) fn activate_dock_windows(&mut self, index: usize, windows: &[(usize, u32)]) -> bool {
        if let [(hwnd, pid)] = windows
            && self.genie_enabled()
            && let Some((point, edge)) = self.genie_target(index)
        {
            let window = Window {
                hwnd: *hwnd,
                pid: *pid,
            };
            if window.live() && self.try_genie(window, point, edge) {
                return true;
            }
        }
        self.cancel_genie(false);
        let handled =
            super::tracker::activate_or_toggle_verified(windows, self.keyboard_target_hwnd);
        // Remember the app this click activated: the next click must see it as
        // active even while `GetForegroundWindow` briefly reports no window.
        self.note_external_foreground();
        handled
    }

    fn try_genie(&mut self, window: Window, point: (i32, i32), edge: DockEdge) -> bool {
        // Retry a failed or stuck GPU init on each attempt (throttled inside),
        // so a transient device loss cannot disable Genie until restart.
        update_renderer(&self.settings);
        let monitor = self.genie_monitor();
        let now = Instant::now();
        // While this window already has a healthy transition in flight, swallow
        // further clicks instead of tearing the overlay down and starting a new
        // capture. A stalled transition (VSync stopped, capture hung) must not
        // swallow clicks forever: past the timeout it is abandoned below.
        if let Some(transition) = &self.genie
            && transition.window == window
            && matches!(
                transition.stage,
                Stage::Capturing { .. } | Stage::Minimizing { .. } | Stage::Restoring { .. }
            )
            && now.duration_since(transition.started) < TRANSITION_TIMEOUT
        {
            return true;
        }
        self.genie.take();
        let stage = if window.minimized() {
            let Some(CachedImage { image, expires, .. }) =
                self.take_cached_image(window, monitor, now)
            else {
                opentaskbar_core::log::info("Genie: no cached snapshot for restore");
                return false;
            };
            if expires <= now
                || window.capture_excluded()
                || window.normal_position() != Some(image.normal_position)
            {
                return false;
            }
            let geometry = Geometry {
                rect: image.rect,
                point,
                edge,
            };
            let overlay = match Overlay::new(&image.gpu, geometry.surface()) {
                Ok(overlay) => overlay,
                Err(error) => {
                    log_error("preparing restore", &error);
                    return false;
                }
            };
            let foreground = foreground_hwnd();
            Stage::Restoring {
                image,
                overlay,
                geometry,
                start: Instant::now(),
                foreground,
            }
        } else {
            let Some(rect) = window.bounds().filter(|rect| {
                window.foreground()
                    && monitor.left <= rect.left
                    && monitor.top <= rect.top
                    && rect.right <= monitor.right
                    && rect.bottom <= monitor.bottom
            }) else {
                return false;
            };
            let geometry = Geometry { rect, point, edge };
            let deadline = now + PREPARE_LIMIT;
            let Some(result) = start_capture(window, rect, deadline) else {
                return false;
            };
            Stage::Capturing {
                result,
                geometry,
                deadline,
            }
        };
        self.genie = Some(Transition {
            window,
            monitor,
            stage,
            started: now,
        });
        // Drive frames from the dock's VSync producer (DwmFlush / monitor refresh
        // rate) instead of a fixed 10 ms timer.
        self.last_frame.get_or_insert(now);
        self.set_animating(true);
        true
    }

    pub(super) fn tick_genie(&mut self) {
        let Some(Transition {
            window,
            monitor,
            stage,
            started,
        }) = self.genie.take()
        else {
            return;
        };
        if !window.live() || self.genie_monitor() != monitor {
            return;
        }
        if !self.genie_enabled() {
            self.genie = Some(Transition {
                window,
                monitor,
                stage,
                started,
            });
            self.cancel_genie(!self.session_locked && !self.display_off);
            return;
        }
        let now = Instant::now();
        let was_capturing = matches!(stage, Stage::Capturing { .. });
        match step(window, stage, now) {
            Ok(Some(Stage::Cached { image, expires })) => {
                // Park the snapshot per window; the next restore of this window
                // can animate from it even if other apps were minimized since.
                self.cache_image(window, monitor, image, expires);
            }
            Ok(Some(stage)) => {
                if was_capturing && let Stage::Minimizing { image, .. } = &stage {
                    // Cache when the minimize starts, so restoring during the
                    // animation still finds a snapshot.
                    self.cache_image(window, monitor, image.clone(), now + SNAPSHOT_LIFETIME);
                }
                self.genie = Some(Transition {
                    window,
                    monitor,
                    stage,
                    started,
                });
            }
            Ok(None) => {}
            Err(error) => {
                log_error("rendering transition", &error);
                if matches!(
                    error.code(),
                    DXGI_ERROR_DEVICE_REMOVED
                        | DXGI_ERROR_DEVICE_RESET
                        | DXGI_ERROR_DEVICE_HUNG
                        | DXGI_ERROR_DRIVER_INTERNAL_ERROR
                ) {
                    // Cached snapshots belong to the lost device; drop them so a
                    // later restore does not keep failing on stale textures.
                    self.genie_cache.clear();
                    *RENDERER
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Renderer::Disabled;
                    update_renderer(&self.settings);
                }
            }
        }
    }
}

fn step(window: Window, stage: Stage, now: Instant) -> windows::core::Result<Option<Stage>> {
    match stage {
        Stage::Capturing {
            result,
            geometry,
            deadline,
        } => {
            if !window.foreground() || window.minimized() {
                return Ok(None);
            }
            if now >= deadline
                || window
                    .bounds()
                    .is_none_or(|bounds| !rects_close(bounds, geometry.rect))
                || window.capture_excluded()
            {
                opentaskbar_core::log::info("Genie: capture aborted (deadline or geometry moved)");
                window.minimize();
                return Ok(None);
            }
            match result.try_recv() {
                Ok(Ok(Some(image))) => {
                    let rect = geometry.rect;
                    // The shader samples normalised UVs, so a snapshot that is a
                    // pixel or two off the frame bounds is scaled instead of
                    // dropping the whole animation.
                    if window.normal_position() != Some(image.normal_position) {
                        window.minimize();
                        return Ok(None);
                    }
                    let first_frame =
                        Overlay::new(&image.gpu, geometry.surface()).and_then(|overlay| {
                            overlay
                                .draw_first(
                                    &image.gpu,
                                    &image.snapshot,
                                    rect,
                                    geometry.point,
                                    geometry.edge,
                                    0.0,
                                )
                                .map(|presented| presented.then_some(overlay))
                        });
                    let overlay = match first_frame {
                        Ok(Some(overlay)) => overlay,
                        Ok(None) => {
                            window.minimize();
                            return Ok(None);
                        }
                        Err(error) => {
                            window.minimize();
                            return Err(error);
                        }
                    };
                    if Instant::now() >= deadline {
                        window.minimize();
                        return Ok(None);
                    }
                    overlay.show();
                    window.minimize();
                    if !window.minimized() {
                        return Ok(None);
                    }
                    Ok(Some(Stage::Minimizing {
                        image,
                        overlay,
                        geometry,
                        start: Instant::now(),
                    }))
                }
                Err(TryRecvError::Empty) => Ok(Some(Stage::Capturing {
                    result,
                    geometry,
                    deadline,
                })),
                Ok(Err(error)) => {
                    window.minimize();
                    Err(error)
                }
                Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                    window.minimize();
                    Ok(None)
                }
            }
        }
        Stage::Minimizing {
            image,
            overlay,
            geometry,
            start,
        } => {
            if !window.minimized() {
                return Ok(None);
            }
            if now.duration_since(start) >= TRAVEL {
                return Ok(Some(Stage::Cached {
                    image,
                    expires: now + SNAPSHOT_LIFETIME,
                }));
            }
            let progress = ease_in_out((now - start).as_secs_f32() / TRAVEL.as_secs_f32());
            overlay.draw(
                &image.gpu,
                &image.snapshot,
                geometry.rect,
                geometry.point,
                geometry.edge,
                progress,
            )?;
            Ok(Some(Stage::Minimizing {
                image,
                overlay,
                geometry,
                start,
            }))
        }
        Stage::Cached { .. } => Ok(None),
        Stage::Restoring {
            image,
            overlay,
            geometry,
            start,
            foreground,
        } => {
            if !window.minimized() || foreground != foreground_hwnd() {
                return Ok(None);
            }
            let elapsed = now.duration_since(start);
            if elapsed >= TRAVEL {
                super::tracker::activate_window(window.hwnd);
                return Ok(None);
            }
            let progress = 1.0 - ease_in_out(elapsed.as_secs_f32() / TRAVEL.as_secs_f32());
            match overlay.draw(
                &image.gpu,
                &image.snapshot,
                geometry.rect,
                geometry.point,
                geometry.edge,
                progress,
            ) {
                Ok(presented) => {
                    if presented {
                        overlay.show();
                    }
                }
                Err(error) => {
                    super::tracker::activate_window(window.hwnd);
                    return Err(error);
                }
            }
            Ok(Some(Stage::Restoring {
                image,
                overlay,
                geometry,
                start,
                foreground,
            }))
        }
    }
}

fn log_error(operation: &str, error: &windows::core::Error) {
    opentaskbar_core::log::warn(format!("Genie: {operation} ({:#010x})", error.code().0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genie_surface_includes_the_neck_outside_the_source_bounds() {
        let rect = RECT {
            left: -400,
            top: 30,
            right: -200,
            bottom: 180,
        };
        let bottom = Geometry {
            rect,
            point: (-450, 220),
            edge: DockEdge::Bottom,
        }
        .surface();
        assert!(bottom.left < -450 && bottom.bottom > 220);
        let side = Geometry {
            rect,
            point: (-470, 195),
            edge: DockEdge::Left,
        }
        .surface();
        assert!(side.left <= -470 && side.bottom > 195 + 19);
    }
}

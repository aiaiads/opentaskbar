//! Pure placement math and the Win32 taskbar-alignment probe.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers

use std::mem::size_of;

use opentaskbar_core::placement::{
    PlacementRequest, PlacementResult, PopupAlignment, PopupSide, ScreenRect, place_popup,
};
use opentaskbar_core::settings::DockEdge;
use opentaskbar_core::wide;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

use super::model::{Anchor, FlyoutKind};

// ---- Pure geometry / protocol helpers ------------------------------------------

fn clamp(value: i32, min: i32, max: i32) -> i32 {
    value.clamp(min, max)
}

fn scale_px(dips: i32, dpi: u32) -> i32 {
    (f64::from(dips) * f64::from(dpi.max(1)) / 96.0).round() as i32
}

/// True when the reported window is the monitor-sized Windows 11 Start canvas
/// rather than a discrete Windows 10 popup.
#[must_use]
pub fn is_full_screen_canvas(flyout_width: i32, work_width: i32) -> bool {
    work_width > 0 && flyout_width >= work_width - 100
}

/// Vertical placement for a flyout beside a left/right dock: track the Start
/// button near the top/bottom and center it in the middle third so it never
/// clips outside the monitor's work area.
#[must_use]
pub fn side_flyout_y(anchor: Anchor, flyout_height: i32, work: Anchor, dpi: u32) -> i32 {
    let margin = scale_px(8, dpi);
    let min_y = work.top + margin;
    let max_y = max(min_y, work.bottom - flyout_height - margin);
    let work_height = work.height().max(1);
    let center = i32::midpoint(anchor.top, anchor.bottom);
    let relative = f64::from(center - work.top) / f64::from(work_height);
    let desired = if relative <= 0.33 {
        anchor.top
    } else if relative >= 0.67 {
        anchor.bottom - flyout_height
    } else {
        center - flyout_height / 2
    };
    clamp(desired, min_y, max_y)
}

fn side_flyout_alignment(anchor: Anchor, work: Anchor) -> PopupAlignment {
    let work_height = work.height().max(1);
    let center = i32::midpoint(anchor.top, anchor.bottom);
    let relative = f64::from(center - work.top) / f64::from(work_height);
    if relative <= 0.33 {
        PopupAlignment::Start
    } else if relative >= 0.67 {
        PopupAlignment::End
    } else {
        PopupAlignment::Center
    }
}

/// Geometry inputs shared by every native flyout placement path. Bundling them
/// keeps `place_dock_popup` within clippy's argument limit without weakening the
/// placement contract.
#[derive(Clone, Copy, Debug)]
struct DockPopupPlacement {
    anchor: Anchor,
    width: i32,
    height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
    gap_dips: i32,
    bottom_alignment: PopupAlignment,
    left_inset_dips: i32,
}

fn place_dock_popup(placement: DockPopupPlacement) -> PlacementResult {
    let DockPopupPlacement {
        anchor,
        width,
        height,
        work,
        edge,
        dpi,
        gap_dips,
        bottom_alignment,
        left_inset_dips,
    } = placement;
    let margin = scale_px(8, dpi);
    let gap = scale_px(
        if edge == DockEdge::Bottom {
            gap_dips
        } else {
            12
        },
        dpi,
    );
    let mut work_area = ScreenRect {
        left: work.left,
        top: work.top,
        right: work.right,
        bottom: work.bottom,
    };
    if edge == DockEdge::Bottom && left_inset_dips > 0 {
        work_area.left = work_area
            .left
            .saturating_add(scale_px(left_inset_dips, dpi));
    }
    let alignment = match edge {
        DockEdge::Bottom => bottom_alignment,
        DockEdge::Left | DockEdge::Right => side_flyout_alignment(anchor, work),
    };
    place_popup(PlacementRequest {
        anchor: ScreenRect {
            left: anchor.left,
            top: anchor.top,
            right: anchor.right,
            bottom: anchor.bottom,
        },
        work_area,
        popup_width: width,
        popup_height: height,
        preferred_side: PopupSide::outward_from(edge),
        alignment,
        gap,
        margin,
        flip_when_needed: false,
    })
}
pub(crate) fn visible_panel_target(
    anchor: Anchor,
    width: i32,
    height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
    left_aligned: bool,
) -> (i32, i32) {
    let placement_anchor = if edge == DockEdge::Bottom && !left_aligned {
        Anchor {
            left: work.left,
            right: work.right,
            ..anchor
        }
    } else {
        anchor
    };
    let alignment = match edge {
        DockEdge::Bottom if left_aligned => PopupAlignment::Start,
        DockEdge::Bottom => PopupAlignment::Center,
        DockEdge::Left | DockEdge::Right => side_flyout_alignment(anchor, work),
    };
    let visible = place_popup(PlacementRequest {
        anchor: ScreenRect {
            left: placement_anchor.left,
            top: placement_anchor.top,
            right: placement_anchor.right,
            bottom: placement_anchor.bottom,
        },
        work_area: ScreenRect {
            left: work.left,
            top: work.top,
            right: work.right,
            bottom: work.bottom,
        },
        popup_width: width,
        popup_height: height,
        preferred_side: PopupSide::outward_from(edge),
        alignment,
        gap: scale_px(12, dpi),
        margin: scale_px(8, dpi),
        flip_when_needed: false,
    });
    (visible.rect.left, visible.rect.top)
}
/// Host-window origin that puts the flyout above/beside the dock Start button.
///
/// `work` is the monitor work area containing the anchor, in physical pixels;
/// `flyout_width`/`flyout_height` come from `GetWindowRect`. DPI-scaled 8 px
/// margins and 12 px gaps match the other dock flyouts. For the Windows 11
/// full-screen canvas the result compensates for the flyout's local offset
/// inside the canvas so the *visible panel*, not the canvas, lands on the
/// anchor.
#[must_use]
pub fn compute_target(
    anchor: Anchor,
    flyout_width: i32,
    flyout_height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
) -> (i32, i32) {
    compute_target_with_alignment(
        anchor,
        flyout_width,
        flyout_height,
        work,
        edge,
        dpi,
        taskbar_left_aligned(),
    )
}
/// Horizontal offset of the visible panel inside the Windows 11 monitor-sized
/// XAML canvas. Centered by default; `TaskbarAl = 0` (left-aligned taskbar)
/// places the panel one gap from the canvas edge instead.
#[must_use]
pub fn canvas_local_x(work_width: i32, panel_width: i32, gap: i32, left_aligned: bool) -> i32 {
    if left_aligned {
        gap
    } else {
        (work_width - panel_width) / 2
    }
}
pub(crate) fn compute_target_with_alignment(
    anchor: Anchor,
    flyout_width: i32,
    flyout_height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
    left_aligned: bool,
) -> (i32, i32) {
    let gap = scale_px(12, dpi);
    let canvas = is_full_screen_canvas(flyout_width, work.width());
    // A centered Windows taskbar places Start over the monitor's centered
    // taskbar group. With left alignment, keep the menu on the actual Start
    // button anchor instead.
    let placement_anchor = if canvas && edge == DockEdge::Bottom && !left_aligned {
        Anchor {
            left: work.left,
            right: work.right,
            ..anchor
        }
    } else {
        anchor
    };
    let bottom_alignment = if canvas && left_aligned {
        PopupAlignment::Start
    } else {
        PopupAlignment::Center
    };

    if canvas {
        // UIA measurement is not available in the shell crate, so use the same
        // nominal flyout size as the reference parity implementation and subtract its
        // local offset inside the canvas.
        let panel_w = scale_px(642, dpi);
        let panel_h = scale_px(724, dpi);
        let local_x = canvas_local_x(work.width(), panel_w, gap, left_aligned);
        let local_y = work.height() - panel_h - gap;
        let visible = place_dock_popup(DockPopupPlacement {
            anchor: placement_anchor,
            width: panel_w,
            height: panel_h,
            work,
            edge,
            dpi,
            gap_dips: 12,
            bottom_alignment,
            left_inset_dips: if edge == DockEdge::Bottom {
                (720 - 642) / 2
            } else {
                0
            },
        });
        return (visible.rect.left - local_x, visible.rect.top - local_y);
    }
    let visible = place_dock_popup(DockPopupPlacement {
        anchor: placement_anchor,
        width: flyout_width,
        height: flyout_height,
        work,
        edge,
        dpi,
        gap_dips: 12,
        bottom_alignment,
        left_inset_dips: 0,
    });
    let y = if edge == DockEdge::Bottom {
        visible.rect.top
    } else {
        side_flyout_y(anchor, flyout_height, work, dpi)
    };
    (visible.rect.left, y)
}
fn max(a: i32, b: i32) -> i32 {
    a.max(b)
}
/// `ComputeSearchPosition` parity. Search uses the margin (not the larger
/// flyout gap) for its bottom-edge vertical offset and tracks the button's
/// horizontal position on a bottom dock.
#[must_use]
pub fn compute_search_target(
    anchor: Anchor,
    flyout_width: i32,
    flyout_height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
) -> (i32, i32) {
    let margin = scale_px(8, dpi);
    let placement_anchor = if edge == DockEdge::Bottom {
        Anchor {
            left: anchor.left - margin,
            right: anchor.right - margin,
            ..anchor
        }
    } else {
        anchor
    };
    let visible = place_dock_popup(DockPopupPlacement {
        anchor: placement_anchor,
        width: flyout_width,
        height: flyout_height,
        work,
        edge,
        dpi,
        gap_dips: 8,
        bottom_alignment: PopupAlignment::Start,
        left_inset_dips: 0,
    });
    let y = if edge == DockEdge::Bottom {
        visible.rect.top
    } else {
        side_flyout_y(anchor, flyout_height, work, dpi)
    };
    (visible.rect.left, y)
}
/// `RepositionControlCenterAsync` parity: the panel is centered on the
/// anchor for a bottom dock, or centered vertically beside a side dock.
#[must_use]
pub fn compute_control_center_target(
    anchor: Anchor,
    flyout_width: i32,
    flyout_height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
) -> (i32, i32) {
    let visible = place_dock_popup(DockPopupPlacement {
        anchor,
        width: flyout_width,
        height: flyout_height,
        work,
        edge,
        dpi,
        gap_dips: 12,
        bottom_alignment: PopupAlignment::Center,
        left_inset_dips: 0,
    });
    (visible.rect.left, visible.rect.top)
}
/// Geometry for a specific flyout kind. Start keeps the full-screen canvas
/// compensation; Search and Control Center use their own reference parity formulas.
#[must_use]
pub fn compute_flyout_target(
    kind: FlyoutKind,
    anchor: Anchor,
    width: i32,
    height: i32,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
) -> (i32, i32) {
    match kind {
        FlyoutKind::Start => compute_target(anchor, width, height, work, edge, dpi),
        FlyoutKind::Search => compute_search_target(anchor, width, height, work, edge, dpi),
        FlyoutKind::ControlCenter => {
            compute_control_center_target(anchor, width, height, work, edge, dpi)
        }
    }
}
/// Reads the Windows 11 taskbar alignment setting (`TaskbarAl` under
/// `HKCU\...\Explorer\Advanced`); `0` means left-aligned. Missing or malformed
/// values fall back to the centered default.
pub(crate) fn taskbar_left_aligned() -> bool {
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
    let name = wide("TaskbarAl");
    // SAFETY: fixed null-terminated registry paths and a correctly sized DWORD
    // buffer; the key handle is closed on every path.
    unsafe {
        let mut key = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return false;
        }
        let mut value = 0u32;
        let mut kind = 0u32;
        let mut size = size_of::<u32>() as u32;
        let read = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::from_mut(&mut value).cast(),
            &mut size,
        ) == 0
            && size >= size_of::<u32>() as u32;
        RegCloseKey(key);
        read && value == 0
    }
}
/// Pure part of HWND validation; the Win32 part is [`is_valid_hwnd`].
#[must_use]
pub fn hwnd_is_usable(hwnd: usize, is_window: bool, visible: bool, cloaked: bool) -> bool {
    hwnd != 0 && is_window && visible && !cloaked
}

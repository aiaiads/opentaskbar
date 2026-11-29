use crate::ui::menu::*;

/// Computes the popup menu top-left screen coordinates in physical pixels.
///
/// When `anchor` carries an explicit [`MenuEdge`], the popup is placed outside
/// `anchor.visible_rect` by `DOCK_POPUP_GAP_DIPS * dpi` (never using raw HWND
/// headroom) and aligned to the cursor along the perpendicular axis with smart
/// edge flipping. When `anchor` is `None` (or `edge` is `None`), the popup opens
/// directly at `cursor`, flipping left/up if needed and clamping safely within
/// the monitor work area.
pub fn compute_popup_origin(
    cursor: POINT,
    menu_w: i32,
    menu_h: i32,
    work: ScreenRect,
    dpi: f32,
    anchor: Option<MenuAnchor>,
) -> (i32, i32) {
    let dpi = dpi.max(0.5);
    let margin = (8.0 * dpi).round() as i32;
    let gap = (DOCK_POPUP_GAP_DIPS * dpi).round() as i32;
    let (anchor_rect, preferred_side, alignment, flip_when_needed) = if let Some(MenuAnchor {
        visible_rect,
        edge: Some(edge),
    }) = anchor
    {
        let side = match edge {
            MenuEdge::Bottom => PopupSide::Above,
            MenuEdge::Top => PopupSide::Below,
            MenuEdge::Left => PopupSide::Right,
            MenuEdge::Right => PopupSide::Left,
        };
        let alignment = match edge {
            MenuEdge::Bottom | MenuEdge::Top
                if cursor.x.saturating_add(menu_w) > work.right - margin =>
            {
                PopupAlignment::Before(cursor.x)
            }
            MenuEdge::Bottom | MenuEdge::Top => PopupAlignment::At(cursor.x),
            MenuEdge::Left | MenuEdge::Right
                if cursor.y.saturating_add(menu_h) > work.bottom - margin =>
            {
                PopupAlignment::Before(cursor.y)
            }
            MenuEdge::Left | MenuEdge::Right => PopupAlignment::At(cursor.y),
        };
        (
            ScreenRect {
                left: visible_rect.left,
                top: visible_rect.top,
                right: visible_rect.right,
                bottom: visible_rect.bottom,
            },
            side,
            alignment,
            true,
        )
    } else {
        let side = if cursor.y.saturating_add(menu_h) <= work.bottom - margin {
            PopupSide::Below
        } else {
            PopupSide::Above
        };
        let alignment = if cursor.x.saturating_add(menu_w) <= work.right - margin {
            PopupAlignment::Start
        } else {
            PopupAlignment::End
        };
        (
            ScreenRect {
                left: cursor.x,
                top: cursor.y,
                right: cursor.x,
                bottom: cursor.y,
            },
            side,
            alignment,
            false,
        )
    };
    let result = place_popup(PlacementRequest {
        anchor: anchor_rect,
        work_area: work,
        popup_width: menu_w,
        popup_height: menu_h,
        preferred_side,
        alignment,
        gap: if flip_when_needed { gap } else { 0 },
        margin,
        flip_when_needed,
    });
    (result.rect.left, result.rect.top)
}

/// Shared pixel-snapped menu metrics used by both `measure_entries` (hit-testing)
/// and `draw_menu_entries_rt` (rendering) so rows align 1:1 at 125%/150%/200% DPI.
pub fn snapped_metrics_px(dpi: f32) -> (i32, i32, i32, i32) {
    let dpi = dpi.max(0.5);
    let pad_x = (PAD_X_DIPS * dpi).round() as i32;
    let pad_y = (PAD_Y_DIPS * dpi).round() as i32;
    let row_h = (fonts::scaled_size(ROW_H_DIPS) * dpi).round() as i32;
    let sep_h = (SEP_H_DIPS * dpi).round() as i32;
    (pad_x, pad_y, row_h, sep_h)
}

pub fn measure_entries(
    entries: &[MenuEntry],
    width_dips: f32,
    dpi: f32,
) -> (i32, i32, Vec<Option<RECT>>) {
    let dpi = dpi.max(0.5);
    let (pad_x, pad_y, row_h, sep_h) = snapped_metrics_px(dpi);
    let menu_w = (width_dips * dpi).round() as i32;

    let mut y_cursor = pad_y;
    let mut row_rects = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => {
                row_rects.push(Some(RECT {
                    left: pad_x,
                    top: y_cursor,
                    right: menu_w - pad_x,
                    bottom: y_cursor + row_h,
                }));
                y_cursor += row_h;
            }
            MenuEntry::Separator => {
                row_rects.push(None);
                y_cursor += sep_h;
            }
        }
    }
    let menu_h = y_cursor + pad_y;
    (menu_w, menu_h, row_rects)
}

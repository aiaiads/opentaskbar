// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::unwrap_used)]
#![allow(
    clippy::cloned_instead_of_copied,
    clippy::redundant_closure_for_method_calls
)]
use crate::ui::settings::*;

/// Font-independent vector caption glyphs so Windows 10 / LTSC installs without
/// `Segoe Fluent Icons` or `Segoe MDL2 Assets` never render tofu (`▯`) boxes.
fn caption_minimize_icon(color: u32) -> impl IntoElement {
    div().w(px(10.0)).h(px(1.0)).bg(rgba(color))
}

fn caption_maximize_icon(color: u32) -> impl IntoElement {
    div()
        .w(px(9.0))
        .h(px(9.0))
        .border_1()
        .border_color(rgba(color))
}

fn caption_close_icon(color: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let left = bounds.origin.x;
            let top = bounds.origin.y;
            let right = left + bounds.size.width;
            let bottom = top + bounds.size.height;

            let mut slash = gpui::PathBuilder::stroke(px(1.2));
            slash.move_to(gpui::point(left, top));
            slash.line_to(gpui::point(right, bottom));
            if let Ok(path) = slash.build() {
                window.paint_path(path, rgba(color));
            }

            let mut backslash = gpui::PathBuilder::stroke(px(1.2));
            backslash.move_to(gpui::point(right, top));
            backslash.line_to(gpui::point(left, bottom));
            if let Ok(path) = backslash.build() {
                window.paint_path(path, rgba(color));
            }
        },
    )
    .w(px(9.0))
    .h(px(9.0))
}

#[derive(Clone, Copy, PartialEq)]
struct ScrollbarGeometry {
    track_h: f32,
    thumb_h: f32,
    max_offset: f32,
}

impl ScrollbarGeometry {
    const INSET: f32 = 8.0;

    fn new(viewport_h: f32, max_offset: f32) -> Option<Self> {
        if max_offset <= 2.0 || viewport_h <= 40.0 {
            return None;
        }
        let track_h = viewport_h - 2.0 * Self::INSET;
        let thumb_h = (viewport_h / (viewport_h + max_offset) * track_h)
            .clamp(28.0_f32.min(track_h), track_h);
        (track_h > thumb_h).then_some(Self {
            track_h,
            thumb_h,
            max_offset,
        })
    }

    fn from_handle(handle: &ScrollHandle) -> Option<Self> {
        Self::new(
            handle.bounds().size.height.into(),
            handle.max_offset().height.into(),
        )
    }

    fn thumb_top(self, offset: f32) -> f32 {
        Self::INSET + (offset / self.max_offset).clamp(0.0, 1.0) * (self.track_h - self.thumb_h)
    }

    fn drag_offset(self, start_offset: f32, delta_y: f32) -> f32 {
        let travel = self.track_h - self.thumb_h;
        if travel <= 0.0 {
            return start_offset.clamp(0.0, self.max_offset);
        }
        (start_offset + delta_y / travel * self.max_offset).clamp(0.0, self.max_offset)
    }

    fn click_offset(self, viewport_y: f32) -> f32 {
        self.drag_offset(0.0, viewport_y - Self::INSET - self.thumb_h / 2.0)
    }
}

impl EntityInputHandler for SettingsView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.focused_text_field(window);
        let (buf, _) = self.text_field_ref(field);
        let len = buf.encode_utf16().count();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        if start != range.start || end != range.end {
            *adjusted_range = Some(start..end);
        }
        let from = Self::byte_index_for_utf16(buf, start);
        let to = Self::byte_index_for_utf16(buf, end);
        Some(buf[from..to].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.focused_text_field(window);
        let (_, range) = self.text_field_ref(field);
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.focused_text_field(window);
        let range = range.unwrap_or_else(|| self.text_field_ref(field).1);
        self.replace_text_field_range(field, range, text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.focused_text_field(window);
        let range = range.unwrap_or_else(|| self.text_field_ref(field).1);
        self.replace_text_field_range(field, range, new_text);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _element_bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl gpui::Render for SettingsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().h_full()
    }
}

impl SettingsView {
    fn set_scrollbar_offset(&self, offset: f32) {
        self.scroll_handle
            .set_offset(gpui::point(px(0.0), px(-offset)));
    }

    fn end_scrollbar_drag(
        &mut self,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar_drag.take().is_some() {
            cx.notify();
        }
    }
}

//! Text selection in the read-only code pane.

use std::ops::Range;

use dear_imgui_rs::{Key, MouseButton, MouseCursor, StyleColor, sys};

use super::{CodeStyle, Env, FILE_TEXT_X, LineRef, Row};
use crate::ui::draw::text_range;
use crate::ui::{Cx, DrawList, Vec2, raw, vec2};

// Logical source lines stay the same when a row wraps or scrolls out of view.
type LineKey = (usize, usize);

fn key(line: LineRef<'_>) -> LineKey {
    line.index.map_or((usize::MAX, 0), |i| (line.hunk, i))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    line: LineKey,
    byte: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) right: bool,
    anchor: Point,
    head: Point,
}

impl Selection {
    /// The bytes selected on this line and whether its following newline is selected.
    fn span(self, line: LineRef<'_>) -> Option<(Range<usize>, bool)> {
        let start = self.anchor.min(self.head);
        let end = self.anchor.max(self.head);
        let id = key(line);
        if start == end || !(start.line..=end.line).contains(&id) {
            return None;
        }
        let from = if id == start.line { start.byte } else { 0 };
        let to = if id == end.line {
            end.byte
        } else {
            line.line.text.len()
        };
        Some((from..to, id < end.line))
    }

    fn text(self, rows: &[Row<'_>]) -> String {
        let mut result = String::new();
        for line in rows
            .iter()
            .filter(|row| row.segment == 0)
            .filter_map(|row| row.side(self.right))
        {
            if let Some((bytes, newline)) = self.span(line) {
                result.push_str(&line.line.text[bytes]);
                if newline {
                    result.push('\n');
                }
            }
        }
        result
    }

    pub(super) fn highlight(
        self,
        cx: &Cx<'_>,
        env: &Env<'_>,
        draw: DrawList<'_>,
        pos: Vec2,
        line: LineRef<'_>,
    ) {
        let Some((bytes, newline)) = self.span(line) else {
            return;
        };
        let width = |text| cx.text_size(env.code.font, env.code.size, text).x;
        let text = &line.line.text;
        let x0 = pos.x + width(&text[..bytes.start]);
        let x1 = pos.x + width(&text[..bytes.end]) + if newline { width(" ") } else { 0.0 };
        draw.add_rect_filled(
            vec2(x0, pos.y),
            vec2(x1, pos.y + env.line_h),
            cx.style_color(StyleColor::TextSelectedBg),
            0.0,
        );
    }
}

/// The nearest UTF-8 character boundary, using the same glyph advances and tab size as the renderer.
fn byte_at(cx: &Cx<'_>, code: &CodeStyle, text: &str, x: f32) -> usize {
    if x <= 0.0 || text.is_empty() {
        return 0;
    }
    let (begin, end) = text_range(text);
    let mut remaining = begin;
    // SAFETY: the live font measures the supplied slice and returns a character boundary within it.
    let width = unsafe {
        sys::ImFont_CalcTextSizeA(
            code.font.raw(),
            cx.font_px(code.font, code.size),
            x,
            0.0,
            begin,
            end,
            &mut remaining,
        )
        .x
    };
    let byte = remaining as usize - begin as usize;
    let Some(c) = text[byte..].chars().next() else {
        return byte;
    };
    let next = byte + c.len_utf8();
    let advance = cx.text_size(code.font, code.size, &text[byte..next]).x;
    if x - width >= advance * 0.5 {
        next
    } else {
        byte
    }
}

#[derive(Default)]
pub(super) struct TextSelection {
    pub(super) range: Option<Selection>,
    dragging: bool,
}

impl TextSelection {
    pub(super) fn update(
        &mut self,
        cx: &mut Cx<'_>,
        env: &Env<'_>,
        rows: &[Row<'_>],
        split_half: Option<f32>,
    ) {
        let ui = cx.ui;
        let mouse = cx.mouse_pos();
        let clip = cx.window_draw_list().clip_rect();
        let right = if self.dragging {
            self.range.is_some_and(|s| s.right)
        } else {
            split_half.is_some_and(|half| mouse.x >= env.base_x + half)
        };
        let x = match split_half {
            Some(half) => env.base_x + cx.px(FILE_TEXT_X) + if right { half } else { 0.0 },
            None => env.base_x + cx.px(env.text_offset),
        };
        let y = (mouse.y - cx.cursor().y) / env.line_h;
        let i = (y.floor() as usize).min(rows.len().saturating_sub(1));
        let row = rows.get(i);
        let line = row.and_then(|row| row.side(right));
        let over_text = env.window_hovered
            && clip.contains(mouse)
            && mouse.x >= x
            && y >= 0.0
            && y < rows.len() as f32
            && line.is_some();
        let id = cx.id("##code_text_selection");
        if (over_text || self.dragging) && cx.item_add(clip, id) {
            let button = cx.button_behavior(clip, id);
            if button.hovered || button.held {
                ui.set_mouse_cursor(Some(MouseCursor::TextInput));
            }
            if (button.held || self.dragging && ui.is_mouse_released(MouseButton::Left))
                && let (Some(row), Some(line)) = (row, line)
            {
                let mut offset = (mouse.x - x).max(0.0);
                if env.word_wrap {
                    offset = offset.min(env.wrap_w) + row.segment as f32 * env.wrap_w;
                } else if let Some(half) = split_half {
                    offset = offset.min((half - cx.px(FILE_TEXT_X)).max(0.0));
                }
                let at = Point {
                    line: key(line),
                    byte: byte_at(cx, &env.code, &line.line.text, offset),
                };
                if ui.is_item_activated() {
                    self.range = Some(Selection {
                        anchor: at,
                        head: at,
                        right,
                    });
                } else if let Some(selection) = &mut self.range {
                    selection.head = at;
                }
            }
            self.dragging = button.held;
            if self.dragging {
                let delta = mouse - mouse.max(clip.min).min(clip.max);
                let y = (ui.scroll_y() + delta.y).clamp(0.0, ui.scroll_max_y());
                if y != ui.scroll_y() {
                    ui.set_scroll_y(y);
                    cx.keep_animating();
                }
                let x = (ui.scroll_x() + delta.x).clamp(0.0, ui.scroll_max_x());
                if !env.word_wrap && split_half.is_none() && x != ui.scroll_x() {
                    ui.set_scroll_x(x);
                    cx.keep_animating();
                }
            }
        } else {
            self.dragging = false;
        }
        if ui.is_window_focused()
            && ui.io().key_ctrl()
            && ui.is_key_pressed(Key::C)
            && let Some(s) = self.range.filter(|s| s.anchor != s.head)
        {
            raw::set_clipboard_text(ui, &s.text(rows));
        }
    }
}

//! A stopped Git rebase shares the WIP file lists but owns its message and actions.
use imgit_app::{RepoState, repo_state::RebaseProgress};
use imgit_git::{RefType, repository::short_sha};

use super::controls::{css_text, css_text_in};
use crate::app::application::Application;
use crate::ui::{Cx, Vec2, vec2};

pub(super) fn rebase_header(
    cx: &mut Cx<'_>,
    state: &RepoState,
    progress: &RebaseProgress,
    origin: Vec2,
    width: f32,
) {
    let p = cx.palette;
    let draw = cx.window_draw_list();
    let font = cx.fonts.regular;
    let mid = origin.x + width / 2.0;
    let title = if !state.status.conflicted.is_empty() || progress.message.contains("# Conflicts:")
    {
        "Rebase conflicts detected"
    } else {
        "Rebase in progress"
    };
    let x = mid - (cx.text_size(font, 12.0, title).x + cx.px(21.0)) / 2.0;
    cx.draw_fa_icon(
        draw,
        "fas:exclamation-triangle",
        vec2(x + cx.px(8.0), origin.y + cx.px(18.0)),
        cx.px(14.0),
        p.orange,
    );
    css_text(
        cx,
        draw,
        12.0,
        vec2(x + cx.px(21.0), origin.y + cx.px(9.5)),
        p.text_selected,
        title,
    );
    draw.add_rect_filled(
        origin + vec2(0.0, cx.px(35.0)),
        origin + vec2(width, cx.px(36.0)),
        p.section_border,
        0.0,
    );

    let onto = state
        .history
        .refs
        .iter()
        .filter(|r| {
            r.target == progress.onto
                && matches!(r.ref_type, RefType::LocalBranch | RefType::RemoteBranch)
        })
        .min_by_key(|r| r.ref_type != RefType::LocalBranch)
        .map_or_else(
            || {
                if progress.onto.is_empty() {
                    "?"
                } else {
                    short_sha(&progress.onto)
                }
            },
            |r| r.name.as_str(),
        );
    let measure = |text| cx.text_size(font, 12.0, text).x;
    let fixed = measure("Rebasing") + measure("onto") + cx.px(35.0);
    let room = (width - fixed - cx.px(12.0)).max(0.0);
    let branch_w = measure(&progress.branch).min(room - measure(onto).min(room / 2.0));
    let onto_w = measure(onto).min(room - branch_w);
    let mut pos = vec2(
        mid - (fixed + branch_w + onto_w) / 2.0,
        origin.y + cx.px(50.0),
    );
    for (word, label, w, color) in [
        ("Rebasing", progress.branch.as_str(), branch_w, p.accent),
        ("onto", onto, onto_w, p.graph_color(1)),
    ] {
        css_text(cx, draw, 12.0, pos, p.text_normal, word);
        pos.x += measure(word) + cx.px(5.0);
        draw.add_rect_filled(
            pos,
            pos + vec2(w + cx.px(10.0), cx.px(17.0)),
            color.mix(p.app_bg0, 0.45),
            cx.px(2.0),
        );
        cx.draw_text_ellipsis(
            draw,
            font,
            12.0,
            pos + vec2(cx.px(5.0), cx.px(1.0)),
            w,
            p.text_selected,
            label,
        );
        pos.x += w + cx.px(15.0);
    }
}

pub(super) fn draw_rebase_footer(
    cx: &mut Cx<'_>,
    app: &mut Application,
    state: &mut RepoState,
    origin: Vec2,
    size: Vec2,
) {
    let Some(progress) = &state.rebase_progress else {
        return;
    };
    let ui = cx.ui;
    let p = cx.palette;
    let draw = cx.window_draw_list();
    let left = origin.x + cx.px(11.0);
    let width = size.x - cx.px(22.0);
    let bottom = origin.y + size.y;
    let top = origin.y + cx.px(9.0);
    let label = progress.step.map_or_else(
        || "Rebasing commit".to_owned(),
        |(n, total)| format!("Rebasing commit {n} out of {total}"),
    );
    let end = bottom - cx.px(60.0);
    draw.add_rect_filled(
        vec2(left, top),
        vec2(left + width, end),
        p.input_bg,
        cx.px(2.0),
    );
    draw.add_rect(
        vec2(left, top),
        vec2(left + width, end),
        p.section_border,
        cx.px(2.0),
        1.0,
    );
    css_text(
        cx,
        draw,
        14.0,
        vec2(left + cx.px(10.0), top + cx.px(6.0)),
        p.text_normal,
        &label,
    );
    let height = end - top - cx.px(36.0);
    if height > cx.px(14.0) {
        cx.set_cursor(vec2(left + cx.px(10.0), top + cx.px(30.0)));
        ui.child_window("##rebase_message")
            .size([width - cx.px(20.0), height])
            .build(ui, || {
                let _font = cx.push_font(cx.fonts.regular, 14.0);
                let _text = ui.push_style_color(dear_imgui_rs::StyleColor::Text, p.text_normal);
                ui.text_wrapped(&progress.message);
            });
    }

    let primary = if state.status.conflicted.is_empty() {
        ("Continue Rebase", "--continue")
    } else {
        ("Skip Commit", "--skip")
    };
    let w = (width - cx.px(5.0)) / 2.0;
    for ((label, flag), x, tone) in [
        (primary, left, p.green),
        (("Abort Rebase", "--abort"), left + w + cx.px(5.0), p.red),
    ] {
        let min = vec2(x, bottom - cx.px(50.0));
        let max = min + vec2(w, cx.px(40.0));
        cx.set_cursor(min);
        let clicked = ui.invisible_button(label, max - min);
        let hovered = ui.is_item_hovered();
        let enabled = state.async_op.is_none();
        let alpha = if enabled { 1.0 } else { 0.5 };
        draw.add_rect_filled(
            min,
            max,
            tone.with_alpha(if hovered && enabled { 0.3 } else { 0.2 } * alpha),
            cx.px(2.0),
        );
        draw.add_rect(min, max, tone.with_alpha(alpha), cx.px(2.0), 1.0);
        let offset = (w - cx.text_size(cx.fonts.semibold, 12.0, label).x) / 2.0;
        css_text_in(
            cx,
            draw,
            cx.fonts.semibold,
            12.0,
            min + vec2(offset, cx.px(11.42)),
            p.text_normal,
            label,
        );
        if clicked && enabled {
            // Accept the prepared message without blocking the background job in an editor.
            app.run_git_cli(state, label, ["-c", "core.editor=:", "rebase", flag]);
        }
    }
}

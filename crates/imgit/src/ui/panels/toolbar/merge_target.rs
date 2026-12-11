//! The merge-target indicator next to the branch breadcrumb.

use imgit_app::{RepoState, connections::parse_remote_url};
use imgit_git::{MergePreview, Ref, RefType};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

use crate::app::{application::Application, toasts::ToastKind};
use crate::ui::{Cx, Vec2, raw, vec2};

fn github_repo(url: &str) -> Option<(&str, &str)> {
    let endpoint = parse_remote_url(url)?;
    if !matches!(endpoint.host.as_str(), "github.com" | "ssh.github.com") {
        return None;
    }
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    }
    .trim_matches('/');
    let (owner, repo) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let valid = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    };
    (valid(owner) && valid(repo)).then_some((owner, repo))
}

fn published<'a>(state: &'a RepoState, branch: &'a Ref) -> Option<(&'a str, &'a str, &'a str)> {
    let tracking = if branch.ref_type == RefType::RemoteBranch {
        branch
    } else {
        let upstream = branch.upstream.as_ref()?;
        state
            .history
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::RemoteBranch && r.name == *upstream)?
    };
    let remote = state
        .history
        .remotes
        .iter()
        .find(|r| r.name == tracking.remote)?;
    let (owner, repo) = github_repo(&remote.url)?;
    Some((
        owner,
        repo,
        tracking
            .name
            .strip_prefix(&tracking.remote)?
            .strip_prefix('/')?,
    ))
}

fn pull_request_link(state: &RepoState) -> Option<(&'static str, String)> {
    let target = state.find_ref(state.merge_target.reference.as_deref()?)?;
    let (owner, repo, base) = published(state, target)?;
    let root = format!("https://github.com/{owner}/{repo}");
    if let Some((source_owner, source_repo, head)) =
        state.head_ref().and_then(|r| published(state, r))
    {
        let same_repo =
            owner.eq_ignore_ascii_case(source_owner) && repo.eq_ignore_ascii_case(source_repo);
        if same_repo && head != base || !owner.eq_ignore_ascii_case(source_owner) {
            let base = utf8_percent_encode(base, NON_ALPHANUMERIC);
            let head = utf8_percent_encode(head, NON_ALPHANUMERIC);
            let fork = if same_repo {
                String::new()
            } else {
                format!("{source_owner}:")
            };
            return Some((
                "Open a pull request on GitHub",
                format!("{root}/compare/{base}...{fork}{head}?expand=1"),
            ));
        }
    }
    Some(("Open pull requests on GitHub", format!("{root}/pulls")))
}

/// Lay out the explanatory sentence with the two branch names highlighted as in the graph.
fn branch_summary(cx: &mut Cx<'_>, width: f32, branch: &str, target: &str, conflict: bool) {
    let origin: Vec2 = cx.ui.window_pos().into();
    let draw = cx.window_draw_list();
    let font = cx.fonts.semibold;
    let mut x = cx.px(20.0);
    let mut y = cx.px(52.0);
    let available = cx.px(width - 40.0);
    let parts = [
        ("Your current branch", false),
        (branch, true),
        (
            if conflict {
                "has conflicts with its target branch"
            } else {
                "can merge cleanly with its target branch"
            },
            false,
        ),
        (target, true),
    ];
    for (text, badge) in parts {
        let mut word = |s: &str| {
            let padding = if badge { cx.px(3.0) } else { 0.0 };
            let w = (cx.text_size(font, 12.0, s).x + 2.0 * padding).min(available);
            if x + w > cx.px(width - 20.0) {
                x = cx.px(20.0);
                y += cx.px(19.0);
            }
            let pos = origin + vec2(x, y);
            if badge {
                draw.add_rect_filled(
                    pos,
                    pos + vec2(w, cx.px(17.0)),
                    cx.palette.blue.with_alpha(0.55),
                    cx.px(2.0),
                );
            }
            cx.draw_text_ellipsis(
                draw,
                font,
                12.0,
                pos + vec2(padding, 0.0),
                w - 2.0 * padding + 1.0,
                cx.palette.text_selected,
                s,
            );
            x += w + cx.text_size(font, 12.0, " ").x;
        };
        if badge {
            word(text)
        } else {
            text.split_whitespace().for_each(word)
        }
    }
    cx.popover_padding(y / cx.scale + 30.0);
}

pub(super) fn draw(
    cx: &mut Cx<'_>,
    app: &mut Application,
    state: &mut RepoState,
    height: f32,
    dropdown_y: f32,
) {
    const MENU: &str = "##merge_target_menu";
    let ui = cx.ui;
    if state.merge_target.poll() {
        cx.keep_animating();
    }
    let preview = state.merge_target.result.as_ref();
    let target = state.merge_target.reference.as_deref().map(|name| {
        name.strip_prefix("refs/heads/")
            .or_else(|| name.strip_prefix("refs/remotes/"))
            .unwrap_or(name)
    });
    let conflict = matches!(preview, Some(Ok(MergePreview::Conflicts(_))));
    let (heading, icon, tone) = match preview {
        Some(Ok(MergePreview::UpToDate)) => (
            "Up to Date with Merge Target",
            "fas:check-circle",
            cx.palette.green,
        ),
        Some(Ok(MergePreview::Clean)) => {
            ("No Merge Conflicts", "fas:check-circle", cx.palette.green)
        }
        Some(Ok(MergePreview::Conflicts(_))) => (
            "Merge Conflicts Detected",
            "fas:exclamation-triangle",
            cx.palette.yellow,
        ),
        Some(Err(_)) => (
            "Merge Preview Unavailable",
            "fas:exclamation-triangle",
            cx.palette.yellow,
        ),
        None if target.is_some() => (
            "Checking Merge Target",
            "far:circle-notch",
            cx.palette.text_secondary,
        ),
        None => (
            "Choose a Merge Target",
            "far:code-branch",
            cx.palette.text_secondary,
        ),
    };
    let pos = cx.cursor();
    let size = vec2(cx.px(48.0), height);
    if ui.invisible_button("##merge_target", size) {
        cx.open_popover(MENU);
    }
    let hovered = ui.is_item_hovered();
    let draw = cx.window_draw_list();
    if hovered || ui.is_popup_open(MENU) {
        draw.add_rect_filled(pos, pos + size, cx.palette.toolbar_bg0, 0.0);
    }
    let center = pos + size / 2.0;
    let color = if conflict || matches!(preview, Some(Err(_))) {
        tone
    } else {
        cx.palette.text_secondary
    };
    let target_center = center + vec2(cx.px(4.0), 0.0);
    for radius in [8.0, 4.5] {
        draw.add_circle(target_center, cx.px(radius), color, 24, cx.px(1.3));
    }
    for dy in [-6.0, 6.0] {
        draw.add_polyline(
            &[
                center + vec2(cx.px(-12.0), cx.px(dy)),
                center + vec2(cx.px(-4.0), 0.0),
                target_center,
            ],
            color,
            false,
            cx.px(1.7),
        );
    }
    if hovered && !ui.is_popup_open(MENU) {
        let tip = match (preview, target) {
            (Some(Ok(_)), Some(t)) if !conflict => format!("No conflicts detected against {t}"),
            (_, Some(t)) => format!("{heading} · {t}"),
            _ => heading.to_owned(),
        };
        cx.styled_tooltip(pos, pos + size, &tip, false);
    }
    ui.same_line_with_spacing(0.0, 0.0);
    if !ui.is_popup_open(MENU) {
        return;
    }
    let (viewport, extent) = raw::work_area(ui);
    let width = 500.0_f32.min(extent.x / cx.scale);
    let x = pos
        .x
        .min(viewport.x + extent.x - cx.px(width))
        .max(viewport.x);
    cx.popover(MENU, vec2(x, dropdown_y), width, |cx| {
        let origin: Vec2 = ui.window_pos().into();
        let draw = cx.window_draw_list();
        draw.push_clip_rect_full_screen();
        draw.add_triangle_filled(
            vec2(center.x, origin.y - cx.px(7.0)),
            vec2(center.x + cx.px(9.0), origin.y + 1.0),
            vec2(center.x - cx.px(9.0), origin.y + 1.0),
            cx.palette.toolbar_bg2,
        );
        draw.pop_clip_rect();
        cx.draw_fa_icon(
            draw,
            icon,
            origin + vec2(cx.px(26.0), cx.px(29.0)),
            cx.px(14.0),
            tone,
        );
        cx.draw_text(
            draw,
            cx.fonts.semibold,
            16.0,
            origin + vec2(cx.px(40.0), cx.px(17.0)),
            cx.palette.text_selected,
            heading,
        );
        if let (Some(Ok(_)), Some(target), Some(branch)) =
            (preview, target, state.history.head_branch.as_deref())
        {
            branch_summary(cx, width, branch, target, conflict);
        } else {
            cx.popover_padding(44.0);
            cx.popover_note(match preview {
                Some(Err(e)) => e,
                _ if target.is_none() => "Select a target branch for this repository in settings.",
                _ => "Comparing the committed branch tips…",
            });
        }
        if let Some(Ok(MergePreview::Conflicts(paths))) = preview {
            let mut list = paths.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
            if paths.len() > 6 {
                list.push_str(&format!("\nand {} more", paths.len() - 6));
            }
            cx.popover_note(&list);
        }
        cx.popover_separator();
        cx.popover_padding(5.0);
        let github = app.connections.find("github.com").is_some_and(|c| {
            c.session_credential || c.https_check.is_connected() || c.ssh_check.is_connected()
        });
        if let Some((label, url)) = pull_request_link(state)
            && cx.popover_row(label, Some("far:external-link-alt"), false)
        {
            if let Err(e) = imgit_platform::shell::open_url(&url) {
                app.toasts.push_with_detail(
                    ToastKind::Error,
                    "Could not open GitHub",
                    e.to_string(),
                );
            }
            cx.close_popover();
        }
        if !github && cx.popover_row("Connect GitHub", Some("fas:plug"), false) {
            app.preferences_page = "Connections".into();
            app.preferences_open = true;
            cx.close_popover();
        }
        cx.popover_padding(6.0);
        if cx.popover_row("Set target branch in settings", Some("fas:cog"), false) {
            app.preferences_page = "Conflict Prevention".into();
            app.preferences_open = true;
            cx.close_popover();
        }
        cx.popover_padding(8.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_request_uses_the_targets_repository_and_the_published_feature_branch() {
        let scratch = tempfile::tempdir().unwrap();
        let repo = imgit_git::Repository::init(scratch.path()).unwrap();
        let mut state = RepoState::new(repo);
        state.history.remotes = [
            ("backup", "https://github.com/team/project.git"),
            ("origin", "git@github.com:contributor/project.git"),
        ]
        .into_iter()
        .map(|(name, url)| imgit_git::Remote {
            name: name.into(),
            url: url.into(),
        })
        .collect();
        let mut remote = |name: &str, branch: &str| {
            state.history.refs.push(Ref {
                name: format!("{name}/{branch}"),
                full_name: format!("refs/remotes/{name}/{branch}"),
                ref_type: RefType::RemoteBranch,
                remote: name.into(),
                ..Ref::default()
            });
        };
        remote("backup", "main");
        remote("origin", "topic/docs");
        state.history.refs.push(Ref {
            is_head: true,
            upstream: Some("origin/topic/docs".into()),
            ..Ref::default()
        });
        state.merge_target.reference = Some("refs/remotes/backup/main".into());
        assert_eq!(
            pull_request_link(&state).unwrap().1,
            "https://github.com/team/project/compare/main...contributor:topic%2Fdocs?expand=1"
        );
    }
}

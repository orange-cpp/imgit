//! The tabs bar, the New Tab page and the tab naming entries.

use std::path::Path;

use dear_imgui_rs::{
    ChildFlags, DrawFlags, InputTextFlags, ItemHoveredFlags, Key, KeyChord, KeyMods, MouseButton,
    StyleColor, StyleVar, WindowFlags,
};
use imgit_git::Author;

use crate::app::application::Application;
use crate::app::dialog::DialogKind;
use crate::app::tabs::{TabContent, TabGroup};
use crate::theme::{
    Color, FONT_SIZE_ROW, FONT_SIZE_SMALL, GRAPH_COLOR_COUNT, Ink, TABS_BAR_HEIGHT,
};
use crate::ui::draw::DrawList;
use crate::ui::menu::{MenuItems, menu_item, menu_submenu, popup_menu, separated_menu};
use crate::ui::panels::menus::tab_menu;
use crate::ui::panels::tab_popovers::{
    draw_notifications_popover, draw_profile_popover, draw_tabs_list_popover,
};
use crate::ui::widgets::contains_ci;
use crate::ui::{Cx, Icon, Rect, Vec2, raw, vec2};
use crate::window::CursorShape;

// .tabs-bar .tab: padding 0 25px 0 20px, icon, 6px, Open Sans Semibold 14px. Selected and hovered tabs get
// toolbar__bg1 with 4px top corners; the others end in a half-transparent 1px divider (80% of the height).
const TAB_PADDING_LEFT: f32 = 20.0;
const TAB_PADDING_RIGHT: f32 = 25.0;
const TAB_ICON_GAP: f32 = 6.0;
const TAB_FONT: f32 = 14.0;
const TAB_ICON_EM: f32 = 12.0;
const BAR_ICON_SIZE: f32 = 28.0;
const ADD_BUTTON_OFFSET: f32 = 21.5;
const TABS_LIST_OFFSET: f32 = 90.5;

/// The tabs bar's state between frames (the C++ function-local statics).
#[derive(Default)]
pub struct State {
    drag: TabDrag,
    scroll: TabScroll,
    /// The New Tab page whose search box was last drawn.
    search_tab: Option<u64>,
}

/// A tab held and moved 4px is dragged along the bar under the system's drag-and-drop cursor, over
/// the other tabs, and swaps places with a neighbour once its leading edge passes that neighbour's centre.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TabDrag {
    /// The tab held.
    index: Option<usize>,
    /// Moved far enough to count as a drag.
    active: bool,
    press_x: f32,
    /// The press, from the tab's left edge.
    grab: f32,
    width: f32,
}

impl TabDrag {
    /// Where the dragged tab's left edge is shown for the mouse at `mouse_x`: inside the strip.
    fn shown_x(&self, mouse_x: f32, strip_min: f32, strip_max: f32) -> f32 {
        (mouse_x - self.grab).clamp(strip_min, strip_min.max(strip_max - self.width))
    }
}

/// The slot tab `index` (shown with its left edge at `shown`, `width` wide) swaps into: a neighbour once its
/// leading edge passes that neighbour's centre.
fn drag_target(index: usize, shown: f32, width: f32, centres: &[f32]) -> usize {
    if index > 0 && shown < centres[index - 1] {
        index - 1
    } else if index + 1 < centres.len() && shown + width > centres[index + 1] {
        index + 1
    } else {
        index
    }
}

#[derive(Default)]
struct TabScroll {
    offset: f32,
    /// The active tab's span and viewport width when it was last brought into view.
    revealed: Option<(ActiveTabSpan, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
struct ActiveTabSpan {
    id: u64,
    left: f32,
    width: f32,
}

impl TabScroll {
    fn update(
        &mut self,
        viewport_width: f32,
        content_width: f32,
        active: Option<ActiveTabSpan>,
        wheel_delta: f32,
    ) {
        if let Some(active) = active {
            let revealed = Some((active, viewport_width));
            if self.revealed != revealed {
                // A tab wider than the viewport is aligned to its left edge.
                let min_offset = active.left + (active.width - viewport_width).min(0.0);
                self.offset = self.offset.clamp(min_offset, active.left);
                self.revealed = revealed;
            }
        }
        self.offset =
            (self.offset + wheel_delta).clamp(0.0, (content_width - viewport_width).max(0.0));
    }
}

/// What a frame of the bar asks for once its child window is closed.
#[derive(Default)]
struct BarEvents {
    /// The repository tab closed (its x, or a middle click).
    close_tab: Option<usize>,
    /// The repository tab right-clicked.
    menu_tab: Option<usize>,
    /// The tab group label right-clicked.
    menu_group: Option<String>,
}

/// What a tab drew and what happened to it.
#[derive(Default)]
struct TabOutcome {
    clicked: bool,
    /// The mouse is down on it.
    held: bool,
    /// Closed by its x or a middle click.
    close: bool,
    /// Right-clicked.
    menu: bool,
}

/// One tab of the bar. `plain`: the "New Tab" entry, no icon and the regular 14px font. `offset`: the tab is
/// drawn this far from its slot (a dragged tab).
struct TabItem<'a> {
    id: usize,
    label: &'a TabLabel,
    active: bool,
    closable: bool,
    tip: Option<&'a str>,
    divider: bool,
    plain: bool,
    offset: f32,
}

struct TabLabel {
    text: String,
    text_width: f32,
    icon_width: f32,
    width: f32,
}

impl TabLabel {
    fn new(cx: &Cx<'_>, text: String, plain: bool) -> Self {
        let (font, icon_width, gap) = if plain {
            (cx.fonts.regular, 0.0, 0.0)
        } else {
            (
                cx.fonts.semibold,
                cx.icon_width(Icon::Branch, cx.px(TAB_ICON_EM)),
                cx.px(TAB_ICON_GAP),
            )
        };
        let text_width = cx.text_size(font, TAB_FONT, &text).x.min(cx.px(200.0));
        Self {
            text,
            text_width,
            icon_width,
            width: cx.px(TAB_PADDING_LEFT)
                + icon_width
                + gap
                + text_width
                + cx.px(TAB_PADDING_RIGHT),
        }
    }
}

fn tab_item(
    cx: &mut Cx<'_>,
    draw: DrawList<'_>,
    slot_x: f32,
    y: f32,
    height: f32,
    item: &TabItem<'_>,
) -> TabOutcome {
    let ui = cx.ui;
    let p = cx.palette;
    let font = if item.plain {
        cx.fonts.regular
    } else {
        cx.fonts.semibold
    };
    let icon_w = item.label.icon_width;
    let gap = if item.plain { 0.0 } else { cx.px(TAB_ICON_GAP) };
    let tab_width = item.label.width;
    let mut outcome = TabOutcome::default();

    cx.set_cursor(vec2(slot_x, y));
    let _id = ui.push_id(item.id);
    if item.closable {
        ui.set_next_item_allow_overlap();
    }
    ui.invisible_button("##tab", vec2(tab_width, height));
    // The close button overlapping the tab takes its hover; the tab still counts as hovered for its plate and
    // the close button itself, else the button would vanish under the mouse every other frame.
    let hovered = ui.is_item_hovered_with_flags(ItemHoveredFlags::ALLOW_WHEN_OVERLAPPED_BY_ITEM);
    let hovered_self = ui.is_item_hovered();
    outcome.held = ui.is_item_active();
    outcome.clicked = ui.is_item_clicked_with_button(MouseButton::Left);
    // The rest draws where the tab is shown; the layout keeps its slot.
    let x = slot_x + item.offset;
    if item.closable && ui.is_item_clicked_with_button(MouseButton::Middle) {
        outcome.close = true;
    }
    if item.closable && !item.plain && hovered && ui.is_mouse_released(MouseButton::Right) {
        outcome.menu = true;
    }
    // transition: background-color .25s ease
    let bg_t = cx.smooth(&format!("##tab_bg{}", item.id), item.active || hovered);
    if bg_t > 0.0 {
        draw.add_rect_filled_corners(
            vec2(x, y),
            vec2(x + tab_width, y + height),
            p.toolbar_bg1.with_alpha(bg_t),
            cx.px(4.0),
            DrawFlags::ROUND_TOP,
        );
    }
    let mid = y + height / 2.0;
    let icon_x = x + cx.px(TAB_PADDING_LEFT);
    if !item.plain {
        let color = if item.active {
            Ink(0.35).of(p)
        } else {
            p.text_secondary
        };
        cx.draw_icon(
            draw,
            Icon::Branch,
            vec2(icon_x + icon_w / 2.0, mid),
            cx.px(TAB_ICON_EM),
            color,
        );
    }
    let line_h = cx.text_size(font, TAB_FONT, "A").y;
    cx.draw_text_ellipsis(
        draw,
        font,
        TAB_FONT,
        vec2(icon_x + icon_w + gap, mid - line_h / 2.0),
        item.label.text_width + 1.0,
        if item.active {
            p.text_selected
        } else {
            p.text_secondary
        },
        &item.label.text,
    );
    if item.closable && (item.active || hovered) {
        let close_x = x + tab_width - cx.px(13.0);
        let side = cx.px(16.0);
        cx.set_cursor(vec2(close_x - side / 2.0, mid - side / 2.0));
        ui.invisible_button("##close", vec2(side, side));
        let close_hovered = ui.is_item_hovered();
        cx.draw_icon(
            draw,
            Icon::Close,
            vec2(close_x, mid),
            cx.px(14.0),
            if close_hovered {
                p.text_selected
            } else {
                p.text_secondary
            },
        );
        if close_hovered {
            cx.tooltip("Close tab");
        }
        if ui.is_item_clicked_with_button(MouseButton::Left) {
            outcome.close = true;
        }
    }
    if hovered_self && let Some(tip) = item.tip {
        // As in the C++: the tooltip of the last item (the close button, when the tab shows one).
        cx.tooltip(tip);
    }
    if item.divider && !item.active {
        let divider_x = slot_x + tab_width - 0.5;
        draw.add_line(
            vec2(divider_x, y + height * 0.1),
            vec2(divider_x, y + height * 0.9),
            p.section_border.with_alpha(p.section_border.a * 0.5),
            1.0,
        );
    }
    outcome
}

/// A bare icon button of the tabs bar (folder, +, tab list, bell, cog). `active`: its popover is open (a 20%
/// #4D88FF plate, rad2).
struct BarIcon<'a> {
    id: &'a str,
    icon: Icon,
    center: Vec2,
    em: f32,
    color: Color,
    tip: &'a str,
    active: bool,
}

impl BarIcon<'_> {
    fn show(self, cx: &mut Cx<'_>) -> bool {
        let ui = cx.ui;
        let p = cx.palette;
        let side = cx.px(BAR_ICON_SIZE);
        let min = self.center - vec2(side / 2.0, side / 2.0);
        cx.set_cursor(min);
        let pressed = ui.invisible_button(self.id, vec2(side, side));
        let hovered = ui.is_item_hovered();
        let draw = cx.window_draw_list();
        if self.active || hovered {
            // hover-row: 10% #4D88FF; the open popover's button: 20%.
            draw.add_rect_filled(
                min,
                min + vec2(side, side),
                if self.active {
                    p.selected_row
                } else {
                    p.hover_row
                },
                cx.px(2.0),
            );
        }
        cx.draw_icon(
            draw,
            self.icon,
            self.center,
            cx.px(self.em),
            if hovered { p.text_selected } else { self.color },
        );
        if hovered && !self.active {
            cx.tooltip(self.tip);
        }
        pressed
    }
}

/// The index of the repository tab opened on `workdir`, `None` when it is gone.
fn tab_index_of(app: &Application, workdir: &Path) -> Option<usize> {
    app.tabs
        .iter()
        .position(|tab| tab.repo().is_some_and(|repo| repo.root_workdir == workdir))
}

fn save_tab_groups(app: &Application) {
    if app.settings.remember_tabs {
        app.save_state();
    }
}

struct GroupHeading {
    first_tab_id: u64,
    group: TabGroup,
    text: String,
    text_width: f32,
    left: f32,
}

/// A group's label shows its name, plus the number of tabs when collapsed.
fn group_label(
    cx: &mut Cx<'_>,
    draw: DrawList<'_>,
    heading: &GroupHeading,
    scroll: f32,
    bar: Bar,
    app: &mut Application,
    events: &mut BarEvents,
) {
    let TabGroup {
        name,
        color,
        collapsed,
    } = &heading.group;
    let ui = cx.ui;
    let p = cx.palette;
    let font = cx.fonts.semibold;
    let w = heading.text_width + cx.px(16.0);
    let h = cx.px(20.0);
    let min = vec2(
        heading.left - scroll,
        (bar.origin.y + (bar.height - h) / 2.0).round(),
    );
    let max = min + vec2(w, h);
    if !ui.is_rect_visible_min_max(min, max) {
        return;
    }
    cx.set_cursor(min);
    let clicked = {
        let _group = ui.push_id("##tab_group");
        let _tab = ui.push_id(heading.first_tab_id as usize);
        ui.invisible_button("##label", vec2(w, h))
    };
    let hovered = ui.is_item_hovered();
    let plate = p.graph_color(*color as i32);
    draw.add_rect_filled(
        min,
        max,
        plate.with_alpha(if hovered { 1.0 } else { 0.85 }),
        cx.px(4.0),
    );
    let line_h = cx.text_size(font, FONT_SIZE_SMALL, "A").y;
    cx.draw_text_ellipsis(
        draw,
        font,
        FONT_SIZE_SMALL,
        vec2(min.x + cx.px(8.0), min.y + (h - line_h) / 2.0),
        heading.text_width + 1.0,
        p.text_inverse,
        &heading.text,
    );
    if hovered {
        cx.tooltip(if *collapsed {
            "Expand group"
        } else {
            "Collapse group"
        });
    }
    if clicked {
        if let Some(group) = app.find_tab_group_mut(name) {
            group.collapsed = !group.collapsed;
        }
        save_tab_groups(app);
    }
    if hovered && ui.is_mouse_released(MouseButton::Right) {
        events.menu_group = Some(name.to_owned());
    }
}

struct TabSlot {
    left: f32,
    label: Option<TabLabel>,
    heading: Option<GroupHeading>,
    group_color: Option<usize>,
}

fn layout_tabs(cx: &Cx<'_>, app: &Application, drag: TabDrag, mut x: f32) -> (Vec<TabSlot>, f32) {
    let mut slots = Vec::with_capacity(app.tabs.len());
    let mut previous_group = None;
    for (i, tab) in app.tabs.iter().enumerate() {
        let group_name = tab.group();
        let group = group_name.and_then(|name| app.find_tab_group(name));
        let heading = group.filter(|_| group_name != previous_group).map(|group| {
            let name = &group.name;
            let text = if group.collapsed {
                let count = app.tabs[i..]
                    .iter()
                    .take_while(|tab| tab.group() == group_name)
                    .count();
                format!("{name}  {count}")
            } else {
                name.clone()
            };
            let text_width = cx
                .text_size(cx.fonts.semibold, FONT_SIZE_SMALL, &text)
                .x
                .min(cx.px(160.0));
            let left = x + cx.px(6.0);
            x = left + text_width + cx.px(16.0) + cx.px(4.0);
            GroupHeading {
                first_tab_id: tab.id,
                group: group.clone(),
                text,
                text_width,
                left,
            }
        });
        previous_group = group_name;
        let hidden = group.is_some_and(|group| group.collapsed)
            && app.active_tab != Some(i)
            && !(drag.active && drag.index == Some(i));
        let label = (!hidden).then(|| TabLabel::new(cx, app.tab_label(i), tab.repo().is_none()));
        let left = x;
        x += label.as_ref().map_or(0.0, |label| label.width);
        slots.push(TabSlot {
            left,
            label,
            heading,
            group_color: group.map(|group| group.color),
        });
    }
    (slots, x)
}

/// The context menu of a tab group's label.
fn tab_group_menu(app: &Application, name: &str) -> MenuItems {
    let Some(group) = app.find_tab_group(name) else {
        return MenuItems::new();
    };
    let collapsed = group.collapsed;
    let rename = name.to_owned();
    let toggle = name.to_owned();
    let recolor = name.to_owned();
    let ungroup = name.to_owned();
    let close = name.to_owned();
    separated_menu(vec![
        vec![
            menu_item("Rename group", move |_, app| {
                let from = rename.clone();
                open_text_prompt(
                    app,
                    format!("Rename tab group '{rename}' to:"),
                    rename,
                    false,
                    move |_, app, to| app.rename_tab_group(&from, to),
                );
            }),
            menu_item(
                if collapsed {
                    "Expand group"
                } else {
                    "Collapse group"
                },
                move |_, app| {
                    if let Some(group) = app.find_tab_group_mut(&toggle) {
                        group.collapsed = !group.collapsed;
                        save_tab_groups(app);
                    }
                },
            ),
            menu_item("Next color", move |_, app| {
                if let Some(group) = app.find_tab_group_mut(&recolor) {
                    group.color = (group.color + 1) % GRAPH_COLOR_COUNT;
                    save_tab_groups(app);
                }
            }),
        ],
        vec![
            menu_item("Ungroup", move |_, app| app.ungroup_tabs(&ungroup)),
            menu_item("Close group", move |_, app| app.close_tab_group(&close)),
        ],
    ])
}

/// Asks for a name in the prompt bar, starting from `initial`; `allow_empty` lets an empty answer through.
/// `on_text` runs with the entered text once it is confirmed.
pub fn open_text_prompt(
    app: &mut Application,
    message: impl Into<String>,
    initial: impl Into<String>,
    allow_empty: bool,
    on_text: impl FnOnce(&mut Cx<'_>, &mut Application, &str) + 'static,
) {
    app.dialog.open(DialogKind::TextPrompt);
    app.dialog.message = message.into();
    app.dialog.text_a = initial.into();
    app.dialog.flag = allow_empty;
    app.dialog.on_text = Some(Box::new(on_text));
}

/// The last component of a working directory, trailing separators ignored.
fn folder_name(workdir: &str) -> &str {
    let trimmed = workdir.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// The repository tab's naming entries: rename tab, its group, Alias repository.
#[must_use]
pub fn tab_naming_items(_cx: &mut Cx<'_>, app: &mut Application, index: usize) -> MenuItems {
    naming_items(app, index)
}

fn naming_items(app: &Application, index: usize) -> MenuItems {
    let Some(tab) = app.tabs.get(index).and_then(|tab| tab.repo()) else {
        return MenuItems::new();
    };
    let workdir = tab.root_workdir.clone();
    let tab_name = tab.name.clone();
    let tab_group = tab.group.clone();
    let mut items = MenuItems::new();
    let current = tab_name
        .clone()
        .unwrap_or_else(|| app.repo_display_name(&workdir));
    items.push(menu_item("Rename tab", {
        let workdir = workdir.clone();
        move |_, app| {
            open_text_prompt(app, "Rename tab to:", current, true, move |_, app, name| {
                // The repository's own name, or nothing, gives the tab back its default.
                let name = if name == app.repo_display_name(&workdir) {
                    ""
                } else {
                    name
                };
                if let Some(index) = tab_index_of(app, &workdir) {
                    app.rename_tab(index, name);
                }
            });
        }
    }));
    if tab_name.is_some() {
        let workdir = workdir.clone();
        items.push(menu_item("Reset tab name", move |_, app| {
            if let Some(index) = tab_index_of(app, &workdir) {
                app.rename_tab(index, "");
            }
        }));
    }
    let set_group = |workdir: &Path, group: Option<String>| {
        let workdir = workdir.to_path_buf();
        move |_: &mut Cx<'_>, app: &mut Application| {
            if let Some(index) = tab_index_of(app, &workdir) {
                app.set_tab_group(index, group.as_deref());
            }
        }
    };
    let mut groups = MenuItems::new();
    groups.push(menu_item("New group...", {
        let workdir = workdir.clone();
        move |_, app| {
            open_text_prompt(
                app,
                "Name the new tab group:",
                "",
                false,
                move |_, app, name| {
                    if let Some(index) = tab_index_of(app, &workdir) {
                        app.set_tab_group(index, Some(name));
                    }
                },
            );
        }
    }));
    for group in &app.tab_groups {
        if tab_group.as_deref() != Some(group.name.as_str()) {
            groups.push(menu_item(
                group.name.clone(),
                set_group(&workdir, Some(group.name.clone())),
            ));
        }
    }
    items.push(menu_submenu("Add tab to group", groups));
    if tab_group.is_some() {
        items.push(menu_item(
            "Remove tab from group",
            set_group(&workdir, None),
        ));
    }
    let alias = app.repo_display_name(&workdir);
    items.push(menu_item("Alias repository", move |_, app| {
        let path = workdir.to_string_lossy().into_owned();
        let folder = folder_name(&path).to_owned();
        let initial = if alias == folder {
            String::new()
        } else {
            alias
        };
        open_text_prompt(
            app,
            format!("Alias repository '{folder}' as (empty: no alias):"),
            initial,
            true,
            move |_, app, name| app.set_repo_alias(&workdir, name),
        );
    }));
    items
}

/// Where the bar is, for the helpers that lay out inside it.
#[derive(Clone, Copy)]
struct Bar {
    origin: Vec2,
    width: f32,
    height: f32,
    mid: f32,
}

/// The tabs bar: repository tabs, groups, the "+" button, the folder, the notifications and profile buttons.
pub fn draw_tabs_bar(cx: &mut Cx<'_>, app: &mut Application) {
    app.with_panel_state(
        |panels| &mut panels.tabs_bar,
        |app, state| tabs_bar(cx, app, state),
    );
}

fn tabs_bar(cx: &mut Cx<'_>, app: &mut Application, state: &mut State) {
    let ui = cx.ui;
    let height = cx.px(TABS_BAR_HEIGHT);
    let origin = cx.cursor();
    let width = cx.avail().x;
    let bar = Bar {
        origin,
        width,
        height,
        mid: origin.y + height / 2.0,
    };
    let mut events = BarEvents::default();
    ui.child_window("##tabs_bar")
        .size([width, height])
        .child_flags(ChildFlags::NONE)
        .flags(WindowFlags::NO_SCROLLBAR | WindowFlags::NO_SCROLL_WITH_MOUSE)
        .build(ui, || bar_contents(cx, app, state, bar, &mut events));

    if let Some(index) = events.close_tab {
        app.close_tab(index);
    }
    if let Some(index) = events.menu_tab {
        let items = tab_menu(cx, app, index);
        popup_menu(cx, items, None);
    } else if let Some(name) = &events.menu_group {
        let items = tab_group_menu(app, name);
        popup_menu(cx, items, None);
    }
}

fn draw_tab_strip(
    cx: &mut Cx<'_>,
    app: &mut Application,
    state: &mut State,
    bar: Bar,
    strip_min: f32,
    strip_max: f32,
    events: &mut BarEvents,
) -> f32 {
    let ui = cx.ui;
    let p = cx.palette;
    let Bar { origin, height, .. } = bar;
    let draw = cx.window_draw_list();
    let tab_count = app.tabs.len();
    let mouse = cx.mouse_pos();
    if state.drag.index.is_some_and(|index| index >= tab_count)
        || !ui.is_mouse_down(MouseButton::Left)
    {
        state.drag = TabDrag::default();
    }

    let (slots, tabs_end) = layout_tabs(cx, app, state.drag, strip_min);
    let default_tab_label = app
        .active_tab
        .is_none()
        .then(|| TabLabel::new(cx, "New Tab".to_owned(), true));
    let content_end = tabs_end + default_tab_label.as_ref().map_or(0.0, |label| label.width);
    let active = if state.drag.active {
        None
    } else if let Some(index) = app.active_tab {
        slots.get(index).and_then(|slot| {
            slot.label.as_ref().map(|label| ActiveTabSpan {
                id: app.tabs[index].id,
                left: slot.left - strip_min,
                width: label.width,
            })
        })
    } else {
        default_tab_label.as_ref().map(|label| ActiveTabSpan {
            id: 0, // Open tab IDs start at 1.
            left: tabs_end - strip_min,
            width: label.width,
        })
    };
    let clip = Rect::new(
        vec2(strip_min, origin.y),
        vec2(strip_max, origin.y + height),
    );
    let wheel_delta = if ui.is_window_hovered() && clip.contains(mouse) {
        let io = ui.io();
        let horizontal = io.mouse_wheel_h();
        let wheel = if horizontal != 0.0 {
            horizontal
        } else {
            io.mouse_wheel()
        };
        -wheel * cx.px(100.0)
    } else {
        0.0
    };
    state.scroll.update(
        strip_max - strip_min,
        content_end - strip_min,
        active,
        wheel_delta,
    );
    let scroll = state.scroll.offset;
    let drag_max = (tabs_end - scroll).min(strip_max);
    let shown = state.drag.shown_x(mouse.x, strip_min, drag_max);

    // The clip applies to both drawing and mouse hit testing.
    let _clip = ui.push_clip_rect(clip.min, clip.max, true);
    // The dragged tab draws over the others.
    draw.channels_split(2);
    draw.channels_set_current(0);
    let mut held_tab = None;
    for (i, slot) in slots.iter().enumerate() {
        if let Some(heading) = &slot.heading {
            group_label(cx, draw, heading, scroll, bar, app, events);
        }
        let Some(label) = &slot.label else { continue };
        let x = slot.left - scroll;
        if state.drag.index != Some(i) && (x + label.width <= strip_min || x >= strip_max) {
            continue;
        }
        let dragging = state.drag.active && state.drag.index == Some(i);
        let offset = if dragging {
            draw.channels_set_current(1);
            shown - x
        } else {
            0.0
        };
        let tab = &app.tabs[i];
        let repo = tab.repo();
        let tip = repo.map(|repo| repo.workdir.to_string_lossy());
        let outcome = tab_item(
            cx,
            draw,
            x,
            origin.y,
            height,
            &TabItem {
                id: tab.id as usize,
                label,
                active: app.active_tab == Some(i),
                closable: true,
                tip: tip.as_deref(),
                divider: app.active_tab != Some(i + 1),
                plain: repo.is_none(),
                offset,
            },
        );
        if outcome.clicked {
            app.show_tab(Some(i));
        }
        if outcome.close {
            events.close_tab = Some(i);
        }
        if outcome.menu {
            events.menu_tab = Some(i);
        }
        if let Some(color) = slot.group_color {
            // The group's colour along the tab's bottom edge.
            let tab_left = x + offset;
            draw.add_rect_filled(
                vec2(tab_left + cx.px(2.0), origin.y + height - cx.px(2.0)),
                vec2(tab_left + label.width - cx.px(2.0), origin.y + height),
                p.graph_color(color as i32),
                0.0,
            );
        }
        if outcome.held {
            held_tab = Some((i, x, label.width));
        }
        if dragging {
            draw.channels_set_current(0);
        }
    }
    draw.channels_merge();
    // The drag: picked up on the press, moving after 4px, dropped with the mouse.
    if let Some((held, held_x, width)) = held_tab
        && state.drag.index.is_none()
    {
        state.drag = TabDrag {
            index: Some(held),
            active: false,
            press_x: mouse.x,
            grab: mouse.x - held_x,
            width,
        };
    }
    if let Some(index) = state.drag.index {
        state.drag.active |= (mouse.x - state.drag.press_x).abs() >= cx.px(4.0);
        if state.drag.active {
            cx.set_drag_cursor(CursorShape::Move);
            let centres: Vec<_> = slots
                .iter()
                .map(|slot| {
                    slot.left + slot.label.as_ref().map_or(0.0, |label| label.width / 2.0) - scroll
                })
                .collect();
            let visible_width = state.drag.width.min((drag_max - strip_min).max(0.0));
            let to = drag_target(index, shown, visible_width, &centres);
            if to != index {
                app.move_tab(index, to);
                state.drag.index = Some(to);
            }
        }
    }
    if let Some(label) = &default_tab_label {
        let outcome = tab_item(
            cx,
            draw,
            tabs_end - scroll,
            origin.y,
            height,
            &TabItem {
                id: 0,
                label,
                active: true,
                closable: false,
                tip: None,
                divider: true,
                plain: true,
                offset: 0.0,
            },
        );
        if outcome.clicked {
            app.show_tab(None);
        }
    }
    (content_end - scroll).min(strip_max)
}

fn bar_contents(
    cx: &mut Cx<'_>,
    app: &mut Application,
    state: &mut State,
    bar: Bar,
    events: &mut BarEvents,
) {
    let ui = cx.ui;
    let p = cx.palette;
    let Bar {
        origin,
        width,
        height,
        mid,
    } = bar;
    let draw = cx.window_draw_list();
    draw.add_rect_filled(origin, origin + vec2(width, height), p.toolbar_bg0, 0.0);

    let left = origin.x + cx.px(cx.shell.title_bar_inset());
    let folder = BarIcon {
        id: "##open_repo",
        icon: Icon::Folder,
        center: vec2(left + cx.px(21.0), mid),
        em: 14.0,
        color: p.text_secondary,
        tip: "Repository Management",
        active: app.repo_management_open,
    };
    if folder.show(cx) {
        app.repo_management_open = !app.repo_management_open;
    }

    let strip_min = left + cx.px(41.0);
    let icon_half = cx.px(BAR_ICON_SIZE) / 2.0;
    let add_space = cx.px(ADD_BUTTON_OFFSET) + icon_half;
    let list_space = cx.px(TABS_LIST_OFFSET) + icon_half;
    let profile_end = origin.x + width - cx.px(14.0);
    let current = app.profiles.current().clone();
    let font = cx.fonts.regular;
    let avatar = cx.px(20.0);
    let caret_w = cx.icon_width(Icon::CaretDown, cx.px(12.0));
    let profile_overhead = avatar + cx.px(6.0) + cx.px(5.0) + caret_w;
    // Leave room for tabs even when the active profile has a long name.
    let name_budget =
        profile_end - strip_min - profile_overhead - list_space - add_space - cx.px(102.0);
    let full_name_width = cx.text_size(font, FONT_SIZE_SMALL, &current.name).x;
    let text_w = if name_budget >= full_name_width {
        full_name_width
    } else if name_budget >= cx.text_size(font, FONT_SIZE_SMALL, "…").x {
        name_budget
    } else {
        0.0
    };
    let w = profile_overhead + text_w;
    let right = profile_end - w;
    let controls_left = right - list_space;
    let strip_max = (controls_left - add_space - cx.px(2.0)).max(strip_min);
    let x = draw_tab_strip(cx, app, state, bar, strip_min, strip_max, events);

    let new_tab = BarIcon {
        id: "##new_tab",
        icon: Icon::Plus,
        center: vec2(x + cx.px(ADD_BUTTON_OFFSET), mid),
        em: 14.0,
        color: p.text_secondary,
        tip: "New Tab (Ctrl+T)",
        active: false,
    };
    if new_tab.show(cx) {
        app.open_new_tab();
    }

    // Right: tabs list, notifications, preferences, profile.
    let bright = Ink(0.9).of(p);
    {
        let x0 = right;
        cx.set_cursor(vec2(x0, origin.y + cx.px(4.0)));
        ui.invisible_button("##profile", vec2(w, height - cx.px(8.0)));
        let hovered = ui.is_item_hovered();
        let clicked = ui.is_item_clicked_with_button(MouseButton::Left);
        let open = ui.is_popup_open("##profile_menu");
        if open || hovered {
            draw.add_rect_filled(
                vec2(x0 - cx.px(3.0), origin.y + cx.px(3.0)),
                vec2(x0 + w + cx.px(3.0), origin.y + cx.px(31.0)),
                p.accent.with_alpha(if open { 0.2 } else { 0.1 }),
                cx.px(2.0),
            );
        }
        let color = if hovered { p.text_selected } else { bright };
        let author = Author {
            name: current.user_name.clone(),
            email: current.user_email.clone(),
        };
        cx.draw_avatar(
            draw,
            vec2(x0 + avatar / 2.0, mid),
            avatar,
            &author,
            Some(cx.px(3.0)),
        );
        let line_h = cx.text_size(font, FONT_SIZE_SMALL, "A").y;
        cx.draw_text_ellipsis(
            draw,
            font,
            FONT_SIZE_SMALL,
            vec2(x0 + avatar + cx.px(6.0), mid - line_h / 2.0),
            text_w,
            color,
            &current.name,
        );
        cx.draw_icon(
            draw,
            Icon::CaretDown,
            vec2(x0 + w - caret_w / 2.0, mid),
            cx.px(12.0),
            color,
        );
        if clicked {
            cx.open_popover("##profile_menu");
        }
        draw_profile_popover(cx, app, vec2(x0 + w, origin.y + cx.px(31.0)));
    }
    let prefs = BarIcon {
        id: "##prefs",
        icon: Icon::Gear,
        center: vec2(right - cx.px(24.5), mid),
        em: 16.0,
        color: bright,
        tip: "Preferences",
        active: false,
    };
    if prefs.show(cx) {
        app.preferences_open = true;
    }
    let bell = BarIcon {
        id: "##notifications",
        icon: Icon::Bell,
        center: vec2(right - cx.px(57.0), mid),
        em: 16.0,
        color: bright,
        tip: "Notifications",
        active: ui.is_popup_open("##notifications"),
    };
    if bell.show(cx) || app.notifications_requested {
        app.notifications_requested = false;
        cx.open_popover("##notifications");
    }
    let unread = app.toasts.unread();
    if unread > 0 {
        // The unread count: a 12px #4D88FF disc at the bell's top right, 8px semibold white.
        let badge = vec2(
            right - cx.px(57.0) - cx.px(14.0) + cx.px(20.3),
            origin.y + cx.px(11.0),
        );
        draw.add_circle_filled(badge, cx.px(6.0), p.accent, 0);
        let count = unread.min(99).to_string();
        let size = cx.text_size(cx.fonts.semibold, 8.0, &count);
        cx.draw_text(
            draw,
            cx.fonts.semibold,
            8.0,
            badge - size / 2.0,
            Color::WHITE,
            &count,
        );
    }
    draw_notifications_popover(
        cx,
        app,
        vec2(right - cx.px(57.0) + cx.px(14.0), origin.y + cx.px(31.0)),
    );
    let chord =
        ui.is_key_chord_pressed(KeyChord::new(Key::A).with_mods(KeyMods::CTRL | KeyMods::SHIFT));
    let tabs_list = BarIcon {
        id: "##tabs_list",
        icon: Icon::ChevronDown,
        center: vec2(right - cx.px(TABS_LIST_OFFSET), mid),
        em: 16.0,
        color: bright,
        tip: "Tabs list (Ctrl + Shift + A)",
        active: ui.is_popup_open("##tabs_list"),
    };
    if tabs_list.show(cx) || chord || app.tabs_list_requested {
        app.tabs_list_requested = false;
        cx.open_popover("##tabs_list");
    }
    draw_tabs_list_popover(
        cx,
        app,
        vec2(
            right - cx.px(TABS_LIST_OFFSET) + icon_half,
            origin.y + cx.px(31.0),
        ),
    );

    // Where the bar is the title bar (macOS), its empty part, from the + to the right-hand icons, acts as one
    // (the platform takes the presses there); in window coordinates, which are the viewport's.
    let (viewport_pos, _) = raw::viewport(ui);
    let empty_min = x + add_space;
    let empty_max = controls_left;
    cx.shell.set_title_bar_drag_region(
        [empty_min - viewport_pos.x, origin.y - viewport_pos.y],
        [
            empty_max - viewport_pos.x,
            origin.y + height - viewport_pos.y,
        ],
    );
}

/// The New Tab page: a centred container (max 2000px, 40px 100px padding) holding Repositories (Open / Clone /
/// Create, the search box, Recent).
pub fn draw_new_tab_view(cx: &mut Cx<'_>, app: &mut Application, size: Vec2) {
    let id = app.active_new_tab_id();
    let Some(filter) = new_tab_filter(app, id) else {
        return;
    };
    let mut filter = std::mem::take(filter);
    app.with_panel_state(
        |panels| &mut panels.tabs_bar,
        |app, state| {
            let page = Some(id.unwrap_or(0));
            let focus_search = state.search_tab != page;
            state.search_tab = page;
            new_tab_view(cx, app, &mut filter, id.unwrap_or(0), focus_search, size);
        },
    );
    if let Some(saved) = new_tab_filter(app, id) {
        *saved = filter;
    }
}

fn new_tab_filter(app: &mut Application, id: Option<u64>) -> Option<&mut String> {
    let Some(id) = id else {
        return app
            .active_tab
            .is_none()
            .then_some(&mut app.default_new_tab_filter);
    };
    match &mut app.tabs.iter_mut().find(|tab| tab.id == id)?.content {
        TabContent::New { filter } => Some(filter),
        TabContent::Repository(_) => None,
    }
}
/// The page's text with its CSS box top at `box_top`: Chromium's baseline for `font_size`.
fn text_at(
    cx: &Cx<'_>,
    draw: DrawList<'_>,
    font: crate::fonts::Font,
    font_size: f32,
    pos: (f32, f32),
    color: Color,
    text: &str,
) {
    let (x, box_top) = pos;
    let ascent = font_size * 2189.0 / 2048.0 * cx.scale;
    cx.draw_text(
        draw,
        font,
        font_size,
        vec2(x, (box_top + ascent.round()).round() - ascent.ceil()),
        color,
        text,
    );
}

/// .btn-plain.fs-4: panel-bg0, a 1px 8% border, radius 4, 10px padding, a 16px icon and 16px white text.
/// Returns whether it was clicked and its width.
fn plain_button(
    cx: &mut Cx<'_>,
    draw: DrawList<'_>,
    id: &str,
    icon: &str,
    label: &str,
    pos: Vec2,
) -> (bool, f32) {
    let ui = cx.ui;
    let p = cx.palette;
    let icon_w = cx.fa_icon_width(icon, cx.px(16.0));
    let text_w = cx.text_size(cx.fonts.regular, 16.0, label).x;
    let w = cx.px(22.0) + icon_w + cx.px(10.0) + text_w;
    let min = pos;
    let max = pos + vec2(w, cx.px(44.8));
    cx.set_cursor(min);
    let clicked = ui.invisible_button(id, max - min);
    let hovered = ui.is_item_hovered();
    draw.add_rect_filled(
        min,
        max,
        if hovered { p.panel_bg1 } else { p.panel_bg0 },
        cx.px(4.0),
    );
    draw.add_rect(min, max, p.section_border, cx.px(4.0), 1.0);
    let mid = pos.y + cx.px(22.4);
    cx.draw_fa_icon(
        draw,
        icon,
        vec2(pos.x + cx.px(11.0) + icon_w / 2.0, mid),
        cx.px(16.0),
        p.text_normal,
    );
    text_at(
        cx,
        draw,
        cx.fonts.regular,
        16.0,
        (pos.x + cx.px(21.0) + icon_w, pos.y + cx.px(11.0)),
        p.text_selected,
        label,
    );
    (clicked, w)
}

fn new_tab_view(
    cx: &mut Cx<'_>,
    app: &mut Application,
    filter: &mut String,
    tab_id: u64,
    focus_search: bool,
    size: Vec2,
) {
    let ui = cx.ui;
    let mut open_request: Option<String> = None;
    ui.child_window("##new_tab")
        .size(size.into())
        .build(ui, || {
            let p = cx.palette;
            let origin = cx.cursor();
            let draw = cx.window_draw_list();
            let container = cx.px(2000.0).min(size.x);
            let content_x = origin.x + (size.x - container) / 2.0 + cx.px(100.0);
            let content_w = container - cx.px(200.0);
            let left_w = content_w;
            let top = origin.y + cx.px(40.0);

            // Repositories
            text_at(
                cx,
                draw,
                cx.fonts.regular,
                20.0,
                (content_x, top - cx.px(3.0)),
                p.text_normal,
                "Repositories",
            );
            {
                let mut x = content_x;
                let y = top + cx.px(42.0);
                let (open, ow) =
                    plain_button(cx, draw, "##nt_open", "fas:folder-open", "Open", vec2(x, y));
                x += ow + cx.px(10.0);
                let (clone, cw) = plain_button(
                    cx,
                    draw,
                    "##nt_clone",
                    "fas:cloud-download",
                    "Clone",
                    vec2(x, y),
                );
                x += cw + cx.px(10.0);
                let (create, _) = plain_button(
                    cx,
                    draw,
                    "##nt_create",
                    "fas:plus-square",
                    "Create",
                    vec2(x, y),
                );
                if open {
                    app.browse_for_repository(cx);
                }
                if clone {
                    app.dialog.open(DialogKind::CloneRepo);
                }
                if create {
                    app.dialog.open(DialogKind::InitRepo);
                }
            }
            {
                // .input-bg with a 20px left padding for the magnifier, focused on open.
                let _id = ui.push_id(tab_id as usize);
                let min = vec2(content_x, top + cx.px(106.8));
                let max = vec2(content_x + left_w, min.y + cx.px(29.1));
                draw.add_rect_filled(min, max, p.input_bg, cx.px(3.0));
                cx.set_cursor(vec2(min.x + cx.px(20.0), min.y));
                let text_h = cx.font_px(cx.fonts.regular, FONT_SIZE_ROW);
                let _padding = ui.push_style_var(StyleVar::FramePadding([
                    cx.px(1.0),
                    (max.y - min.y - text_h) / 2.0,
                ]));
                let _border = ui.push_style_var(StyleVar::FrameBorderSize(0.0));
                let _bg = ui.push_style_color(StyleColor::FrameBg, Color::TRANSPARENT);
                let _bg_hovered =
                    ui.push_style_color(StyleColor::FrameBgHovered, Color::TRANSPARENT);
                let _bg_active = ui.push_style_color(StyleColor::FrameBgActive, Color::TRANSPARENT);
                let font = cx.push_font(cx.fonts.regular, FONT_SIZE_ROW);
                if focus_search
                    || ui.is_window_appearing()
                    || ui.is_key_chord_pressed(
                        KeyChord::new(Key::F).with_mods(KeyMods::CTRL | KeyMods::ALT),
                    )
                {
                    ui.set_keyboard_focus_here();
                }
                let hint = cx.shortcut_label("Search repositories (Ctrl + Alt + F)");
                cx.input_text(
                    "##repo_search",
                    filter,
                    Some(&hint),
                    InputTextFlags::empty(),
                    max.x - min.x - cx.px(25.0),
                );
                let focused = ui.is_item_active();
                drop(font);
                draw.add_rect(
                    min,
                    max,
                    if focused { p.accent } else { p.section_border },
                    cx.px(3.0),
                    1.0,
                );
                cx.draw_fa_icon(
                    draw,
                    "far:search",
                    vec2(min.x + cx.px(13.0), min.y + cx.px(14.5)),
                    cx.px(12.0),
                    p.text_secondary,
                );
            }
            text_at(
                cx,
                draw,
                cx.fonts.regular,
                14.0,
                (content_x, top + cx.px(153.98)),
                p.text_normal,
                "Recent",
            );
            let mut y = top + cx.px(176.4);
            for (i, recent) in app.recent_repos.iter().enumerate() {
                let path = recent.to_string_lossy();
                let name = app.repo_display_name(recent);
                if !filter.is_empty() && !contains_ci(&path, filter) && !contains_ci(&name, filter)
                {
                    continue;
                }
                let shown = display_path(&path);
                // a.bold.btn-link (2px padding, 1px border) then the path in text-disabled, 10px on.
                let name_w = cx.text_size(cx.fonts.semibold, 14.0, &name).x + cx.px(6.0);
                cx.set_cursor(vec2(content_x, y));
                let clicked = {
                    let _id = ui.push_id(i);
                    ui.invisible_button("##recent", vec2(name_w, cx.px(22.0)))
                };
                let hovered = ui.is_item_hovered();
                text_at(
                    cx,
                    draw,
                    cx.fonts.semibold,
                    14.0,
                    (content_x + cx.px(3.0), y + cx.px(1.0)),
                    p.link,
                    &name,
                );
                if hovered {
                    let underline = (y + cx.px(17.0)).round();
                    draw.add_rect_filled(
                        vec2(content_x + cx.px(3.0), underline),
                        vec2(content_x + name_w - cx.px(3.0), underline + 1.0),
                        p.link,
                        0.0,
                    );
                }
                // The path is cut at the column's edge, without an ellipsis.
                draw.with_clip_rect(
                    vec2(content_x, y),
                    vec2(content_x + left_w, y + cx.px(22.0)),
                    true,
                    || {
                        text_at(
                            cx,
                            draw,
                            cx.fonts.regular,
                            14.0,
                            (content_x + name_w + cx.px(10.0), y),
                            p.text_disabled,
                            &shown,
                        );
                    },
                );
                if clicked {
                    open_request = Some(path.into_owned());
                    break;
                }
                y += cx.px(22.0);
            }
        });
    if let Some(path) = open_request {
        app.open_repository(&path);
    }
}

/// A recent repository's path as the page lists it: backslashes, no trailing one.
fn display_path(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::toasts::ToastKind;
    use crate::shell::test_frame::TestFrames;
    use crate::ui::icons::Icons;

    #[test]
    fn dragging_a_repository_tab_reorders_it_and_keeps_it_active() {
        let scratch = tempfile::tempdir().unwrap();
        let mut app = Application::with_config_directory(scratch.path().join("config"));
        for name in ["One", "Two", "Three"] {
            let repo = imgit_git::Repository::init(scratch.path().join(name)).unwrap();
            app.open_repository(&repo.workdir().to_string_lossy());
        }
        let mut frames = TestFrames::new();
        let mut start = Vec2::ZERO;
        let mut end = Vec2::ZERO;
        for _ in 0..2 {
            frames.draw(|cx| {
                let tab_left = cx.cursor() + vec2(41.0, TABS_BAR_HEIGHT / 2.0);
                let icon_width = cx.icon_width(Icon::Branch, cx.px(TAB_ICON_EM));
                let width = |label: &str| {
                    TAB_PADDING_LEFT
                        + icon_width
                        + TAB_ICON_GAP
                        + cx.text_size(cx.fonts.semibold, TAB_FONT, label).x
                        + TAB_PADDING_RIGHT
                };
                start = tab_left + vec2(25.0, 0.0);
                end = tab_left + vec2(width("One") + width("Two") + width("Three") - 5.0, 0.0);
                draw_tabs_bar(cx, &mut app);
            });
        }

        frames.move_mouse(start.into());
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.set_left_mouse(true);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(0));

        frames.move_mouse(end.into());
        for _ in 0..3 {
            frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        }
        frames.set_left_mouse(false);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(
            (app.tab_label(0), app.tab_label(1), app.tab_label(2)),
            ("Two".to_owned(), "Three".to_owned(), "One".to_owned())
        );
        assert_eq!(app.active_tab, Some(2));
    }

    #[test]
    fn a_new_tab_drags_past_other_tabs_and_opens_a_repository_in_its_slot() {
        let (scratch, config, mut app) = named_tabs();
        app.open_new_tab();
        let first = app.active_new_tab_id().unwrap();
        app.open_new_tab();
        let second = app.active_new_tab_id().unwrap();

        let mut frames = TestFrames::new();
        let mut start = Vec2::ZERO;
        let mut end = Vec2::ZERO;
        let mut new_width = 0.0;
        frames.draw(|cx| {
            end = cx.cursor() + vec2(41.0 + 25.0, TABS_BAR_HEIGHT / 2.0);
            let repo_width = ["One", "Two", "Three"]
                .into_iter()
                .map(|name| TabLabel::new(cx, name.to_owned(), false).width)
                .sum::<f32>();
            new_width = TabLabel::new(cx, "New Tab".to_owned(), true).width;
            start = end + vec2(repo_width + new_width, 0.0);
            draw_tabs_bar(cx, &mut app);
        });
        frames.move_mouse(start.into());
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.set_left_mouse(true);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.move_mouse(end.into());
        for _ in 0..5 {
            frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        }
        frames.set_left_mouse(false);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));

        assert_eq!(app.active_tab, Some(0));
        assert_eq!(app.active_new_tab_id(), Some(second));
        assert_eq!(app.tabs[4].id, first);

        frames.move_mouse((end + vec2(new_width, 0.0)).into());
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.set_left_mouse(true);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.move_mouse(end.into());
        for _ in 0..2 {
            frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        }
        frames.set_left_mouse(false);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(0));
        assert_eq!(app.tab_label(0), "One");
        assert_eq!(app.tabs[1].id, second);

        app.active_tab = Some(1);
        let repo = imgit_git::Repository::init(scratch.path().join("Opened")).unwrap();
        app.open_repository(&repo.workdir().to_string_lossy());
        assert_eq!(app.active_workdir(), Some(repo.workdir()));
        assert_eq!(app.tabs[1].id, second);
        assert_eq!(app.tabs[4].id, first);
        assert!(app.tabs[4].repo().is_none());

        app.active_tab = Some(3);
        app.move_tab(4, 1);
        app.save_tabs();
        let mut restored = Application::with_config_directory(config);
        restored.restore_tabs();
        assert_eq!(restored.tab_label(1), "Opened");
        assert_eq!(restored.tab_label(restored.active_tab.unwrap()), "Three");
    }

    #[test]
    fn keyboard_shortcuts_create_and_close_a_tab_from_the_repository_search() {
        let (_scratch, _config, mut app) = named_tabs();
        app.open_new_tab();
        let first = app.active_new_tab_id();
        let mut frames = TestFrames::new();
        let draw = |cx: &mut Cx<'_>, app: &mut Application| {
            app.handle_shortcuts(cx);
            draw_new_tab_view(cx, app, vec2(1180.0, 650.0));
        };
        for _ in 0..3 {
            frames.draw(|cx| draw(cx, &mut app));
        }
        frames.type_text("One");
        frames.draw(|cx| draw(cx, &mut app));
        let modifier = frames.shortcut_modifier();
        frames.set_key(modifier, true);
        frames.set_key(Key::T, true);
        frames.draw(|cx| draw(cx, &mut app));
        assert_ne!(app.active_new_tab_id(), first);
        assert_eq!(app.tabs.len(), 5);
        frames.set_key(Key::T, false);
        frames.draw(|cx| draw(cx, &mut app));
        frames.set_key(Key::W, true);
        frames.draw(|cx| draw(cx, &mut app));
        assert_eq!(app.active_new_tab_id(), first);
        assert_eq!(new_tab_filter(&mut app, first).unwrap(), "One");
        assert_eq!(app.tabs.len(), 4);
    }

    #[test]
    fn the_plus_opens_multiple_new_tabs_and_each_can_be_closed() {
        let (_scratch, _config, mut app) = named_tabs();
        let mut frames = TestFrames::new();
        let mut add = Vec2::ZERO;
        let mut close = Vec2::ZERO;
        let mut new_width = 0.0;
        for _ in 0..2 {
            frames.draw(|cx| {
                let origin = cx.cursor();
                let overhead = TAB_PADDING_LEFT + TAB_PADDING_RIGHT;
                let icon = cx.icon_width(Icon::Branch, cx.px(TAB_ICON_EM));
                let tabs_width = ["One", "Two", "Three"]
                    .into_iter()
                    .map(|name| {
                        overhead
                            + icon
                            + TAB_ICON_GAP
                            + cx.text_size(cx.fonts.semibold, TAB_FONT, name).x
                    })
                    .sum::<f32>();
                let strip_end = 41.0 + tabs_width;
                new_width = overhead + cx.text_size(cx.fonts.regular, TAB_FONT, "New Tab").x;
                add = origin + vec2(strip_end + 21.5, TABS_BAR_HEIGHT / 2.0);
                close = origin + vec2(strip_end + new_width - 13.0, TABS_BAR_HEIGHT / 2.0);
                draw_tabs_bar(cx, &mut app);
            });
        }
        frames.click_left(add, |cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(3));
        let first = app.active_new_tab_id().unwrap();

        frames.click_left(add + vec2(new_width, 0.0), |cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(4));
        assert_ne!(app.active_new_tab_id(), Some(first));
        assert_eq!(app.tabs.len(), 5);

        frames.click_left(close + vec2(new_width, 0.0), |cx| {
            draw_tabs_bar(cx, &mut app)
        });
        assert_eq!(app.active_new_tab_id(), Some(first));
        assert_eq!(app.tabs.len(), 4);

        frames.click_left(close, |cx| draw_tabs_bar(cx, &mut app));
        assert!(app.active_new_tab_id().is_none());
        assert_eq!(app.tab_label(app.active_tab.unwrap()), "Three");
        assert_eq!(app.tabs.len(), 3);
    }

    #[test]
    fn selecting_a_repository_tab_closes_repository_management() {
        let (_scratch, _config, mut app) = named_tabs();
        let mut frames = TestFrames::new();
        let mut folder = Vec2::ZERO;
        let mut first_tab = Vec2::ZERO;
        frames.draw(|cx| {
            let origin = cx.cursor();
            folder = origin + vec2(cx.px(21.0), cx.px(TABS_BAR_HEIGHT / 2.0));
            first_tab = folder + vec2(cx.px(48.0), 0.0);
            draw_tabs_bar(cx, &mut app);
        });
        frames.click_left(folder, |cx| draw_tabs_bar(cx, &mut app));
        assert!(app.repo_management_open);
        assert_ne!(app.active_tab, Some(0));
        frames.click_left(first_tab, |cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(0));
        assert!(!app.repo_management_open);
    }

    #[test]
    fn overflowing_tabs_scroll_and_leave_the_bar_controls_clickable() {
        let (_scratch, _config, mut app) = named_tabs();
        for index in 0..3 {
            app.rename_tab(
                index,
                &format!("Repository {index} {}", "with a long name ".repeat(5)),
            );
        }
        app.active_tab = Some(0);
        let mut frames = TestFrames::new();
        let mut first = Vec2::ZERO;
        let mut add = Vec2::ZERO;
        let mut preferences = Vec2::ZERO;
        let draw = |cx: &mut Cx<'_>,
                    app: &mut Application,
                    positions: Option<(&mut Vec2, &mut Vec2, &mut Vec2)>| {
            let ui = cx.ui;
            ui.child_window("##narrow_tab_bar")
                .size([620.0, 100.0])
                .build(ui, || {
                    if let Some((first, add, preferences)) = positions {
                        let origin = cx.cursor();
                        let middle = origin.y + cx.px(TABS_BAR_HEIGHT) / 2.0;
                        let profile_width = cx.px(20.0)
                            + cx.px(6.0)
                            + cx.text_size(
                                cx.fonts.regular,
                                FONT_SIZE_SMALL,
                                &app.profiles.current().name,
                            )
                            .x
                            + cx.px(5.0)
                            + cx.icon_width(Icon::CaretDown, cx.px(12.0));
                        let profile_x = origin.x + cx.avail().x - cx.px(14.0) - profile_width;
                        *first = vec2(origin.x + cx.px(65.0), middle);
                        *add = vec2(
                            profile_x - cx.px(TABS_LIST_OFFSET) - cx.px(BAR_ICON_SIZE + 2.0),
                            middle,
                        );
                        *preferences = vec2(profile_x - cx.px(24.5), middle);
                    }
                    draw_tabs_bar(cx, app);
                });
        };
        frames.draw(|cx| draw(cx, &mut app, Some((&mut first, &mut add, &mut preferences))));

        frames.click_left(preferences, |cx| draw(cx, &mut app, None));
        assert!(app.preferences_open);
        assert_eq!(app.active_tab, Some(0));

        app.active_tab = Some(2);
        frames.draw(|cx| draw(cx, &mut app, None));
        assert!(app.panels.tabs_bar.scroll.offset > 0.0);
        frames.move_mouse(first.into());
        frames.draw(|cx| draw(cx, &mut app, None));
        frames.scroll_vertical(20.0);
        frames.draw(|cx| draw(cx, &mut app, None));
        assert_eq!(app.panels.tabs_bar.scroll.offset, 0.0);
        frames.click_left(first, |cx| draw(cx, &mut app, None));
        assert_eq!(app.active_tab, Some(0));
        assert!(!app.preferences_open);

        frames.click_left(add, |cx| draw(cx, &mut app, None));
        assert!(app.active_new_tab_id().is_some());
        assert_eq!(app.active_tab, Some(3));
        frames.draw(|cx| draw(cx, &mut app, None));
        assert!(app.panels.tabs_bar.scroll.offset > 0.0);
    }

    #[test]
    fn clicking_a_group_label_collapses_and_persists_it() {
        use crate::ui::menu::{draw_menus, menu_open};

        let (_scratch, config, mut app) = named_tabs();
        for index in [0, 1] {
            app.set_tab_group(index, Some("Team"));
        }
        let mut frames = TestFrames::new();
        let mut origin = Vec2::ZERO;
        let draw = |cx: &mut Cx<'_>, app: &mut Application| {
            draw_tabs_bar(cx, app);
            draw_menus(cx, app);
        };
        for _ in 0..2 {
            frames.draw(|cx| {
                origin = cx.cursor();
                draw(cx, &mut app);
            });
        }
        let label = origin + vec2(58.0, TABS_BAR_HEIGHT / 2.0);
        frames.click_left(label, |cx| draw(cx, &mut app));
        assert!(app.find_tab_group("Team").unwrap().collapsed);
        assert_eq!(app.tab_label(app.active_tab.unwrap()), "Three");

        let mut reloaded = Application::with_config_directory(config);
        reloaded.restore_tabs();
        assert!(reloaded.find_tab_group("Team").unwrap().collapsed);
        assert_eq!(reloaded.tabs.len(), 3);
        assert_eq!(reloaded.tab_label(reloaded.active_tab.unwrap()), "Three");

        frames.set_right_mouse(true);
        frames.draw(|cx| draw(cx, &mut app));
        frames.set_right_mouse(false);
        frames.draw(|cx| {
            draw(cx, &mut app);
            assert!(
                menu_open(cx),
                "the group label should open its context menu"
            );
        });
        frames.set_key(Key::Escape, true);
        frames.draw(|cx| draw(cx, &mut app));
        frames.set_key(Key::Escape, false);
        frames.click_left(label, |cx| draw(cx, &mut app));
        assert!(!app.find_tab_group("Team").unwrap().collapsed);
    }

    #[test]
    fn tab_naming_actions_follow_the_repository_after_reordering_and_are_saved() {
        let (_scratch, config, mut app) = named_tabs();
        let workdir = app.tabs[0].repo().unwrap().root_workdir.clone();
        let mut frames = TestFrames::new();

        let rename = take_tab_action(naming_items(&app, 0), "Rename tab");
        app.move_tab(0, 2);
        frames.draw(|cx| rename(cx, &mut app));
        assert!(app.dialog.is(DialogKind::TextPrompt));
        assert_eq!(app.dialog.text_a, "One");
        answer_prompt(&mut frames, &mut app, "Review");
        assert_eq!(app.tab_label(2), "Review");
        assert_eq!(app.tabs[2].repo().unwrap().root_workdir, workdir);
        assert_eq!(app.tab_label(0), "Two");

        tab_action(&mut frames, &mut app, 2, "Alias repository");
        assert!(app.dialog.text_a.is_empty());
        assert!(app.dialog.message.contains("Alias repository 'One'"));
        answer_prompt(&mut frames, &mut app, "Shared alias");
        assert_eq!(app.tab_label(2), "Review");
        tab_action(&mut frames, &mut app, 2, "Reset tab name");
        assert_eq!(app.tab_label(2), "Shared alias");

        tab_action(&mut frames, &mut app, 2, "Rename tab");
        assert_eq!(app.dialog.text_a, "Shared alias");
        answer_prompt(&mut frames, &mut app, "Shared alias");
        assert_eq!(app.tabs[2].repo().unwrap().name, None);

        let submenu = |app: &Application, index| {
            naming_items(app, index)
                .into_iter()
                .find(|item| item.label == "Add tab to group")
                .unwrap()
                .submenu
        };
        let new = take_tab_action(submenu(&app, 2), "New group...");
        frames.draw(|cx| new(cx, &mut app));
        assert!(!app.dialog.flag);
        answer_prompt(&mut frames, &mut app, "Review work");
        let existing = take_tab_action(submenu(&app, 0), "Review work");
        frames.draw(|cx| existing(cx, &mut app));
        let desired = app
            .tabs
            .iter()
            .position(|tab| tab.repo().is_some_and(|repo| repo.root_workdir == workdir))
            .unwrap();
        assert_eq!(
            app.tabs
                .iter()
                .filter(|tab| tab.group() == Some("Review work"))
                .count(),
            2
        );
        tab_action(&mut frames, &mut app, desired, "Remove tab from group");

        let mut reloaded = Application::with_config_directory(config);
        reloaded.restore_tabs();
        let tab = reloaded
            .tabs
            .iter()
            .find(|tab| tab.repo().is_some_and(|repo| repo.root_workdir == workdir))
            .unwrap();
        assert_eq!(tab.group(), None);
        assert_eq!(tab.repo().unwrap().name, None);
        assert_eq!(reloaded.repo_display_name(&workdir), "Shared alias");
        assert_eq!(
            reloaded
                .tabs
                .iter()
                .filter(|tab| tab.group() == Some("Review work"))
                .count(),
            1
        );
    }

    #[test]
    fn group_menu_renames_recolors_and_closes_only_its_own_tabs() {
        let (_scratch, _config, mut app) = named_tabs();
        app.set_tab_group(0, Some("Review"));
        app.set_tab_group(1, Some("Review"));
        app.find_tab_group_mut("Review").unwrap().color = GRAPH_COLOR_COUNT - 1;
        let mut frames = TestFrames::new();
        let choose = |frames: &mut TestFrames, app: &mut Application, group, label| {
            let action = take_tab_action(tab_group_menu(app, group), label);
            frames.draw(|cx| action(cx, app));
        };
        assert!(tab_group_menu(&app, "missing").is_empty());

        choose(&mut frames, &mut app, "Review", "Collapse group");
        assert!(app.find_tab_group("Review").unwrap().collapsed);
        choose(&mut frames, &mut app, "Review", "Expand group");
        assert!(!app.find_tab_group("Review").unwrap().collapsed);
        choose(&mut frames, &mut app, "Review", "Next color");
        assert_eq!(app.find_tab_group("Review").unwrap().color, 0);
        choose(&mut frames, &mut app, "Review", "Rename group");
        assert_eq!(app.dialog.text_a, "Review");
        answer_prompt(&mut frames, &mut app, "Ready");
        assert!(app.find_tab_group("Review").is_none());
        assert_eq!(app.tabs[0].group(), Some("Ready"));
        choose(&mut frames, &mut app, "Ready", "Ungroup");
        assert!(app.tab_groups.is_empty());
        assert_eq!(app.tabs.len(), 3);

        app.set_tab_group(0, Some("Close these"));
        app.set_tab_group(1, Some("Close these"));
        choose(&mut frames, &mut app, "Close these", "Close group");
        assert!(app.tab_groups.is_empty());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tab_label(0), "Three");
        assert_eq!(app.active_tab, Some(0));
    }

    fn named_tabs() -> (tempfile::TempDir, std::path::PathBuf, Application) {
        let scratch = tempfile::tempdir().unwrap();
        let config = scratch.path().join("config");
        let mut app = Application::with_config_directory(config.clone());
        app.settings.remember_tabs = true;
        for name in ["One", "Two", "Three"] {
            let repo = imgit_git::Repository::init(scratch.path().join(name)).unwrap();
            app.open_repository(&repo.workdir().to_string_lossy());
        }
        (scratch, config, app)
    }

    fn take_tab_action(items: MenuItems, label: &str) -> crate::app::action::Action {
        let item = items
            .into_iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("missing {label}"));
        assert!(item.enabled);
        item.click.unwrap()
    }

    fn tab_action(frames: &mut TestFrames, app: &mut Application, index: usize, label: &str) {
        frames.draw(|cx| take_tab_action(tab_naming_items(cx, app, index), label)(cx, app));
    }

    fn answer_prompt(frames: &mut TestFrames, app: &mut Application, text: &str) {
        let answer = app.dialog.on_text.take().unwrap();
        app.dialog.close();
        frames.draw(|cx| answer(cx, app, text));
    }

    #[test]
    fn searching_open_tabs_activates_the_match_on_enter() {
        let scratch = tempfile::tempdir().unwrap();
        let mut app = Application::with_config_directory(scratch.path().join("config"));
        for name in ["First", "Second"] {
            let repo = imgit_git::Repository::init(scratch.path().join(name)).unwrap();
            app.open_repository(&repo.workdir().to_string_lossy());
        }
        let mut frames = TestFrames::new();
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        app.preferences_open = true;
        app.tabs_list_requested = true;
        for _ in 0..3 {
            frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        }
        assert_eq!(app.active_tab, Some(1));
        frames.type_text("fir");
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.set_key(Key::Enter, true);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.active_tab, Some(0));
        assert!(!app.preferences_open);
    }

    #[test]
    fn the_new_tab_filter_opens_the_matching_recent_repository() {
        let scratch = tempfile::tempdir().unwrap();
        let mut app = Application::with_config_directory(scratch.path().join("config"));
        let wanted = imgit_git::Repository::init(scratch.path().join("Target")).unwrap();
        let other = imgit_git::Repository::init(scratch.path().join("Other")).unwrap();
        app.recent_repos = vec![other.workdir().to_owned(), wanted.workdir().to_owned()];
        app.open_new_tab();
        let picker = app.active_new_tab_id();

        let mut frames = TestFrames::new();
        let size = vec2(1180.0, 650.0);
        let mut first_link = Vec2::ZERO;
        for _ in 0..3 {
            frames.draw(|cx| {
                first_link = cx.cursor() + vec2(115.0, 226.0);
                draw_new_tab_view(cx, &mut app, size);
            });
        }

        frames.type_text("Target");
        frames.draw(|cx| draw_new_tab_view(cx, &mut app, size));
        frames.click_left(first_link, |cx| draw_new_tab_view(cx, &mut app, size));
        assert_eq!(app.active_workdir(), Some(wanted.workdir()));
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tabs[0].repo().is_none());
        assert_eq!(Some(app.tabs[1].id), picker);
    }

    #[test]
    fn closing_notifications_marks_the_history_read() {
        let scratch = tempfile::tempdir().unwrap();
        let mut app = Application::with_config_directory(scratch.path().join("config"));
        app.toasts.push_with_detail(
            ToastKind::Error,
            "Fetch failed",
            "The remote is unavailable.",
        );
        app.toasts.push(ToastKind::Success, "Repository refreshed");
        assert_eq!(app.toasts.unread(), 2);

        let mut frames = TestFrames::new();
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        app.notifications_requested = true;
        for _ in 0..3 {
            frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        }
        assert_eq!(app.toasts.unread(), 2);
        frames.set_key(Key::Escape, true);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        frames.set_key(Key::Escape, false);
        frames.draw(|cx| draw_tabs_bar(cx, &mut app));
        assert_eq!(app.toasts.unread(), 0);
        assert_eq!(app.toasts.history().len(), 2);
    }

    #[test]
    fn a_dragged_tab_swaps_past_its_neighbours_centre() {
        // Three tabs 100 wide.
        let centres = [50.0, 150.0, 250.0];
        assert_eq!(drag_target(1, 100.0, 100.0, &centres), 1);
        // Its left edge is left of the previous tab's centre (50).
        assert_eq!(drag_target(1, 49.0, 100.0, &centres), 0);
        assert_eq!(drag_target(1, 50.0, 100.0, &centres), 1);
        // Its right edge is right of the next tab's centre (250).
        assert_eq!(drag_target(1, 151.0, 100.0, &centres), 2);
        assert_eq!(drag_target(1, 150.0, 100.0, &centres), 1);
        // The ends have no neighbour beyond them.
        assert_eq!(drag_target(0, -30.0, 100.0, &centres), 0);
        assert_eq!(drag_target(2, 400.0, 100.0, &centres), 2);
    }

    #[test]
    fn the_dragged_tab_stays_inside_the_strip() {
        let drag = TabDrag {
            grab: 10.0,
            width: 100.0,
            ..TabDrag::default()
        };
        assert_eq!(drag.shown_x(5.0, 40.0, 340.0), 40.0);
        assert_eq!(drag.shown_x(150.0, 40.0, 340.0), 140.0);
        assert_eq!(drag.shown_x(900.0, 40.0, 340.0), 240.0);
        // A strip narrower than the tab: it stays at the start.
        assert_eq!(drag.shown_x(900.0, 40.0, 100.0), 40.0);
    }

    #[test]
    fn folder_names_ignore_trailing_separators() {
        assert_eq!(folder_name("C:\\work\\repo"), "repo");
        assert_eq!(folder_name("C:\\work\\repo\\\\"), "repo");
        assert_eq!(folder_name("/home/me/repo/"), "repo");
        assert_eq!(folder_name("repo"), "repo");
        assert_eq!(folder_name(""), "");
    }

    #[test]
    fn recent_paths_are_listed_with_backslashes() {
        assert_eq!(display_path("C:/work/repo/"), "C:\\work\\repo");
        assert_eq!(display_path("D:\\x"), "D:\\x");
    }

    #[test]
    fn the_icons_of_the_page_exist() {
        let icons = Icons::new();
        for name in [
            "fas:folder-open",
            "fas:cloud-download",
            "fas:plus-square",
            "far:search",
        ] {
            assert!(icons.find(name).is_some(), "{name}");
        }
    }

    #[test]
    fn the_naming_entries_follow_the_tab() {
        let scratch = tempfile::tempdir().unwrap();
        let repo = scratch.path().join("repo");
        drop(imgit_git::Repository::init(&repo).unwrap());
        let mut app = Application::with_config_directory(scratch.path().join("config"));
        assert!(naming_items(&app, 0).is_empty());
        app.open_repository(&repo.to_string_lossy());
        let labels = |app: &Application| -> Vec<String> {
            naming_items(app, 0)
                .iter()
                .map(|item| item.label.clone())
                .collect()
        };
        assert_eq!(
            labels(&app),
            ["Rename tab", "Add tab to group", "Alias repository"]
        );
        // Renamed and grouped: the entries to undo that appear, and the group is not offered again.
        app.rename_tab(0, "Mine");
        app.set_tab_group(0, Some("Team"));
        app.set_tab_group(0, Some("Team"));
        assert_eq!(
            labels(&app),
            [
                "Rename tab",
                "Reset tab name",
                "Add tab to group",
                "Remove tab from group",
                "Alias repository"
            ]
        );
        let items = naming_items(&app, 0);
        let groups = &items[2].submenu;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "New group...");
    }
}

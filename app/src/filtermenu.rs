//! The filter menu: every facet of the board as rows that turn on and off.

use std::collections::BTreeSet;

use gpui::{
    AnyElement, Context, KeyDownEvent, MouseButton, Pixels, SharedString, div, linear_color_stop, linear_gradient,
    prelude::*, px,
};

use crate::BoardView;
use crate::card::MONO;
use crate::model::COLUMNS;
use crate::state::Facet;
use crate::term;
use crate::theme::{BLACK, CLEAR, mix};

/// A flat section lists this many values until it is opened up.
const SHORT: usize = 8;
const WIDTH: f32 = 300.;

/// One headed group of rows in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    GitHub,
    Team,
    Priority,
    Project,
    Label,
}

impl Section {
    const ALL: [Self; 5] = [Self::GitHub, Self::Team, Self::Priority, Self::Project, Self::Label];

    fn key(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::Team => "team",
            Self::Priority => "priority",
            Self::Project => "project",
            Self::Label => "label",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::GitHub => "GITHUB",
            Self::Team => "LINEAR TEAM",
            Self::Priority => "PRIORITY",
            Self::Project => "LINEAR PROJECT",
            Self::Label => "LABEL",
        }
    }

    /// The facet its rows belong to. GitHub's organizations also carry their repositories.
    fn facet(self) -> Facet {
        match self {
            Self::GitHub => Facet::Org,
            Self::Team => Facet::Team,
            Self::Priority => Facet::Priority,
            Self::Project => Facet::Project,
            Self::Label => Facet::Label,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// Only tasks with a PR of yours.
    Mine {
        count: usize,
    },
    Head(Section),
    Value {
        facet: Facet,
        value: String,
        count: usize,
        /// A repository, which sits under its organization. `true` when that organization is off.
        under: Option<bool>,
    },
    /// The row that opens a long section up, with how many values it is holding back, or shuts it again.
    More {
        section: Section,
        held: usize,
    },
}

fn owner(repo: &str) -> &str {
    repo.split_once('/').map_or(repo, |(owner, _)| owner)
}

impl BoardView {
    /// The menu's rows from top to bottom. A section with nothing to choose between is left out.
    pub fn filter_rows(&self) -> Vec<Row> {
        let (filters, board) = (&self.filters, &self.board);
        let mine = COLUMNS.iter().chain(&["done"]).flat_map(|lane| board.lane(lane));
        let mut rows = vec![Row::Mine { count: mine.filter(|t| t.prs.iter().any(|r| !r.theirs)).count() }];
        for section in Section::ALL {
            let facet = section.facet();
            let values = filters.tally(board, facet);
            if section == Section::GitHub {
                let repos = filters.tally(board, Facet::Repo);
                let mut orgs = values;
                // A repository that is off stays listed, so its organization does too.
                for (repo, _) in &repos {
                    if !orgs.iter().any(|(org, _)| org == owner(repo)) {
                        orgs.push((owner(repo).to_string(), 0));
                    }
                }
                if orgs.is_empty() {
                    continue;
                }
                rows.push(Row::Head(section));
                for (org, count) in orgs {
                    let off = filters.is_off(Facet::Org, &org);
                    let theirs = repos.iter().filter(|(repo, _)| owner(repo) == org);
                    let under = theirs.map(|(repo, count)| Row::Value {
                        facet: Facet::Repo,
                        value: repo.clone(),
                        count: *count,
                        under: Some(off),
                    });
                    let under: Vec<Row> = under.collect();
                    rows.push(Row::Value { facet, value: org, count, under: None });
                    rows.extend(under);
                }
                continue;
            }
            let lone = values.len() == 1 && values[0].0.is_empty() && !filters.is_off(facet, "");
            if values.is_empty() || lone {
                continue;
            }
            rows.push(Row::Head(section));
            let long = values.len() > SHORT + 1;
            let open = self.filter_open.contains(&section);
            let mut held = 0;
            for (at, (value, count)) in values.into_iter().enumerate() {
                if long && !open && at >= SHORT && !filters.is_off(facet, &value) {
                    held += 1;
                } else {
                    rows.push(Row::Value { facet, value, count, under: None });
                }
            }
            if long {
                rows.push(Row::More { section, held });
            }
        }
        rows
    }

    /// What the header's button says: `filter`, and what is narrowing the board.
    pub fn filter_label(&self) -> String {
        let mut parts = vec!["filter".to_string()];
        if self.filters.own_prs {
            parts.push("my prs".into());
        }
        if self.filters.off() > 0 {
            parts.push(format!("{} off", self.filters.off()));
        }
        parts.join(" \u{b7} ")
    }

    pub fn filters_narrowed(&self) -> bool {
        self.filters.own_prs || self.filters.off() > 0
    }

    /// Write what is off to the settings, one key for each facet.
    fn save_hidden(&mut self) {
        for facet in Facet::ALL {
            let key = format!("hidden.{}", facet.key());
            let off = self.filters.hidden.get(&facet).and_then(|off| serde_json::to_string(off).ok());
            if self.settings.get(&key) != off.as_deref() {
                self.settings.set(&key, off.as_deref());
            }
        }
    }

    /// What the settings say is off.
    pub fn saved_hidden(settings: &crate::settings::Settings) -> std::collections::BTreeMap<Facet, BTreeSet<String>> {
        let saved = Facet::ALL.into_iter().filter_map(|facet| {
            let off: BTreeSet<String> = serde_json::from_str(settings.get(&format!("hidden.{}", facet.key()))?).ok()?;
            (!off.is_empty()).then_some((facet, off))
        });
        saved.collect()
    }

    pub fn toggle_own_prs(&mut self) {
        self.filters.own_prs = !self.filters.own_prs;
        self.settings.set("ownPrs", Some(if self.filters.own_prs { "1" } else { "0" }));
    }

    pub fn toggle_value(&mut self, facet: Facet, value: &str) {
        self.filters.toggle(facet, value);
        self.save_hidden();
    }

    /// Show one value of a facet and nothing else of it. A repository brings its organization back.
    pub fn only_value(&mut self, facet: Facet, value: &str) {
        self.filters.only(&self.board, facet, value);
        if facet == Facet::Repo && self.filters.is_off(Facet::Org, owner(value)) {
            self.filters.toggle(Facet::Org, owner(value));
        }
        self.save_hidden();
    }

    /// Turn a whole section on, or off. Organizations going off take their repositories with them.
    fn set_section(&mut self, section: Section, on: bool) {
        let facet = section.facet();
        let all = self.filters.tally(&self.board, facet).into_iter().map(|row| row.0);
        self.filters.hide(facet, if on { Vec::new() } else { all.collect() });
        if section == Section::GitHub && on {
            self.filters.hide(Facet::Repo, []);
        }
        self.save_hidden();
    }

    pub fn clear_filters(&mut self) {
        self.filters.hidden.clear();
        self.save_hidden();
        if self.filters.own_prs {
            self.toggle_own_prs();
        }
    }

    /// What a click or enter on a row does. `only` is the option key.
    fn press_row(&mut self, row: &Row, only: bool) {
        match row {
            Row::Mine { .. } => self.toggle_own_prs(),
            Row::Value { facet, value, .. } if only => self.only_value(*facet, value),
            Row::Value { facet, value, .. } => self.toggle_value(*facet, value),
            Row::More { section, .. } => {
                if !self.filter_open.remove(section) {
                    self.filter_open.insert(*section);
                }
            }
            Row::Head(_) => {}
        }
        self.audio.play("press");
    }

    /// The menu owns the keys while it is open.
    pub fn filter_menu_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let rows = self.filter_rows();
        // The keys stop on every row but a section's heading.
        let step = |from: usize, by: isize| {
            let mut at = from;
            for _ in 0..rows.len() {
                at = (at as isize + by).rem_euclid(rows.len() as isize) as usize;
                if !matches!(rows[at], Row::Head(_)) {
                    break;
                }
            }
            at
        };
        let at = self.filter_at.min(rows.len() - 1);
        match stroke.key.as_str() {
            "escape" => self.filter_menu = false,
            "f" if stroke.modifiers.shift => self.filter_menu = false,
            "up" | "k" => self.filter_at = step(at, -1),
            "down" | "j" => self.filter_at = step(at, 1),
            "enter" | "space" => self.press_row(&rows[at], stroke.modifiers.alt),
            // `key_char` carries what was typed, so `/` works on any layout.
            _ if stroke.key_char.as_deref() == Some("/") || stroke.key == "/" => {
                return self.run(crate::menubar::Command::Find, cx);
            }
            _ => return,
        }
        self.filter_scroll.scroll_to_item(self.filter_at);
        self.audio.play("hover");
        cx.notify();
    }

    /// The header's button. Where it sits is kept, so the menu can hang under it.
    /// An open menu stays where it opened while the button's wording changes.
    pub fn filter_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let (anchor, open) = (self.filter_anchor.clone(), self.filter_menu);
        let button = self
            .button("filters", format!("{} \u{25be}", self.filter_label()))
            .when(self.filters_narrowed(), |b| b.text_color(p.accent_lt).border_color(mix(p.accent, BLACK, 0.3)))
            .tooltip(crate::overlay::tip("filter by organization, repository, team and more \u{2014} press F", p))
            .on_click(cx.listener(|view, _, _, cx| view.run(crate::menubar::Command::Filters, cx)));
        div().relative().child(button).child(
            gpui::canvas(
                move |bounds, _, _| {
                    if !open || anchor.get().size.width == px(0.) {
                        anchor.set(bounds);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }

    fn filter_row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let lit = at == self.filter_at;
        let pressed = row.clone();
        let line = |name: String| {
            div()
                .id(SharedString::from(name.clone()))
                .debug_selector(move || name)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(5.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(lit, |row| row.bg(mix(p.accent, CLEAR, 0.16)))
                .hover(|row| row.bg(mix(p.accent, CLEAR, 0.16)))
                .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                    view.filter_at = at;
                    view.press_row(&pressed, event.modifiers().alt);
                    cx.notify();
                }))
        };
        let check = |on: bool| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(13.))
                .rounded(px(3.))
                .border_1()
                .border_color(if on { p.accent } else { p.ink_faint })
                .when(on, |b| b.bg(mix(p.accent, CLEAR, 0.25)))
                .font_family(MONO)
                .text_size(px(9.))
                .text_color(p.accent_lt)
                .child(if on { "\u{2713}" } else { "" })
        };
        let label = |text: &str, on: bool| {
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .line_clamp(1)
                .text_ellipsis()
                .text_color(if on { p.ink } else { p.ink_faint })
                .child(SharedString::from(text.to_string()))
        };
        let tally = |count: usize| {
            div().flex_none().font_family(MONO).text_size(px(10.)).text_color(p.ink_faint).child(count.to_string())
        };
        match row {
            Row::Mine { count } => line("facet-mine".into())
                .child(check(self.filters.own_prs))
                .child(label("only tasks with a PR of mine", self.filters.own_prs))
                .child(tally(*count))
                .into_any_element(),
            Row::Head(section) => {
                let section = *section;
                let small = |id: String, text: &'static str, on: bool| {
                    term::tab_button(id, text)
                        .h(px(18.))
                        .px(px(6.))
                        .font_family(MONO)
                        .text_size(px(10.))
                        .text_color(p.ink_faint)
                        .hover(|b| b.text_color(p.accent_lt))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.set_section(section, on);
                            view.audio.play("press");
                            cx.notify();
                        }))
                };
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .mt(px(6.))
                    .pt(px(6.))
                    .px(px(8.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex_1()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(p.ink_faint)
                            .child(section.title()),
                    )
                    .child(small(format!("facet-all-{}", section.key()), "all", true))
                    .child(small(format!("facet-none-{}", section.key()), "none", false))
                    .into_any_element()
            }
            Row::Value { facet, value, count, under } => {
                let on = !self.filters.is_off(*facet, value);
                let name = facet.name(value);
                let shown = if under.is_some() { name.split_once('/').map_or(name, |(_, repo)| repo) } else { name };
                line(format!("facet-{}-{name}", facet.key()))
                    .when(under.is_some(), |row| row.pl(px(28.)))
                    .when(*under == Some(true), |row| row.opacity(0.4))
                    .child(check(on))
                    .child(label(shown, on))
                    .child(tally(*count))
                    .into_any_element()
            }
            Row::More { section, held } => {
                let text = if *held > 0 { format!("\u{25be} {held} more") } else { "\u{25b4} fewer".to_string() };
                line(format!("facet-more-{}", section.key()))
                    .pl(px(29.))
                    .font_family(MONO)
                    .text_size(px(10.))
                    .text_color(p.ink_faint)
                    .child(text)
                    .into_any_element()
            }
        }
    }

    pub fn filter_menu_layer(&self, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.filter_menu {
            return None;
        }
        let p = self.palette;
        // The menu hangs under its button. It moves left when the button is near
        // the edge, and its rows scroll when the window is shorter than it.
        let anchor = self.filter_anchor.get();
        let left = f32::from(anchor.left()).min(f32::from(viewport.width) - WIDTH - 8.).max(8.);
        let top = (f32::from(anchor.bottom()) + 6.).min(f32::from(viewport.height) - 160.).max(8.);
        let rows = self.filter_rows();
        let bare = rows.len() == 1;
        let rows: Vec<AnyElement> = rows.iter().enumerate().map(|(at, row)| self.filter_row(at, row, cx)).collect();
        let clear = self.filters_narrowed().then(|| {
            term::tab_button("filters-clear", "clear all")
                .h(px(20.))
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(p.accent_lt)
                .border_1()
                .border_color(mix(p.accent, BLACK, 0.3))
                .hover(|b| b.bg(mix(p.accent, CLEAR, 0.16)))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.clear_filters();
                    view.audio.play("press");
                    cx.notify();
                }))
        });
        let hint = |text: &'static str| {
            div().flex_none().px(px(8.)).py(px(5.)).text_size(px(10.)).text_color(p.ink_faint).child(text)
        };
        let body = div()
            .id("filter-menu")
            .debug_selector(|| "filter-menu".to_string())
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(WIDTH))
            .max_h(px(f32::from(viewport.height) - top - 8.))
            .flex()
            .flex_col()
            .p(px(5.))
            .rounded(px(p.radius + 1.))
            .border_1()
            .border_color(mix(p.accent, BLACK, 0.6))
            .bg(linear_gradient(180., linear_color_stop(p.card_hi, 0.), linear_color_stop(p.panel, 1.)))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            // A press inside the menu must not reach the shade behind it, which closes the menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .child(div().flex_1().child(crate::card::lettering("filters", 12., &p)))
                    .children(clear),
            )
            .child(
                div()
                    .id("filter-rows")
                    .debug_selector(|| "filter-rows".to_string())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.filter_scroll)
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .children(rows),
            )
            .when(bare, |menu| menu.child(hint("nothing on the board to filter by yet")))
            .child(
                hint("click turns one on or off \u{b7} \u{2325} click shows only that one")
                    .mt(px(4.))
                    .border_t_1()
                    .border_color(p.line),
            );
        let close = |view: &mut Self, _: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut Context<Self>| {
            view.filter_menu = false;
            cx.notify();
        };
        Some(
            div()
                .id("filter-shade")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(body)
                .into_any_element(),
        )
    }
}

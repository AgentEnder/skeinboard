//! Finding text: in the file on screen, and in every file at the version on screen.

use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

use gpui::assets::IconName;
use gpui::base::input::{MoveDown, MoveUp};
use gpui::component::Sizable as _;
use gpui::component::diff::{DiffFile, DiffSide};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::{
    AnyElement, App, Context, Entity, Focusable as _, HighlightStyle, ScrollStrategy, SharedString, StyledText,
    Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use regex::{Regex, RegexBuilder};
use skbd_ops::changes::{Hit, MOST_HITS, any_case};
use skbd_ops::comments::Side;

use super::{ReviewPane, tip};
use crate::card::MONO;
use crate::keys::shown;
use crate::theme::{CLEAR, mix};

/// The most matches marked in one file.
const MOST_FOUND: usize = 2000;
/// The fewest letters every file is searched for.
const LEAST: usize = 2;
/// How long typing rests before every file is searched.
const REST: Duration = Duration::from_millis(150);
/// The height of a line in the list of what was found.
const ROW: f32 = 21.;

/// One place in the file on screen that holds the text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Match {
    pub side: Side,
    pub line: usize,
    pub bytes: Range<usize>,
}

/// A box that was asked for. It gets the keyboard when the pane is next drawn.
struct Asked {
    everywhere: bool,
    /// What was selected, which the box starts with.
    text: Option<String>,
}

pub(super) struct Find {
    /// What the open file is searched for.
    words: Entity<InputState>,
    pub open: bool,
    pub found: Vec<Match>,
    pub at: Option<usize>,
    /// The line that the first match is looked for from.
    from: Option<(Side, usize)>,
    /// What every file is searched for.
    everywhere: Entity<InputState>,
    asked: Option<Asked>,
    list: UniformListScrollHandle,
    _heard: [Subscription; 2],
}

/// What was looked for in the whole repository.
pub(super) struct Search {
    pub name: String,
    /// Only whole words count, as for a name that was pressed.
    pub word: bool,
    pub busy: bool,
    pub hits: Vec<Hit>,
    /// The hit that enter opens.
    pub at: usize,
}

/// A line of the list: a file's path, or a hit in it.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Hit(usize),
}

/// Each file's hits under its path.
fn rows(hits: &[Hit]) -> Vec<Row> {
    let mut out = Vec::new();
    for (at, hit) in hits.iter().enumerate() {
        if at == 0 || hits[at - 1].path != hit.path {
            out.push(Row::File(at));
        }
        out.push(Row::Hit(at));
    }
    out
}

fn pattern(text: &str) -> Option<Regex> {
    let escaped = regex::escape(text);
    (!text.is_empty()).then(|| RegexBuilder::new(&escaped).case_insensitive(any_case(text)).build().ok())?
}

/// Where a file's changes hold the text, from the top down.
fn found_in(file: &DiffFile, text: &str) -> Vec<Match> {
    let Some(pattern) = pattern(text) else { return Vec::new() };
    let lines = file.source_lines().flat_map(|(at, line)| {
        let side = if at.side() == DiffSide::Original { Side::Old } else { Side::New };
        let ranges: Vec<_> = pattern.find_iter(line).map(|found| found.range()).collect();
        ranges.into_iter().map(move |bytes| Match { side, line: at.line(), bytes })
    });
    lines.take(MOST_FOUND).collect()
}

impl Find {
    pub fn new(window: &mut Window, cx: &mut Context<ReviewPane>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("find in this file"));
        let everywhere = cx.new(|cx| InputState::new(window, cx).placeholder("find in every file"));
        let heard = [
            cx.subscribe(&words, |pane, _, event: &InputEvent, cx| match event {
                InputEvent::Change => pane.find_typed(cx),
                InputEvent::PressEnter { shift, .. } => pane.find_next(!shift, cx),
                _ => {}
            }),
            cx.subscribe(&everywhere, |pane, _, event: &InputEvent, cx| match event {
                InputEvent::Change => pane.search_typed(cx),
                InputEvent::PressEnter { .. } => pane.open_hit(None, cx),
                _ => {}
            }),
        ];
        Self {
            words,
            open: false,
            found: Vec::new(),
            at: None,
            from: None,
            everywhere,
            asked: None,
            list: UniformListScrollHandle::new(),
            _heard: heard,
        }
    }

    #[cfg(feature = "pictures")]
    pub fn type_in(&self, everywhere: bool, text: &str, window: &mut Window, cx: &mut App) {
        let state = if everywhere { &self.everywhere } else { &self.words };
        state.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx);
            cx.emit(InputEvent::Change);
        });
    }

    /// Whether one of the two boxes has the keyboard.
    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        [&self.words, &self.everywhere].iter().any(|state| state.read(cx).focus_handle(cx).is_focused(window))
    }
}

impl ReviewPane {
    /// Open the box that searches the file on screen, or the one that searches every file.
    pub(crate) fn ask_find(&mut self, everywhere: bool, cx: &mut Context<Self>) {
        if self.sheet.is_some() {
            return;
        }
        let state = self.shown().and_then(|shown| shown.state.clone());
        let text = state.map(|state| state.read(cx).selected_text(cx));
        let text = text.map(|text| text.trim_end_matches('\n').to_string());
        let text = text.filter(|text| !text.trim().is_empty() && !text.contains('\n'));
        self.find.asked = Some(Asked { everywhere, text });
        cx.notify();
    }

    /// Give the box that was asked for the keyboard.
    pub(super) fn tend_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Asked { everywhere, text }) = self.find.asked.take() else { return };
        let state = if everywhere { &self.find.everywhere } else { &self.find.words }.clone();
        state.update(cx, |state, cx| {
            if let Some(text) = text {
                state.set_value(text, window, cx);
            }
            window.focus(&state.focus_handle(cx), cx);
            state.select_all(window, cx);
        });
        if everywhere {
            self.search_typed(cx);
        } else {
            self.find.from = self.top(cx);
            self.find.open = true;
            self.find_typed(cx);
        }
    }

    /// Close whichever box has the keyboard. `false` when neither does.
    pub(super) fn leave_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.find.typing(window, cx) {
            return false;
        }
        if self.find.words.read(cx).focus_handle(cx).is_focused(window) {
            self.close_find(cx);
        } else {
            self.close_search(cx);
        }
        window.focus(&self.focus.clone(), cx);
        true
    }

    pub(super) fn close_find(&mut self, cx: &mut Context<Self>) -> bool {
        let was = std::mem::take(&mut self.find.open);
        self.left_box |= was;
        self.refind(cx);
        was
    }

    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.source.search.take().is_some();
        self.left_box |= was;
        self.refind(cx);
        was
    }

    // --- in the open file ---------------------------------------------------

    /// The text marked in the file on screen.
    fn sought(&self, cx: &App) -> String {
        match &self.source.search {
            _ if self.find.open => self.find.words.read(cx).value().to_string(),
            Some(search) if !search.word && search.name.chars().count() >= LEAST => search.name.clone(),
            _ => String::new(),
        }
    }

    /// Look through the file on screen again, from the same line.
    pub(super) fn refind(&mut self, cx: &mut Context<Self>) {
        let text = self.sought(cx);
        let file = self.shown().and_then(|shown| shown.page.file.as_ref().ok());
        let found = file.map(|file| found_in(file, &text)).unwrap_or_default();
        let after = |(side, line)| found.iter().position(|one| one.side == side && one.line >= line);
        self.find.at = self.find.from.filter(|_| !found.is_empty()).map(|from| after(from).unwrap_or(0));
        self.find.found = found;
        cx.notify();
    }

    /// Look through a file that is coming on screen, from the line it opens at.
    pub(super) fn refind_from(&mut self, line: Option<(Side, usize)>, cx: &mut Context<Self>) {
        self.find.from = line;
        self.refind(cx);
    }

    fn find_typed(&mut self, cx: &mut Context<Self>) {
        self.find.from.get_or_insert((Side::New, 1));
        self.refind(cx);
        self.show_match(cx);
    }

    pub(super) fn find_next(&mut self, next: bool, cx: &mut Context<Self>) {
        let many = self.find.found.len();
        if many == 0 {
            return;
        }
        self.find.at = Some(match self.find.at {
            Some(at) if next => (at + 1) % many,
            Some(at) => (at + many - 1) % many,
            None if next => 0,
            None => many - 1,
        });
        self.show_match(cx);
    }

    fn show_match(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(at) = self.find.at.and_then(|at| self.find.found.get(at)) else { return };
        let line = Some((at.side, at.line));
        self.find.from = line;
        self.source.goal = line;
        self.reach_goal(cx);
    }

    /// The box over the source.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        if !self.find.open {
            return None;
        }
        let many = self.find.found.len();
        let more = if many == MOST_FOUND { "+" } else { "" };
        let count = match self.find.at {
            _ if self.find.words.read(cx).value().is_empty() => String::new(),
            _ if many == 0 => "no matches".to_string(),
            Some(at) => format!("{} of {many}{more}", at + 1),
            None => format!("{many}{more} found"),
        };
        let step = |name: &str, icon, next: bool, about: &str, cx: &mut Context<Self>| {
            self.sign(name, icon)
                .tooltip(tip(shown(about)))
                .on_click(cx.listener(move |pane, _, _, cx| pane.find_next(next, cx)))
        };
        Some(
            div()
                .debug_selector(|| "pane-find-bar".to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(self.find_box("pane-find-box", &self.find.words))
                .child(
                    div()
                        .debug_selector(|| "pane-find-count".to_string())
                        .flex_none()
                        .min_w(px(76.))
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(if many == 0 { p.ink_faint } else { p.ink_dim })
                        .child(SharedString::from(count)),
                )
                .child(step("find-last", IconName::ArrowUp, false, "last match (\u{21e7}\u{2318}G)", cx))
                .child(step("find-next", IconName::ArrowDown, true, "next match (\u{2318}G)", cx))
                .child(self.sign("find-close", IconName::X).on_click(cx.listener(|pane, _, _, cx| {
                    pane.close_find(cx);
                })))
                .into_any_element(),
        )
    }

    fn find_box(&self, name: &'static str, words: &Entity<InputState>) -> gpui::Div {
        let p = self.palette;
        div()
            .debug_selector(move || name.to_string())
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(7.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.line)
            .bg(p.bg)
            .child(div().flex_none().text_color(p.ink_faint).child(crate::kit::sign(IconName::Search, 12.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(words).xsmall().appearance(false).text_size(px(12.)).px_0().py_0().h(px(18.))),
            )
    }

    // --- in every file ------------------------------------------------------

    fn search_typed(&mut self, cx: &mut Context<Self>) {
        let text = self.find.everywhere.read(cx).value().to_string();
        let same = self.source.search.as_ref().is_some_and(|search| !search.word && search.name == text);
        if !same {
            self.search(text, false, cx);
        }
    }

    /// Search the whole repository at the version on screen.
    pub(super) fn search(&mut self, name: String, word: bool, cx: &mut Context<Self>) {
        let Some(look) = self.reading.as_ref().and_then(|reading| reading.look.as_ref()) else { return };
        let (span, first): (_, HashSet<String>) =
            (look.span.clone(), look.files.iter().map(|file| file.path.clone()).collect());
        let enough = word || name.trim().chars().count() >= LEAST;
        // What was found before stays until there is something to put in its place.
        let old = self.source.search.take().filter(|old| enough && old.word == word);
        let hits = old.map(|old| old.hits).unwrap_or_default();
        self.source.search = Some(Search { name: name.clone(), word, busy: enough, hits, at: 0 });
        self.refind(cx);
        if !enough {
            return;
        }
        cx.spawn(async move |this, cx| {
            let wanted = |pane: &Self| {
                pane.source.search.as_ref().is_some_and(|search| search.name == name && search.word == word)
            };
            if !word {
                cx.background_executor().timer(REST).await;
                if !this.read_with(cx, |pane, _| wanted(pane)).unwrap_or(false) {
                    return;
                }
            }
            let text = name.clone();
            let found = cx.background_executor().spawn(async move { span.search(&text, word, &first) }).await;
            this.update(cx, |pane, cx| {
                if !wanted(pane) {
                    return;
                }
                let Some(search) = pane.source.search.as_mut() else { return };
                (search.busy, search.at) = (false, 0);
                match found {
                    Ok(hits) => search.hits = hits,
                    Err(err) => {
                        search.hits.clear();
                        pane.failure = Some(err.to_string());
                    }
                }
                pane.find.list.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_hit(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(search) = &mut self.source.search else { return };
        search.at = search.at.saturating_add_signed(by).min(search.hits.len().saturating_sub(1));
        let row = rows(&search.hits).iter().position(|row| matches!(row, Row::Hit(at) if *at == search.at));
        if let Some(row) = row {
            // The first hit of a file brings the file's path with it.
            self.find.list.scroll_to_item(row.saturating_sub(1), ScrollStrategy::Nearest);
            self.find.list.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Go to a hit, or to the one that is lit.
    fn open_hit(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(search) = &mut self.source.search else { return };
        search.at = at.unwrap_or(search.at);
        let Some(hit) = search.hits.get(search.at).cloned() else { return };
        // A name that was pressed is looked up once. A text is gone through.
        if search.word {
            self.source.search = None;
        }
        self.open_file(&hit.path, Some(hit.line), cx);
    }

    /// What was found in every file, under the source.
    pub(super) fn search_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let search = self.source.search.as_ref()?;
        let many = search.hits.len();
        let files = search.hits.iter().map(|hit| hit.path.as_str()).collect::<HashSet<_>>().len();
        let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
        let count = match many {
            0 => String::new(),
            MOST_HITS => format!("the first {many} lines"),
            _ => format!("{} in {}", plural(many, "line"), plural(files, "file")),
        };
        let short = !search.word && search.name.trim().chars().count() < LEAST;
        let quiet = |child: AnyElement| {
            div().p(px(10.)).text_size(px(12.)).text_color(p.ink_faint).child(child).into_any_element()
        };
        let body = if many > 0 {
            let lines = rows(&search.hits);
            uniform_list(
                "pane-hits",
                lines.len(),
                cx.processor(move |pane, range: Range<usize>, _, cx| {
                    lines[range].iter().filter_map(|row| pane.found_row(*row, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.find.list)
            .size_full()
            .into_any_element()
        } else if search.busy {
            quiet(crate::throb::spinner(p.ink_dim).into_any_element())
        } else {
            quiet(div().children((!short).then_some("no matches")).into_any_element())
        };
        let what = if search.word {
            div().flex_1().font_family(MONO).child(SharedString::from(search.name.clone()))
        } else {
            self.find_box("pane-search-box", &self.find.everywhere)
        };
        Some(
            div()
                .debug_selector(|| "pane-search".to_string())
                .flex()
                .flex_col()
                .flex_none()
                .h(px(270.))
                .border_t_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(12.))
                        // A box of one line has no use for these keys, and the list has.
                        .capture_action(cx.listener(|pane, _: &MoveUp, _, cx| {
                            pane.move_hit(-1, cx);
                            cx.stop_propagation();
                        }))
                        .capture_action(cx.listener(|pane, _: &MoveDown, _, cx| {
                            pane.move_hit(1, cx);
                            cx.stop_propagation();
                        }))
                        .child(what)
                        .child(
                            div()
                                .flex_none()
                                .font_family(MONO)
                                .text_size(px(11.))
                                .text_color(p.ink_dim)
                                .child(SharedString::from(count)),
                        )
                        .child(self.sign("search-close", IconName::X).on_click(cx.listener(|pane, _, _, cx| {
                            pane.close_search(cx);
                        }))),
                )
                .child(div().flex_1().min_h(px(0.)).pb(px(4.)).child(body))
                .into_any_element(),
        )
    }

    fn found_row(&self, row: Row, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let search = self.source.search.as_ref()?;
        let line = || {
            div()
                .flex()
                .w_full()
                .h(px(ROW))
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .font_family(MONO)
                .text_size(px(11.))
        };
        let at = match row {
            Row::File(at) => {
                let path = &search.hits.get(at)?.path;
                let changed = self.reading.as_ref().is_some_and(|reading| reading.file(path).is_some());
                return Some(
                    line()
                        .text_color(if changed { p.accent_lt } else { p.ink_dim })
                        .child(div().min_w(px(0.)).truncate().child(SharedString::from(path.clone())))
                        .children(changed.then(|| div().flex_none().text_color(p.ink_faint).child("changed")))
                        .into_any_element(),
                );
            }
            Row::Hit(at) => at,
        };
        let hit = search.hits.get(at)?;
        let mark = HighlightStyle { background_color: Some(mix(p.accent, CLEAR, 0.4).into()), ..Default::default() };
        let marks: Vec<_> = pattern(&search.name)
            .map(|pattern| pattern.find_iter(&hit.text).map(|found| (found.range(), mark)).collect())
            .unwrap_or_default();
        Some(
            line()
                .id(("pane-hit", at))
                .debug_selector(move || format!("pane-hit-{at}"))
                .cursor_pointer()
                .when(at == search.at, |row| row.bg(p.card_hi))
                .hover(|row| row.bg(p.card_hi))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .w(px(40.))
                        .justify_end()
                        .text_color(p.ink_faint)
                        .child(SharedString::from(hit.line.to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(StyledText::new(SharedString::from(hit.text.clone())).with_highlights(marks)),
                )
                .children(hit.defines.then(|| div().flex_none().text_color(p.good).child("definition")))
                .on_click(cx.listener(move |pane, _, _, cx| pane.open_hit(Some(at), cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_run_down_the_diff_and_a_capital_makes_case_count() {
        let patch = "--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n one Two\n-old two two\n+new two\n end\n";
        let file = DiffFile::parse(patch).unwrap().remove(0);
        let places = |text: &str| -> Vec<(Side, usize, usize)> {
            found_in(&file, text).into_iter().map(|one| (one.side, one.line, one.bytes.start)).collect()
        };
        assert_eq!(places("two"), [(Side::New, 1, 4), (Side::Old, 2, 4), (Side::Old, 2, 8), (Side::New, 2, 4)]);
        assert_eq!(places("Two"), [(Side::New, 1, 4)]);
        assert_eq!(places("t.o"), [], "the text is not a pattern");
        assert_eq!(places(""), []);
    }
}

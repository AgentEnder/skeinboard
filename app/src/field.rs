//! A text box the kit draws and edits.
//!
//! The kit's input needs a window to be made, and the forms that hold a box
//! open without one. So a [`Field`] starts as its text alone, and the board
//! gives it a control when it first has the keyboard. The text is copied
//! back on every edit, so reading a field never needs the control.

use gpui::component::input::{Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState};
use gpui::{AnyElement, Context, Entity, EntityId, FocusHandle, Focusable, Subscription, Window, div, prelude::*, px};

use crate::BoardView;

/// The most rows a box grows to before it scrolls.
const ROWS: usize = 14;

enum Control {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    Code(Entity<EditorState>),
}

#[derive(Default)]
pub struct Field {
    text: String,
    /// One line, where enter belongs to the form around it.
    line: bool,
    /// A code editor over a file of markdown, which fills the space it is given.
    code: bool,
    /// What an empty box asks for.
    hint: &'static str,
    /// `text` was set from outside and the control has yet to be told.
    stale: bool,
    control: Option<(Control, Subscription)>,
}

impl Field {
    /// A box of many lines, holding `text`.
    pub fn area(text: &str) -> Self {
        Field { text: text.to_string(), ..Field::default() }
    }

    /// Say in the empty box what goes in it.
    pub fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }

    pub fn code(text: &str) -> Self {
        Field { text: text.to_string(), code: true, ..Field::default() }
    }

    pub fn line(text: &str) -> Self {
        Field { text: text.to_string(), line: true, ..Field::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn set(&mut self, text: &str) {
        if self.text != text {
            self.text = text.to_string();
            self.stale = true;
        }
    }

    pub fn id(&self) -> Option<EntityId> {
        self.control.as_ref().map(|(control, _)| match control {
            Control::Line(state) => state.entity_id(),
            Control::Area(state) => state.entity_id(),
            Control::Code(state) => state.entity_id(),
        })
    }

    pub fn focus_handle(&self, cx: &gpui::App) -> Option<FocusHandle> {
        self.control.as_ref().map(|(control, _)| match control {
            Control::Line(state) => state.read(cx).focus_handle(cx),
            Control::Area(state) => state.read(cx).focus_handle(cx),
            Control::Code(state) => state.read(cx).focus_handle(cx),
        })
    }

    /// Put `text` where the cursor is, over whatever is selected.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<BoardView>) {
        match self.control.as_ref().map(|(control, _)| control) {
            Some(Control::Line(state)) => {
                self.text = state.update(cx, |state, cx| {
                    state.replace(text.to_string(), window, cx);
                    state.value().to_string()
                })
            }
            Some(Control::Area(state)) => {
                self.text = state.update(cx, |state, cx| {
                    state.replace(text.to_string(), window, cx);
                    state.value().to_string()
                })
            }
            Some(Control::Code(state)) => {
                self.text = state.update(cx, |state, cx| {
                    state.replace(text.to_string(), window, cx);
                    state.value().to_string()
                })
            }
            None => self.set(&format!("{}{text}", self.text)),
        }
    }

    /// Make the control if there is none, and bring it in step with the text.
    pub fn wake(&mut self, window: &mut Window, cx: &mut Context<BoardView>) {
        let heard =
            |view: &mut BoardView, id: EntityId, text: String, event: &InputEvent, cx: &mut Context<BoardView>| {
                #[cfg(test)]
                if matches!(event, InputEvent::Focus) {
                    view.caret_starts += 1;
                }
                if matches!(event, InputEvent::Change) {
                    view.field_edited(id, text, cx);
                }
            };
        if self.control.is_none() {
            let hint = self.hint;
            self.control = Some(if self.code {
                let state =
                    cx.new(|cx| EditorState::new(window, cx).language("markdown").line_number(true).soft_wrap(true));
                let sub = cx.subscribe_in(&state, window, move |view, state, event: &InputEvent, _, cx| {
                    heard(view, state.entity_id(), state.read(cx).value().to_string(), event, cx)
                });
                (Control::Code(state), sub)
            } else if self.line {
                let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                let sub = cx.subscribe_in(&state, window, move |view, state, event: &InputEvent, _, cx| {
                    heard(view, state.entity_id(), state.read(cx).value().to_string(), event, cx)
                });
                (Control::Line(state), sub)
            } else {
                let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, ROWS).placeholder(hint));
                let sub = cx.subscribe_in(&state, window, move |view, state, event: &InputEvent, _, cx| {
                    heard(view, state.entity_id(), state.read(cx).value().to_string(), event, cx)
                });
                (Control::Area(state), sub)
            });
            self.stale = !self.text.is_empty();
        }
        if std::mem::take(&mut self.stale) {
            // Text put in from outside leaves the cursor at its end, where typing carries on.
            let (text, end) = (self.text.clone(), self.text.len());
            match self.control.as_ref().map(|(control, _)| control) {
                Some(Control::Line(state)) => state.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                    state.set_selected_range(end..end, cx);
                }),
                Some(Control::Area(state)) => state.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                    state.set_selected_range(end..end, cx);
                }),
                // A file opens at its top.
                Some(Control::Code(state)) => state.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                    state.set_selected_range(0..0, cx);
                }),
                None => {}
            }
        }
    }

    /// An edit the control reported.
    pub fn heard(&mut self, text: String) {
        self.text = text;
        self.stale = false;
    }

    /// The box, drawn bare so the form around it frames it. `name` is its test selector.
    pub fn lines(&self, name: &'static str) -> Vec<AnyElement> {
        let bare = div().debug_selector(move || name.to_string()).w_full();
        let drawn = match self.control.as_ref().map(|(control, _)| control) {
            Some(Control::Line(state)) => {
                bare.child(Input::new(state).appearance(false).text_size(px(13.)).px_0().py_0().h(px(19.)))
            }
            Some(Control::Area(state)) => bare.child(Textarea::new(state).appearance(false).text_size(px(13.))),
            Some(Control::Code(state)) => bare.h_full().child(Editor::new(state).h(gpui::relative(1.))),
            None if self.text.is_empty() => bare.child(div().text_size(px(13.)).opacity(0.5).child(self.hint)),
            None => bare.child(gpui::SharedString::from(self.text.clone())),
        };
        vec![drawn.into_any_element()]
    }
}

/// What a key that reached the form means to its box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Typed {
    /// The box took it, or it means nothing here.
    Edited,
    /// Cmd-enter.
    Submit,
    /// Escape.
    Cancel,
}

/// The box edits itself. Only the keys that end typing come up to the form.
pub fn key(event: &gpui::KeyDownEvent) -> Typed {
    let stroke = &event.keystroke;
    match stroke.key.as_str() {
        "escape" => Typed::Cancel,
        "enter" if crate::keys::held(&stroke.modifiers) => Typed::Submit,
        _ => Typed::Edited,
    }
}

/// The form whose box has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Holder {
    Ask,
    Launch,
    Note,
    Review,
    Rename,
    /// A link being added to the open task.
    AddLink,
    Close,
    NewTask,
    WorkIn,
    Config,
    Say,
    Filter,
    /// A block of the draft being read.
    Draft,
    /// The Slack draft, which holds links as well as text.
    Compose,
    /// The address a link in the Slack draft goes to.
    Link,
}

impl BoardView {
    /// The same order the keys are handed out in.
    fn holder(&self) -> Option<Holder> {
        let naming = self.adding.as_ref().is_some_and(|adding| adding.naming);
        let launch = (!naming).then_some(Holder::Launch);
        if self.renaming.is_some() {
            return Some(Holder::Rename);
        }
        if self.linking_now() {
            return Some(Holder::AddLink);
        }
        if self.answering.is_some() && self.detail.is_some() {
            return Some(Holder::Ask);
        }
        if self.launching.is_some() && self.detail_tab.is_some() {
            return launch;
        }
        let reading = self.reading_now().filter(|_| self.draft_has_keys());
        if self.detail_tab.is_some() && reading.is_none() {
            return None;
        }
        if let Some(composer) = &self.composing {
            return Some(if composer.linking.is_some() { Holder::Link } else { Holder::Compose });
        }
        if let Some(reading) = reading {
            let edits = reading.editing.is_some().then_some(Holder::Draft);
            return if reading.writing.is_some() { Some(Holder::Note) } else { edits };
        }
        if self.reviewing.is_some() {
            return Some(Holder::Review);
        }
        if self.closing.is_some() {
            return Some(Holder::Close);
        }
        if self.launching.is_some() {
            return launch;
        }
        if self.choosing.is_some() {
            return None;
        }
        if let Some(new) = &self.creating {
            return (!new.on_repos).then_some(Holder::NewTask);
        }
        if let Some(ask) = &self.working_in {
            return (ask.on == crate::workin::On::Say).then_some(Holder::WorkIn);
        }
        if let Some(config) = &self.configuring {
            return config.editing.is_some().then_some(Holder::Config);
        }
        if self.filter_menu || self.detail.is_some() {
            return None;
        }
        if self.inbox && self.inbox_typing {
            return Some(Holder::Say);
        }
        self.filtering.then_some(Holder::Filter)
    }

    fn held(&mut self, holder: Holder) -> Option<&mut Field> {
        match holder {
            Holder::Ask => {
                let (id, n) = self.answering.clone()?;
                self.asks.iter_mut().find(|asking| asking.ask.id == id)?.typed.get_mut(n)
            }
            Holder::Launch => self.launching.as_mut().map(|(_, field)| field),
            Holder::Note => self.reading_mut()?.writing.as_mut().map(|writing| &mut writing.draft),
            Holder::Review => self.reviewing.as_mut(),
            Holder::Rename => self.renaming.as_mut().map(|(_, field)| field),
            Holder::AddLink => self.linking.as_mut().map(|linking| &mut linking.draft),
            Holder::Close => self.closing.as_mut().map(|closing| &mut closing.draft),
            Holder::NewTask => self.creating.as_mut().map(|new| &mut new.draft),
            Holder::WorkIn => self.working_in.as_mut().map(|ask| &mut ask.say),
            Holder::Config => self.configuring.as_mut()?.editing.as_mut().map(|(_, field)| field),
            Holder::Say => Some(&mut self.inbox_say),
            Holder::Filter => Some(&mut self.filter_draft),
            Holder::Draft => self.reading_mut()?.editing.as_mut().map(|editing| &mut editing.draft),
            Holder::Compose => None,
            Holder::Link => self.composing.as_mut().and_then(|composer| composer.linking.as_mut()),
        }
    }

    fn fields(&mut self) -> impl Iterator<Item = &mut Field> {
        let asked = self.asks.iter_mut().flat_map(|asking| asking.typed.iter_mut());
        let notes = self.drafts.iter_mut().flat_map(|draft| {
            let writing = draft.writing.as_mut().map(|writing| &mut writing.draft);
            writing.into_iter().chain(draft.editing.as_mut().map(|editing| &mut editing.draft))
        });
        asked
            .chain(notes)
            .chain(self.launching.as_mut().map(|(_, field)| field))
            .chain(self.reviewing.as_mut())
            .chain(self.renaming.as_mut().map(|(_, field)| field))
            .chain(self.linking.as_mut().map(|linking| &mut linking.draft))
            .chain(self.closing.as_mut().map(|closing| &mut closing.draft))
            .chain(self.creating.as_mut().map(|new| &mut new.draft))
            .chain(self.working_in.as_mut().map(|ask| &mut ask.say))
            .chain(self.configuring.as_mut().and_then(|config| config.editing.as_mut()).map(|(_, field)| field))
            .chain(self.composing.as_mut().and_then(|composer| composer.linking.as_mut()))
            .chain([&mut self.inbox_say, &mut self.filter_draft])
    }

    /// The control `id` was edited, and now holds `text`.
    pub fn field_edited(&mut self, id: EntityId, text: String, cx: &mut Context<Self>) {
        if let Some(field) = self.fields().find(|field| field.id() == Some(id)) {
            field.heard(text);
        }
        if self.filter_draft.id() == Some(id) {
            self.filters.text = self.filter_draft.text().to_string();
        }
        if let Some(new) = self.creating.as_mut() {
            new.error = None;
        }
        cx.notify();
    }

    /// Give the keyboard to the box that should have it, and take it back when no box does.
    pub fn tend_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let holder = self.holder();
        if holder == Some(Holder::Filter) {
            let text = self.filters.text.clone();
            self.filter_draft.set(&text);
        }
        let before = self.fielded;
        let board =
            self.focus.is_focused(window) || self.sheet_focus.is_focused(window) || window.focused(cx).is_none();
        let held = match holder {
            Some(Holder::Compose) => self.composing.as_mut().and_then(|composer| {
                composer.draft.wake(window, cx);
                composer.draft.id().zip(composer.draft.focus_handle(cx))
            }),
            Some(holder) => self.held(holder).and_then(|field| {
                field.wake(window, cx);
                field.id().zip(field.focus_handle(cx))
            }),
            None => None,
        };
        let Some((id, handle)) = held else {
            self.fielding = None;
            self.fielded = None;
            self.refocus |= before.is_some();
            return;
        };
        // A box made in this frame takes focus in the next. The kit starts the caret when the box
        // hears that it gained focus, and it only listens from the frame after it is made.
        if before != Some(id) && self.fielding.replace(id) != Some(id) {
            cx.defer_in(window, |_, _, cx| cx.notify());
            return;
        }
        self.fielding = None;
        if board || before != Some(id) {
            window.focus(&handle, cx);
        }
        self.fielded = Some(id);
        self.refocus = false;
    }

    /// Tab moves between the parts of two forms, so it is theirs before it is the box's.
    pub fn form_takes_tab(&self) -> bool {
        match self.holder() {
            Some(Holder::Launch) => self.adding.is_some(),
            Some(Holder::WorkIn | Holder::NewTask) => true,
            _ => false,
        }
    }

    /// A paste the form lays out its own way. `false` leaves it to the box.
    pub fn form_pastes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let holder = self.holder();
        if !matches!(holder, Some(Holder::Review | Holder::Filter)) {
            return false;
        }
        let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) else { return true };
        if holder == Some(Holder::Filter) {
            // The filter is one line, so a paste keeps its first.
            let first = pasted.lines().next().unwrap_or("").to_string();
            self.filter_draft.insert(&first, window, cx);
            self.filters.text = self.filter_draft.text().to_string();
        } else if let Some(field) = self.reviewing.as_mut() {
            // Each link pasted lands on a line of its own.
            let links = pasted.split_whitespace().collect::<Vec<_>>().join("\n");
            let mid_line = !field.text().is_empty() && !field.text().ends_with('\n');
            field.insert(&if mid_line { format!("\n{links}") } else { links }, window, cx);
        }
        true
    }
}

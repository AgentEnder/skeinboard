//! One terminal as the board sees it: the bytes the daemon streams, read into
//! a grid of cells that can be drawn.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use gpui::Rgba;
use skbd_daemon_client::daemon::{Client, Event, Request, Sender, TermInfo, decode, encode};

use super::keys::{Mode, Tracking};

/// How many lines of history a terminal keeps to scroll back through.
const HISTORY: usize = 10_000;

#[derive(Clone, Copy)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the terminal wants sent back to its program, such as the answer to
/// "where is the cursor". Collected while bytes are read and sent afterwards.
#[derive(Clone, Default)]
struct Answers(Arc<Mutex<Vec<u8>>>);

impl EventListener for Answers {
    fn send_event(&self, event: TermEvent) {
        if let TermEvent::PtyWrite(text) = event {
            lock(&self.0).extend_from_slice(text.as_bytes());
        }
    }
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Screen {
    term: Term<Answers>,
    parser: Processor,
    size: Size,
}

/// The colours a terminal is drawn in: the two the theme gives, and the
/// sixteen a program names by number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub fg: Rgba,
    pub bg: Rgba,
    pub cursor: Rgba,
    /// The ground behind selected text.
    pub selected: Rgba,
    pub ansi: [Rgba; 16],
}

const fn rgb(hex: u32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.,
        g: ((hex >> 8) & 0xff) as f32 / 255.,
        b: (hex & 0xff) as f32 / 255.,
        a: 1.,
    }
}

impl Colors {
    /// A dark set that reads on the board's panels, around the theme's own ink and ground.
    pub fn on(fg: Rgba, bg: Rgba, cursor: Rgba) -> Self {
        let part = |a: f32, b: f32| a * 0.3 + b * 0.7;
        Colors {
            fg,
            bg,
            cursor,
            selected: Rgba { r: part(cursor.r, bg.r), g: part(cursor.g, bg.g), b: part(cursor.b, bg.b), a: 1. },
            ansi: [
                rgb(0x1d2233),
                rgb(0xf0606a),
                rgb(0x6fd08c),
                rgb(0xe8c264),
                rgb(0x6ea8f7),
                rgb(0xc48bf0),
                rgb(0x5fd0d6),
                rgb(0xc9d1e4),
                rgb(0x55607d),
                rgb(0xff8a92),
                rgb(0x97e6ae),
                rgb(0xf5d98c),
                rgb(0x9cc4ff),
                rgb(0xdcb2ff),
                rgb(0x8fe6ea),
                rgb(0xf4f6fb),
            ],
        }
    }

    /// One of the 256 colours a program picks by number.
    fn indexed(&self, at: u8) -> Rgba {
        match at {
            0..=15 => self.ansi[at as usize],
            // A 6 by 6 by 6 cube of colour, then 24 greys.
            16..=231 => {
                let at = at - 16;
                let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n as u32 };
                let (r, g, b) = (level(at / 36), level(at / 6 % 6), level(at % 6));
                rgb(r << 16 | g << 8 | b)
            }
            232..=255 => {
                let grey = 8 + 10 * (at - 232) as u32;
                rgb(grey << 16 | grey << 8 | grey)
            }
        }
    }

    fn named(&self, name: NamedColor) -> Rgba {
        let dim = |c: Rgba| Rgba { r: c.r * 0.66, g: c.g * 0.66, b: c.b * 0.66, a: c.a };
        match name {
            NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
            NamedColor::DimForeground => dim(self.fg),
            NamedColor::Background => self.bg,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimBlack
            | NamedColor::DimRed
            | NamedColor::DimGreen
            | NamedColor::DimYellow
            | NamedColor::DimBlue
            | NamedColor::DimMagenta
            | NamedColor::DimCyan
            | NamedColor::DimWhite => dim(self.ansi[name as usize - NamedColor::DimBlack as usize]),
            other => self.ansi[(other as usize).min(15)],
        }
    }

    /// The colour a cell asks for. `set` holds the ones a program redefined.
    fn of(&self, color: Color, set: &alacritty_terminal::term::color::Colors) -> Rgba {
        let from = |c: Rgb| Rgba { r: c.r as f32 / 255., g: c.g as f32 / 255., b: c.b as f32 / 255., a: 1. };
        match color {
            Color::Spec(c) => from(c),
            Color::Named(name) => set[name].map_or_else(|| self.named(name), from),
            Color::Indexed(at) => set[at as usize].map_or_else(|| self.indexed(at), from),
        }
    }
}

/// A stretch of cells on one row that are drawn alike.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: usize,
    /// How many columns it covers. A wide character covers two.
    pub cols: usize,
    pub text: String,
    pub fg: Rgba,
    /// `None` when it is the terminal's own ground, which is already painted.
    pub bg: Option<Rgba>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// Where the cursor is and how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    /// A bar or an underline when the program asked for one. A block otherwise.
    pub shape: CursorShape,
}

/// Everything needed to draw a terminal once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub cols: usize,
    pub rows: usize,
    pub lines: Vec<Vec<Run>>,
    pub cursor: Option<Cursor>,
    /// How many lines up from the newest the view is scrolled.
    pub scrolled: usize,
}

/// A terminal's grid, and the connection that feeds it.
pub struct Session {
    pub term: String,
    screen: Mutex<Screen>,
    answers: Answers,
    out: Mutex<Option<Sender>>,
    /// Whether the program has been made to draw itself since the last attach.
    drawn: AtomicBool,
    /// What has been sent to the program, for a test to read.
    #[cfg(test)]
    pub typed: Mutex<Vec<u8>>,
}

impl Session {
    pub fn new(term: &str, cols: usize, rows: usize) -> Arc<Self> {
        let size = Size { cols: cols.max(2), rows: rows.max(2) };
        let answers = Answers::default();
        let config = Config { scrolling_history: HISTORY, ..Config::default() };
        Arc::new(Session {
            term: term.to_string(),
            screen: Mutex::new(Screen {
                term: Term::new(config, &size, answers.clone()),
                parser: Processor::new(),
                size,
            }),
            answers,
            out: Mutex::new(None),
            drawn: AtomicBool::new(false),
            #[cfg(test)]
            typed: Mutex::new(Vec::new()),
        })
    }

    /// Read bytes the program wrote. Whatever the terminal answers goes back to it.
    pub fn feed(&self, bytes: &[u8]) {
        {
            let mut screen = lock(&self.screen);
            let Screen { term, parser, .. } = &mut *screen;
            parser.advance(term, bytes);
        }
        let answers = std::mem::take(&mut *lock(&self.answers.0));
        if !answers.is_empty() {
            self.write(&answers);
        }
    }

    /// Send bytes to the program, as if typed.
    pub fn write(&self, bytes: &[u8]) {
        #[cfg(test)]
        lock(&self.typed).extend_from_slice(bytes);
        if let Some(out) = lock(&self.out).as_mut() {
            let _ = out.send(&Request::Write { term: self.term.clone(), data: encode(bytes) });
        }
    }

    /// Type into the program, and come back to the newest output as a terminal does.
    pub fn type_bytes(&self, bytes: &[u8]) {
        lock(&self.screen).term.scroll_display(Scroll::Bottom);
        self.write(bytes);
    }

    /// Fit the grid to a new size, and tell the program. Returns whether it changed.
    pub fn resize(self: &Arc<Self>, cols: usize, rows: usize) -> bool {
        let size = Size { cols: cols.max(2), rows: rows.max(2) };
        let changed = self.fit(size);
        if lock(&self.out).is_none() {
            return changed;
        }
        let drawn = self.drawn.swap(true, Ordering::Relaxed);
        if changed {
            self.tell(size);
        } else if !drawn {
            // A program redraws when its size changes, and a terminal already this
            // size would hear nothing. One row fewer for a moment makes it draw.
            let rows = if size.rows > 2 { size.rows - 1 } else { size.rows + 1 };
            self.tell(Size { rows, ..size });
            let session = Arc::clone(self);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                let size = lock(&session.screen).size;
                session.tell(size);
            });
        }
        changed
    }

    /// Tell the program how big its terminal is.
    fn tell(&self, size: Size) {
        if let Some(out) = lock(&self.out).as_mut() {
            let _ =
                out.send(&Request::Resize { term: self.term.clone(), cols: size.cols as u16, rows: size.rows as u16 });
        }
    }

    /// Fit the grid to a size without telling the program. Returns whether it changed.
    fn fit(&self, size: Size) -> bool {
        let mut screen = lock(&self.screen);
        if screen.size.cols == size.cols && screen.size.rows == size.rows {
            return false;
        }
        screen.size = size;
        screen.term.resize(size);
        true
    }

    /// Show what a terminal of `cols` by `rows` has shown so far. The bytes
    /// place the cursor by row and column, so they only read right on a grid
    /// of the size they were written for.
    fn replay(&self, cols: u16, rows: u16, shown: &[u8]) {
        self.fit(Size { cols: usize::from(cols).max(2), rows: usize::from(rows).max(2) });
        self.feed(shown);
    }

    /// How many columns and rows the grid has.
    #[cfg(test)]
    pub fn frame_size(&self) -> (usize, usize) {
        let screen = lock(&self.screen);
        (screen.size.cols, screen.size.rows)
    }

    /// The cell at a column and row of the view, as the grid counts them.
    fn point(screen: &Screen, col: usize, row: usize) -> Point {
        let offset = screen.term.grid().display_offset() as i32;
        let row = row.min(screen.size.rows - 1) as i32;
        Point::new(Line(row - offset), Column(col.min(screen.size.cols - 1)))
    }

    /// Start selecting at a cell: by character, or with `clicks` of two or
    /// three by word or by line.
    pub fn select(&self, col: usize, row: usize, clicks: usize) {
        let mut screen = lock(&self.screen);
        let kind = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        let at = Self::point(&screen, col, row);
        screen.term.selection = Some(Selection::new(kind, at, Side::Left));
    }

    /// Carry the selection on to a cell.
    pub fn select_to(&self, col: usize, row: usize) {
        let mut screen = lock(&self.screen);
        let at = Self::point(&screen, col, row);
        if let Some(selection) = screen.term.selection.as_mut() {
            selection.update(at, Side::Right);
        }
    }

    pub fn clear_selection(&self) {
        lock(&self.screen).term.selection = None;
    }

    /// The selected text, when any is.
    pub fn selected(&self) -> Option<String> {
        lock(&self.screen).term.selection_to_string().filter(|text| !text.is_empty())
    }

    /// Scroll through history. Positive is towards older lines.
    pub fn scroll(&self, lines: i32) {
        lock(&self.screen).term.scroll_display(Scroll::Delta(lines));
    }

    pub fn mode(&self) -> Mode {
        let mode = *lock(&self.screen).term.mode();
        Mode {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            mouse: if mode.contains(TermMode::MOUSE_MOTION) {
                Tracking::Motion
            } else if mode.contains(TermMode::MOUSE_DRAG) {
                Tracking::Drags
            } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
                Tracking::Clicks
            } else {
                Tracking::Off
            },
            sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
            wheel_as_arrows: mode.contains(TermMode::ALTERNATE_SCROLL),
        }
    }

    /// Whether the program draws its own full screen, where the wheel moves
    /// its cursor because there is no history to scroll.
    pub fn full_screen(&self) -> bool {
        lock(&self.screen).term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// What is on screen, as lines of text with trailing blanks dropped.
    #[cfg(test)]
    pub fn text(&self) -> String {
        let frame = self.frame(&Colors::on(rgb(0xffffff), rgb(0), rgb(0xffffff)));
        let mut out = Vec::new();
        for line in &frame.lines {
            let mut row = String::new();
            for run in line {
                while row.chars().count() < run.col {
                    row.push(' ');
                }
                row.push_str(&run.text);
            }
            out.push(row.trim_end().to_string());
        }
        while out.last().is_some_and(String::is_empty) {
            out.pop();
        }
        out.join("\n")
    }

    /// What to draw now.
    pub fn frame(&self, colors: &Colors) -> Frame {
        let screen = lock(&self.screen);
        let content = screen.term.renderable_content();
        let (cols, rows) = (screen.size.cols, screen.size.rows);
        let mut lines: Vec<Vec<Run>> = vec![Vec::new(); rows];
        let scrolled = content.display_offset;

        for cell in content.display_iter {
            let row = cell.point.line.0 + scrolled as i32;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let flags = cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (colors.of(cell.fg, content.colors), colors.of(cell.bg, content.colors));
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = Rgba { r: fg.r * 0.66, g: fg.g * 0.66, b: fg.b * 0.66, a: fg.a };
            }
            let mut bg = (bg != colors.bg).then_some(bg);
            if content.selection.is_some_and(|range| range.contains(cell.point)) {
                bg = Some(colors.selected);
            }
            let hidden = flags.contains(Flags::HIDDEN);
            let c = if hidden || cell.c == '\0' { ' ' } else { cell.c };
            // A blank on the terminal's own ground draws nothing.
            if c == ' ' && bg.is_none() && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                continue;
            }
            let wide = flags.contains(Flags::WIDE_CHAR);
            let col = cell.point.column.0;
            let mut text = String::from(c);
            if let Some(marks) = cell.zerowidth() {
                text.extend(marks.iter());
            }
            let run = Run {
                col,
                cols: if wide { 2 } else { 1 },
                text,
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.contains(Flags::STRIKEOUT),
            };
            let line = &mut lines[row as usize];
            // A wide character is drawn by itself, so its neighbours stay on the grid.
            let joins = line.last().is_some_and(|last| {
                !wide
                    && last.cols == last.text.chars().count()
                    && last.col + last.cols == col
                    && (last.fg, last.bg, last.bold, last.italic, last.underline, last.strike)
                        == (run.fg, run.bg, run.bold, run.italic, run.underline, run.strike)
            });
            match line.last_mut() {
                Some(last) if joins => {
                    last.text.push_str(&run.text);
                    last.cols += 1;
                }
                _ => line.push(run),
            }
        }

        let at = content.cursor.point;
        let row = at.line.0 + scrolled as i32;
        let cursor = (content.cursor.shape != CursorShape::Hidden && row >= 0 && (row as usize) < rows)
            .then_some(Cursor { col: at.column.0, row: row as usize, shape: content.cursor.shape });
        Frame { cols, rows, lines, cursor, scrolled }
    }

    /// Attach to the terminal in a store's daemon and keep reading it on a
    /// thread of its own. `woke` hears each time there is something new to draw.
    pub fn attach(self: &Arc<Self>, store: &Path, woke: UnboundedSender<()>) -> Result<()> {
        let mut client = self.connect(Client::connect_or_start(store)?)?;
        let _ = woke.unbounded_send(());

        let (session, store) = (Arc::clone(self), store.to_path_buf());
        std::thread::Builder::new().name(format!("term {}", self.term)).spawn(move || {
            loop {
                let mut ended = false;
                while let Ok(Some(event)) = client.next_event() {
                    match event {
                        Event::Output { data, .. } => session.feed(&decode(&data)),
                        // The tab says it ended. The last screen stays up to read.
                        Event::Exit { .. } => ended = true,
                        _ => continue,
                    }
                    if woke.unbounded_send(()).is_err() {
                        return;
                    }
                }
                // A daemon that reloads hangs up and still has the terminal.
                let again = (!ended).then(|| session.reattach(&store)).flatten();
                let Some(again) = again else { return };
                client = again;
                let _ = woke.unbounded_send(());
            }
        })?;
        Ok(())
    }

    /// Ask for the terminal on a connection, and show what it has shown so far.
    fn connect(&self, mut client: Client) -> Result<Client> {
        let reply = client.request(&Request::Attach { term: self.term.clone() })?;
        *lock(&self.out) = Some(client.writer()?);
        self.drawn.store(false, Ordering::Relaxed);
        let term: TermInfo = reply.field("term")?;
        self.replay(term.cols, term.rows, &decode(&reply.field::<String>("replay")?));
        Ok(client)
    }

    /// Attach again after the daemon hung up. `None` when the daemon is gone
    /// or no longer has the terminal.
    fn reattach(&self, store: &Path) -> Option<Client> {
        *lock(&self.out) = None;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let Ok(client) = Client::connect(store) else { continue };
            // The replay is everything from the start, so the screen and its history start over.
            self.feed(b"\x1bc\x1b[3J");
            return self.connect(client).ok();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors() -> Colors {
        Colors::on(rgb(0xdddddd), rgb(0x101010), rgb(0xffffff))
    }

    #[test]
    fn what_a_terminal_showed_is_replayed_at_the_size_it_was_shown_at() {
        let s = Session::new("t", 20, 4);
        // A full-width line, then a rule drawn on the last of six rows.
        s.replay(30, 6, b"\x1b[2J\x1b[1;1Hthis line is thirty cells wide\x1b[6;1H------------------------------");
        assert_eq!(s.frame_size(), (30, 6));
        assert_eq!(s.text(), format!("this line is thirty cells wide\n\n\n\n\n{}", "-".repeat(30)));
    }

    #[test]
    fn written_bytes_land_on_the_grid() {
        let s = Session::new("t", 20, 4);
        s.feed(b"hello\r\nworld");
        assert_eq!(s.text(), "hello\nworld");
        let frame = s.frame(&colors());
        assert_eq!(frame.cursor.map(|c| (c.col, c.row)), Some((5, 1)));
        assert_eq!(frame.lines[0][0].text, "hello");
    }

    #[test]
    fn colour_and_weight_split_a_row_into_runs() {
        let s = Session::new("t", 20, 2);
        s.feed(b"a\x1b[1;31mb\x1b[0mc");
        let c = colors();
        let frame = s.frame(&c);
        let runs = &frame.lines[0];
        assert_eq!(runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(runs[1].bold && runs[1].fg == c.ansi[1]);
        assert!(!runs[2].bold && runs[2].fg == c.fg);
        assert_eq!(runs[2].col, 2);
    }

    #[test]
    fn inverse_swaps_ink_and_ground() {
        let s = Session::new("t", 10, 2);
        s.feed(b"\x1b[7mx");
        let c = colors();
        let run = &s.frame(&c).lines[0][0];
        assert_eq!((run.fg, run.bg), (c.bg, Some(c.fg)));
    }

    #[test]
    fn a_wide_character_takes_two_columns_and_its_own_run() {
        let s = Session::new("t", 10, 2);
        s.feed("a日b".as_bytes());
        let runs = &s.frame(&colors()).lines[0];
        assert_eq!(
            runs.iter().map(|r| (r.col, r.cols, r.text.as_str())).collect::<Vec<_>>(),
            [(0, 1, "a"), (1, 2, "日"), (3, 1, "b")]
        );
    }

    #[test]
    fn the_256_colours_follow_the_cube() {
        let c = colors();
        assert_eq!(c.indexed(16), rgb(0x000000));
        assert_eq!(c.indexed(196), rgb(0xff0000));
        assert_eq!(c.indexed(231), rgb(0xffffff));
        assert_eq!(c.indexed(232), rgb(0x080808));
        assert_eq!(c.indexed(9), c.ansi[9]);
    }

    #[test]
    fn a_resize_refits_the_grid_once() {
        let s = Session::new("t", 10, 3);
        assert!(s.resize(30, 5));
        assert!(!s.resize(30, 5));
        let frame = s.frame(&colors());
        assert_eq!((frame.cols, frame.rows), (30, 5));
    }

    #[test]
    fn history_scrolls_back_and_typing_returns_to_the_newest() {
        let s = Session::new("t", 10, 2);
        s.feed(b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(s.text(), "three\nfour");
        s.scroll(2);
        assert_eq!(s.text(), "one\ntwo");
        assert_eq!(s.frame(&colors()).scrolled, 2);
        s.type_bytes(b"x");
        assert_eq!(s.text(), "three\nfour");
    }

    #[test]
    fn the_mode_follows_what_the_program_asked_for() {
        let s = Session::new("t", 10, 2);
        let plain = Mode { wheel_as_arrows: true, ..Mode::default() };
        assert_eq!(s.mode(), plain);
        s.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1049h");
        assert_eq!(s.mode(), Mode { app_cursor: true, bracketed_paste: true, ..plain });
        s.feed(b"\x1b[?1000h\x1b[?1006h");
        assert_eq!(s.mode().mouse, Tracking::Clicks);
        assert!(s.mode().sgr_mouse);
        s.feed(b"\x1b[?1003h");
        assert_eq!(s.mode().mouse, Tracking::Motion);
        s.feed(b"\x1b[?1003l\x1b[?1007l");
        assert_eq!((s.mode().mouse, s.mode().wheel_as_arrows), (Tracking::Off, false));
        assert!(s.full_screen());
    }

    #[test]
    fn a_drag_selects_text_and_a_double_click_a_word() {
        let s = Session::new("t", 20, 3);
        s.feed(b"alpha beta\r\ngamma");
        assert_eq!(s.selected(), None);
        s.select(6, 0, 1);
        s.select_to(1, 1);
        assert_eq!(s.selected().as_deref(), Some("beta\nga"));
        let c = colors();
        let frame = s.frame(&c);
        assert_eq!(frame.lines[1][0].bg, Some(c.selected));
        assert_eq!(frame.lines[1][0].text, "ga");
        s.select(7, 0, 2);
        assert_eq!(s.selected().as_deref(), Some("beta"));
        s.clear_selection();
        assert_eq!(s.selected(), None);
    }

    #[test]
    fn a_hidden_cursor_is_not_drawn() {
        let s = Session::new("t", 10, 2);
        s.feed(b"\x1b[?25l");
        assert_eq!(s.frame(&colors()).cursor, None);
    }
}

//! One tab: a terminal screen (the VT grid of Alacritty) with the shell's prompt written in it,
//! as PowerShell does: output starts at the top and the prompt follows it down.
//! Programs that draw the screen themselves (`claude`, `vim`…) run in a pseudo-terminal.
//!
//! Each cell is drawn at its own column, backgrounds fill the whole cell, and block and
//! box-drawing characters are drawn as shapes: no gaps between rows, no drift after an emoji.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line as GridLine};
use alacritty_terminal::term::cell::{Cell as GridCell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::*;
use unicode_width::UnicodeWidthChar;

use crate::ansi::{Line, Style, Tint};
use crate::settings::MAX_HISTORY;
use crate::shell::pty::{PtyJob, PtyOutput, interactive_call};
use crate::shell::run::{Job, Output};
use crate::shell::{self, State};
use crate::theme::{Dark, Palette, PreferredDark, alpha};

/// Space left of the text.
const PAD_X: f32 = 14.0;
/// Room kept for the scrollbar on the right.
const SCROLLBAR: f32 = 12.0;
/// Space above and below the text.
const PAD_Y: f32 = 8.0;
/// Lines kept above the screen.
const SCROLLBACK: usize = 20_000;
/// Completion choices shown at most.
const MAX_CHOICES: usize = 80;

/// The commands typed in every tab, newest last.
pub struct History(pub Vec<String>);

impl Global for History {}

/// The font of the terminals.
pub struct TermFont {
    pub family: SharedString,
    pub size: f32,
}

impl Global for TermFont {}

/// The first monospace font found among the usual ones.
pub fn pick_family(cx: &App) -> SharedString {
    let installed = cx.text_system().all_font_names();
    let wanted = [
        "Cascadia Mono",
        "Cascadia Code",
        "JetBrains Mono",
        "Consolas",
        "Menlo",
        "DejaVu Sans Mono",
        "Liberation Mono",
    ];
    wanted
        .iter()
        .find(|name| installed.iter().any(|font| font == *name))
        .map_or_else(|| "monospace".into(), |name| SharedString::from(*name))
}

/// What a tab tells the window.
pub enum TerminalEvent {
    /// Its title or running state changed.
    Changed,
    /// `exit` was typed: close the tab.
    Exit,
}

/// What the grid asks of the program, collected while it reads output.
#[derive(Clone, Default)]
struct Listener(Rc<RefCell<Vec<Event>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        self.0.borrow_mut().push(event);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    columns: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// One character on screen, one or two columns wide.
#[derive(Clone, Debug, PartialEq)]
struct Glyph {
    /// The character, with the combining marks drawn over it.
    text: String,
    style: Style,
    wide: bool,
}

impl Glyph {
    fn width(&self) -> usize {
        if self.wide { 2 } else { 1 }
    }
}

/// A place on screen: row, then column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Cell {
    row: usize,
    col: usize,
}

#[derive(Clone, Copy, Debug)]
struct Selection {
    anchor: Cell,
    head: Cell,
}

impl Selection {
    fn ordered(&self) -> (Cell, Cell) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The columns selected in `row`.
    fn columns(&self, row: usize) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if row < start.row || row > end.row {
            return None;
        }
        let from = if row == start.row { start.col } else { 0 };
        let to = if row == end.row { end.col } else { usize::MAX };
        (from < to).then_some(from..to)
    }
}

#[derive(Clone, Copy)]
struct Metrics {
    line_height: Pixels,
    char_width: Pixels,
}

/// What runs in the tab.
enum Running {
    /// Built-ins and pipelines: output read from pipes, typed lines sent whole.
    Piped(Job),
    /// One program in a pseudo-terminal, given every key.
    Pty {
        job: PtyJob,
        exit: Option<i32>,
        closed: bool,
        after_install: Option<(String, Vec<String>)>,
    },
}

/// The rows on screen, worked out once per frame.
#[derive(Default)]
struct Layout {
    /// History lines shown above the screen lines.
    history: usize,
    /// Rows taken from the grid; the virtual rows follow.
    grid_rows: usize,
    /// The prompt and what is typed, then the completion choices.
    virtual_rows: Vec<Vec<Glyph>>,
    /// Where the cursor is drawn.
    cursor: Option<Cell>,
}

pub struct Terminal {
    pub state: State,
    term: Term<Listener>,
    processor: Processor,
    events: Listener,
    size: Size,
    metrics: Metrics,
    layout: Layout,
    focus: FocusHandle,
    /// The cursor is drawn only while the tab has the keyboard.
    focused: bool,
    /// The line being typed, and the cursor in it (a byte offset).
    edit: String,
    cursor: usize,
    running: Option<Running>,
    _output: Option<Task<()>>,
    /// The title the program running gave itself.
    program_title: Option<String>,
    title_changed: bool,
    /// What Tab offered when it had more than one answer.
    choices: Vec<String>,
    /// Entry of the history shown in the input, while walking through it.
    recall: Option<usize>,
    /// What was typed before walking through the history.
    draft: String,
    branch: Option<String>,
    branch_of: PathBuf,
    scroll: UniformListScrollHandle,
    /// Scroll to the last row on the next frame.
    follow: bool,
    selection: Option<Selection>,
    selecting: bool,
    /// The mouse press sent to the program, which waits for its release: button, col, row.
    pressed: Option<(u8, usize, usize)>,
}

impl EventEmitter<TerminalEvent> for Terminal {}

impl Terminal {
    pub fn new(cwd: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut state = State::new();
        if let Some(cwd) = cwd {
            state.cwd = cwd;
        }
        let events = Listener::default();
        let size = Size {
            columns: 80,
            lines: 24,
        };
        let config = Config {
            scrolling_history: SCROLLBACK,
            ..Config::default()
        };
        let mut terminal = Self {
            state,
            term: Term::new(config, &size, events.clone()),
            processor: Processor::new(),
            events,
            size,
            metrics: Metrics {
                line_height: px(20.0),
                char_width: px(8.0),
            },
            layout: Layout::default(),
            focus: cx.focus_handle(),
            focused: false,
            edit: String::new(),
            cursor: 0,
            running: None,
            _output: None,
            program_title: None,
            title_changed: false,
            choices: Vec::new(),
            recall: None,
            draft: String::new(),
            branch: None,
            branch_of: PathBuf::new(),
            scroll: UniformListScrollHandle::new(),
            follow: true,
            selection: None,
            selecting: false,
            pressed: None,
        };
        let welcome = format!(
            "\x1b[2m{} {}  ·  type help for the commands\x1b[0m\r\n",
            crate::APP_NAME,
            env!("CARGO_PKG_VERSION")
        );
        terminal.feed(welcome.as_bytes(), cx);
        terminal
    }

    /// The name of the current folder, or of the program running, for the tab.
    pub fn title(&self) -> String {
        if self.running.is_some()
            && let Some(title) = &self.program_title
        {
            return title.clone();
        }
        let cwd = &self.state.cwd;
        if Some(cwd) == shell::home().as_ref() {
            return "~".to_owned();
        }
        cwd.file_name().map_or_else(
            || cwd.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn pty(&self) -> Option<&PtyJob> {
        match &self.running {
            Some(Running::Pty { job, .. }) => Some(job),
            _ => None,
        }
    }

    /// Give the grid what a program printed, and answer what it asked.
    fn feed(&mut self, bytes: &[u8], cx: &App) {
        self.processor.advance(&mut self.term, bytes);
        let events: Vec<Event> = self.events.0.borrow_mut().drain(..).collect();
        let palette = Palette::of(cx);
        for event in events {
            let reply = match event {
                Event::PtyWrite(text) => text,
                Event::ColorRequest(index, format) => {
                    let color = match index {
                        10 => palette.term_text(),
                        11 => palette.bg,
                        0..=15 => palette.indexed(index as u8),
                        _ => palette.term_text(),
                    };
                    format(to_rgb(color))
                }
                Event::TextAreaSizeRequest(format) => format(WindowSize {
                    num_lines: self.size.lines as u16,
                    num_cols: self.size.columns as u16,
                    cell_width: f32::from(self.metrics.char_width) as u16,
                    cell_height: f32::from(self.metrics.line_height) as u16,
                }),
                Event::Title(title) => {
                    let title = title.trim().to_owned();
                    self.program_title = (!title.is_empty()).then_some(title);
                    self.title_changed = true;
                    continue;
                }
                Event::ResetTitle => {
                    self.program_title = None;
                    self.title_changed = true;
                    continue;
                }
                _ => continue,
            };
            if let Some(job) = self.pty() {
                job.write(reply.as_bytes());
            }
        }
    }

    /// Write the shell's own text: line ends as the grid wants them, errors in red.
    fn print(&mut self, text: &str, error: bool, cx: &App) {
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        if error {
            self.feed(format!("\x1b[31m{text}\x1b[39m").as_bytes(), cx);
        } else {
            self.feed(text.as_bytes(), cx);
        }
    }

    fn screen_line_empty(&self, line: i32) -> bool {
        let row = &self.term.grid()[GridLine(line)];
        (0..self.size.columns).all(|col| blank(&row[Column(col)]))
    }

    /// The last screen line with something on it, or the cursor's.
    fn last_used_line(&self) -> usize {
        let cursor = self.term.grid().cursor.point.line.0.max(0) as usize;
        let last = (0..self.size.lines as i32)
            .rev()
            .find(|line| !self.screen_line_empty(*line))
            .map_or(0, |line| line as usize);
        last.max(cursor)
    }

    /// Put the cursor at the start of a free line, below all that is shown.
    fn end_line(&mut self, cx: &App) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            self.feed(b"\x1b[?1049l", cx);
        }
        self.feed(b"\x1b[0m\x1b[?25h", cx);
        let point = self.term.grid().cursor.point;
        let cursor = point.line.0.max(0) as usize;
        let last = self.last_used_line();
        let used = point.column.0 > 0 || !self.screen_line_empty(point.line.0);
        if used || last > cursor {
            let downs = last - cursor + 1;
            self.feed(format!("\r{}", "\n".repeat(downs)).as_bytes(), cx);
        }
    }

    pub(crate) fn program_uses_alternate_screen(&self) -> bool {
        self.pty().is_some() && self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Answer a key before anything else sees it; `true` when it was used.
    pub fn key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let mods = key.modifiers;
        let ctrl = mods.control && !mods.alt && !mods.platform;
        let name = key.key.as_str();
        // Copy and paste work the same everywhere.
        if ctrl && name == "c" && (mods.shift || self.selection.is_some()) {
            self.copy(cx);
            cx.notify();
            return true;
        }
        if ctrl && name == "v" && (mods.shift || !self.program_uses_alternate_screen()) {
            self.paste_clipboard(cx);
            return true;
        }
        if ctrl && mods.shift && name == "a" {
            self.select_all();
            cx.notify();
            return true;
        }
        // Full-screen programs (`vim`, `htop`…) keep F7 for themselves.
        if name == "f7" && mods == Modifiers::default() && !self.program_uses_alternate_screen() {
            self.type_text(&format!("{} ", crate::bible::god_word()), cx);
            return true;
        }
        if let Some(job) = self.pty() {
            let app_cursor = self.term.mode().contains(TermMode::APP_CURSOR);
            let Some(bytes) = pty_key(key, app_cursor) else {
                return self.type_key(key, cx);
            };
            job.write(&bytes);
            self.selection = None;
            self.follow = true;
            cx.notify();
            return true;
        }
        let plain = !mods.control && !mods.alt && !mods.shift && !mods.platform;
        let idle = self.running.is_none();
        match name {
            "enter" if !mods.control && !mods.alt => self.submit(cx),
            "c" if ctrl => match &self.running {
                Some(Running::Piped(job)) => {
                    job.stop();
                    self.print("^C\n", true, cx);
                }
                _ => self.set_edit(String::new()),
            },
            "l" if ctrl => self.clear(cx),
            "u" if ctrl => {
                self.edit.replace_range(..self.cursor, "");
                self.cursor = 0;
                self.edited();
            }
            "k" if ctrl => {
                self.edit.truncate(self.cursor);
                self.edited();
            }
            "escape" if plain => {
                self.choices.clear();
                self.selection = None;
                self.set_edit(String::new());
            }
            "tab" if plain && idle => self.complete(),
            "up" | "down" if plain && idle => self.walk_history(name == "up", cx),
            "left" => {
                self.cursor = if mods.control {
                    word_start(&self.edit, self.cursor)
                } else {
                    previous_char(&self.edit, self.cursor)
                };
            }
            "right" => {
                self.cursor = if mods.control {
                    word_end(&self.edit, self.cursor)
                } else {
                    next_char(&self.edit, self.cursor)
                };
            }
            "home" => self.cursor = 0,
            "end" => self.cursor = self.edit.len(),
            "backspace" => {
                let from = if mods.control {
                    word_start(&self.edit, self.cursor)
                } else {
                    previous_char(&self.edit, self.cursor)
                };
                self.edit.replace_range(from..self.cursor, "");
                self.cursor = from;
                self.edited();
            }
            "delete" => {
                let to = if mods.control {
                    word_end(&self.edit, self.cursor)
                } else {
                    next_char(&self.edit, self.cursor)
                };
                self.edit.replace_range(self.cursor..to, "");
                self.edited();
            }
            _ => return self.type_key(key, cx),
        }
        self.follow = true;
        cx.notify();
        true
    }

    /// A key typing a character, typed here rather than left to the key bindings:
    /// they hold back a key that may start a shortcut and give it back late, out of order.
    fn type_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let mods = key.modifiers;
        // Ctrl+Alt is AltGr on Windows, which types characters.
        if mods.platform || (mods.control && !mods.alt) {
            return false;
        }
        let Some(text) = key
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        else {
            return false;
        };
        self.type_text(text, cx);
        true
    }

    /// Text typed: into the program running in a terminal, or into the line.
    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(job) = self.pty() {
            job.write(text.as_bytes());
        } else {
            self.edit.insert_str(self.cursor, text);
            self.cursor += text.len();
            self.edited();
        }
        self.selection = None;
        self.follow = true;
        cx.notify();
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if self.pty().is_some() {
            let text = text.replace("\r\n", "\r").replace('\n', "\r");
            if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
                self.type_text(&format!("\x1b[200~{text}\x1b[201~"), cx);
            } else {
                self.type_text(&text, cx);
            }
        } else {
            // One line: the line breaks of the copied text become spaces.
            let line = text.lines().collect::<Vec<_>>().join(" ");
            self.type_text(&line, cx);
        }
    }

    /// The line changed by hand: the history walk and the choices are over.
    fn edited(&mut self) {
        self.choices.clear();
        self.recall = None;
    }

    fn set_edit(&mut self, text: String) {
        self.cursor = text.len();
        self.edit = text;
        self.edited();
    }

    fn clear(&mut self, cx: &App) {
        self.feed(b"\x1b[H\x1b[2J\x1b[3J", cx);
        self.selection = None;
        self.follow = true;
    }

    /// The prompt as drawn: folder, git branch, and an arrow red after a failed command.
    fn prompt(&self) -> Line {
        let mut line = Line::default();
        line.push(&short_path(&self.state.cwd), Style::fg(12));
        if let Some(branch) = &self.branch {
            line.push(&format!(" ({branch})"), Style::fg(13));
        }
        let arrow = if self.state.status == 0 { 10 } else { 9 };
        line.push(" > ", Style::fg(arrow));
        line
    }

    /// Run what is typed, or hand it to the program running.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let typed = std::mem::take(&mut self.edit);
        self.cursor = 0;
        self.edited();
        if let Some(Running::Piped(job)) = &self.running {
            if job.send(&typed) {
                self.print(&format!("{typed}\n"), false, cx);
            } else {
                self.print("godshell: this program does not read input\n", true, cx);
            }
            return;
        }
        // The prompt and the command become part of the screen.
        let prompt = self.prompt();
        let mut echo = String::new();
        let mut at = 0;
        for span in &prompt.spans {
            echo.push_str(&prompt.text[at..span.range.start]);
            if let Tint::Index(index) = span.style.fg {
                echo.push_str(&format!("\x1b[38;5;{index}m"));
            }
            echo.push_str(&prompt.text[span.range.clone()]);
            echo.push_str("\x1b[0m");
            at = span.range.end;
        }
        echo.push_str(&format!("\x1b[1m{typed}\x1b[0m\r\n"));
        self.feed(echo.as_bytes(), cx);
        let line = typed.trim().to_owned();
        if line.is_empty() {
            return;
        }
        let history = &mut cx.global_mut::<History>().0;
        if history.last() != Some(&line) {
            history.push(line.clone());
            let extra = history.len().saturating_sub(MAX_HISTORY);
            history.drain(..extra);
        }
        let parsed = match shell::parse::parse(&line) {
            Ok(parsed) if parsed.is_empty() => return,
            Ok(parsed) => parsed,
            Err(err) => {
                self.print(&format!("godshell: {err}\n"), true, cx);
                self.state.status = 2;
                return;
            }
        };
        self.program_title = None;
        if let Some((name, args)) = interactive_call(&parsed, &self.state) {
            if let Some(program) = shell::install::find_program(&name, &self.state) {
                self.start_pty(&program, &args, None, cx);
                cx.emit(TerminalEvent::Changed);
                return;
            }
            if let Some(installer) = shell::install::for_command(&name) {
                match installer {
                    Ok(installer) => {
                        self.print(
                            &format!("godshell: installing {name}…\n"),
                            false,
                            cx,
                        );
                        self.start_pty(&installer.program, &installer.args, Some((name, args)), cx);
                    }
                    Err(err) => {
                        self.print(&format!("godshell: {err}\n"), true, cx);
                        self.state.status = 127;
                    }
                }
                cx.emit(TerminalEvent::Changed);
                return;
            }
        }
        self.state.history = cx.global::<History>().0.clone();
        self.state.columns = self.size.columns;
        self.watch_piped(Job::start(parsed, self.state.clone()), cx);
        cx.emit(TerminalEvent::Changed);
    }

    fn start_pty(
        &mut self,
        program: &std::path::Path,
        args: &[String],
        after_install: Option<(String, Vec<String>)>,
        cx: &mut Context<Self>,
    ) {
        let size = self.size;
        match PtyJob::start(program, args, &self.state, size.columns, size.lines) {
            Ok(job) => self.watch_pty(job, after_install, cx),
            Err(err) => {
                self.print(&format!("godshell: {err}\n"), true, cx);
                self.state.status = 126;
            }
        }
    }

    /// Read what the job prints, in batches: one frame for all that came in meanwhile.
    fn watch_piped(&mut self, job: Job, cx: &mut Context<Self>) {
        let events = job.events.clone();
        self.running = Some(Running::Piped(job));
        self._output = Some(cx.spawn(async move |this, cx| {
            while let Ok(first) = events.recv().await {
                let mut batch = vec![first];
                batch.extend(std::iter::from_fn(|| events.try_recv().ok()));
                if this.update(cx, |this, cx| this.take_piped(batch, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn take_piped(&mut self, batch: Vec<Output>, cx: &mut Context<Self>) {
        self.keep_following();
        for event in batch {
            match event {
                Output::Text { text, error } => self.print(&text, error, cx),
                Output::Done { state, effects } => {
                    self.state = state;
                    self.finish(cx);
                    if effects.clear {
                        self.clear(cx);
                    }
                    if effects.exit.is_some() {
                        cx.emit(TerminalEvent::Exit);
                    }
                    break;
                }
            }
        }
        cx.notify();
    }

    fn watch_pty(
        &mut self,
        job: PtyJob,
        after_install: Option<(String, Vec<String>)>,
        cx: &mut Context<Self>,
    ) {
        let events = job.events.clone();
        self.running = Some(Running::Pty {
            job,
            exit: None,
            closed: false,
            after_install,
        });
        self._output = Some(cx.spawn(async move |this, cx| {
            while let Ok(first) = events.recv().await {
                let mut batch = vec![first];
                batch.extend(std::iter::from_fn(|| events.try_recv().ok()));
                if this.update(cx, |this, cx| this.take_pty(batch, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn take_pty(&mut self, batch: Vec<PtyOutput>, cx: &mut Context<Self>) {
        self.keep_following();
        let mut bytes = Vec::new();
        for event in batch {
            match event {
                PtyOutput::Bytes(more) => bytes.extend(more),
                PtyOutput::Exited(status) => {
                    if let Some(Running::Pty { job, exit, .. }) = &mut self.running {
                        *exit = Some(status);
                        job.close();
                    }
                }
                PtyOutput::Closed => {
                    if let Some(Running::Pty { closed, .. }) = &mut self.running {
                        *closed = true;
                    }
                }
            }
        }
        self.feed(&bytes, cx);
        if std::mem::take(&mut self.title_changed) {
            cx.emit(TerminalEvent::Changed);
        }
        if let Some(Running::Pty {
            exit: Some(status),
            closed: true,
            after_install,
            ..
        }) = &mut self.running
        {
            let status = *status;
            let after_install = after_install.take();
            self.state.status = status;
            self.finish(cx);
            if let Some((name, args)) = after_install {
                if status != 0 {
                    self.print(
                        &format!("godshell: installation of {name} failed ({status})\n"),
                        true,
                        cx,
                    );
                } else if let Some(program) = shell::install::find_program(&name, &self.state) {
                    self.start_pty(&program, &args, None, cx);
                } else {
                    self.print(
                        &format!("godshell: {name} was not found after installation\n"),
                        true,
                        cx,
                    );
                    self.state.status = 127;
                }
            }
        }
        cx.notify();
    }

    /// The job is over: the prompt comes back on a free line.
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self._output = None;
        self.program_title = None;
        self.end_line(cx);
        self.follow = true;
        cx.emit(TerminalEvent::Changed);
    }

    fn keep_following(&mut self) {
        if self.scroll.is_scrolled_to_end().unwrap_or(true) {
            self.follow = true;
        }
    }

    fn complete(&mut self) {
        let completion = shell::complete(&self.edit[..self.cursor], &self.state);
        let rest = self.edit[self.cursor..].to_owned();
        self.cursor = completion.line.len();
        self.edit = completion.line + &rest;
        self.choices = completion.choices;
    }

    fn walk_history(&mut self, up: bool, cx: &mut Context<Self>) {
        let history = &cx.global::<History>().0;
        if history.is_empty() {
            return;
        }
        if self.recall.is_none() {
            self.draft = self.edit.clone();
        }
        let next = match (self.recall, up) {
            (None, true) => Some(history.len() - 1),
            (Some(at), true) => Some(at.saturating_sub(1)),
            (Some(at), false) if at + 1 < history.len() => Some(at + 1),
            _ => None,
        };
        let text = next.map_or_else(|| self.draft.clone(), |at| history[at].clone());
        self.set_edit(text);
        // After `set_edit`, which ends the walk.
        self.recall = next;
    }

    fn select_all(&mut self) {
        let last = self.row_count().saturating_sub(1);
        self.selection = Some(Selection {
            anchor: Cell { row: 0, col: 0 },
            head: Cell {
                row: last,
                col: usize::MAX,
            },
        });
    }

    /// Copy the text selected; `false` when nothing is selected.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(selection) = self.selection.take() else {
            return false;
        };
        let (start, end) = selection.ordered();
        let mut text = String::new();
        for index in start.row..=end.row.min(self.row_count().saturating_sub(1)) {
            let (glyphs, wrapped) = self.row(index);
            if let Some(columns) = selection.columns(index) {
                text.push_str(&text_in(&glyphs, columns));
            }
            if index < end.row && !wrapped {
                // Copied lines keep no trailing blanks, as editors expect.
                let kept = text.trim_end_matches(' ').len();
                text.truncate(kept);
                text.push('\n');
            }
        }
        let text = text.trim_end_matches(' ').to_owned();
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn row_count(&self) -> usize {
        self.layout.grid_rows + self.layout.virtual_rows.len()
    }

    /// Row `index` on screen, and whether it goes on in the next row.
    fn row(&self, index: usize) -> (Vec<Glyph>, bool) {
        let layout = &self.layout;
        if index >= layout.grid_rows {
            let last = layout.virtual_rows.len().saturating_sub(1);
            let at = index - layout.grid_rows;
            return (layout.virtual_rows.get(at).cloned().unwrap_or_default(), at < last);
        }
        let line = GridLine(index as i32 - layout.history as i32);
        grid_row(&self.term.grid()[line], self.size.columns, None)
    }

    /// Work out the rows: the grid down to its last used line, then the prompt line.
    fn lay_out(&mut self) {
        let grid = self.term.grid();
        let history = grid.history_size();
        let point = grid.cursor.point;
        let cursor_line = point.line.0.max(0) as usize;
        let show_cursor = self.term.mode().contains(TermMode::SHOW_CURSOR);
        let mut layout = Layout::default();
        if self.pty().is_some() {
            let alt = self.term.mode().contains(TermMode::ALT_SCREEN);
            layout.history = if alt { 0 } else { history };
            layout.grid_rows = if alt {
                self.size.lines
            } else {
                history + self.last_used_line() + 1
            };
            layout.cursor = show_cursor.then_some(Cell {
                row: layout.history + cursor_line,
                col: point.column.0,
            });
        } else {
            layout.history = history;
            layout.grid_rows = history + cursor_line;
            // Idle: the prompt. Running: what the program printed on its last line.
            let mut line = if self.running.is_none() {
                glyphs(&self.prompt())
            } else {
                grid_row(&grid[point.line], self.size.columns, Some(point.column.0)).0
            };
            let mut typed = Line::default();
            typed.push(&self.edit[..self.cursor], Style::default());
            let mark = line.len() + glyphs(&typed).len();
            typed.push(&self.edit[self.cursor..], Style::default());
            line.extend(glyphs(&typed));
            let columns = self.size.columns.max(1);
            let (mut rows, at) = wrap(line, columns, mark);
            layout.cursor = Some(Cell {
                row: layout.grid_rows + at.row,
                col: at.col,
            });
            if !self.choices.is_empty() {
                let mut choices: Vec<String> =
                    self.choices.iter().take(MAX_CHOICES).cloned().collect();
                if self.choices.len() > MAX_CHOICES {
                    choices.push(format!("+{} more", self.choices.len() - MAX_CHOICES));
                }
                let mut list = Line::default();
                let dim = Style {
                    dim: true,
                    ..Style::default()
                };
                list.push(&choices.join("  "), dim);
                rows.extend(wrap(glyphs(&list), columns, 0).0);
            }
            layout.virtual_rows = rows;
        }
        self.layout = layout;
    }

    fn cell(&self, row: usize, x: Pixels) -> Cell {
        let col = ((x - px(PAD_X)) / self.metrics.char_width).round().max(0.0) as usize;
        Cell { row, col }
    }

    /// The background a full-screen program paints over most of the screen, when it pins one.
    fn program_background(&self, palette: &Palette) -> Option<Rgb> {
        if !self.term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let total = self.size.columns.saturating_mul(self.size.lines);
        if total == 0 {
            return None;
        }
        let mut colors: Vec<((u8, u8, u8), usize)> = Vec::new();
        for line in 0..self.size.lines as i32 {
            for column in 0..self.size.columns {
                let cell = &self.term.grid()[GridLine(line)][Column(column)];
                let rgb = match cell.bg {
                    Color::Spec(rgb) => rgb,
                    Color::Indexed(index) => to_rgb(palette.indexed(index)),
                    Color::Named(_) => continue,
                };
                let key = (rgb.r, rgb.g, rgb.b);
                if let Some((_, count)) = colors.iter_mut().find(|(seen, _)| *seen == key) {
                    *count += 1;
                } else if colors.len() < 16 {
                    colors.push((key, 1));
                }
            }
        }
        colors
            .into_iter()
            .filter(|(_, count)| count * 5 >= total)
            .max_by_key(|(_, count)| *count)
            .map(|((r, g, b), _)| Rgb { r, g, b })
    }

    /// Take the light or dark chrome of the program running, and give it back when it leaves.
    fn adapt_theme(&mut self, palette: &Palette, window: &mut Window, cx: &mut Context<Self>) {
        let preferred = cx
            .try_global::<PreferredDark>()
            .map_or_else(|| cx.global::<Dark>().0, |preferred| preferred.0);
        let dark = self
            .program_background(palette)
            .map_or(preferred, |rgb| luminance(rgb) < 0.5);
        if dark != cx.global::<Dark>().0 {
            crate::app::apply_theme(dark, window, cx);
            // The tab may not be the whole window: tell it to redraw its title bar too.
            cx.emit(TerminalEvent::Changed);
            cx.notify();
        }
    }

    /// The wheel belongs to the program in the PTY: a mouse report when it asked for the
    /// mouse, arrow keys in the alternate screen as other terminals do. `false` leaves
    /// the wheel to the scrollback.
    fn wheel(&mut self, row: usize, col: usize, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let mode = self.term.mode();
        let lines = match event.delta {
            ScrollDelta::Lines(point) => f64::from(point.y),
            ScrollDelta::Pixels(point) => {
                f64::from(f32::from(point.y) / f32::from(self.metrics.line_height))
            }
        };
        let up = lines > 0.0;
        if lines == 0.0 {
            return false;
        }
        let mouse = mode.intersects(
            TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
        );
        if !mouse && !mode.contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let steps = lines.abs().round().clamp(1.0, 3.0) as usize;
        let mut bytes = Vec::new();
        for _ in 0..steps {
            if mouse {
                bytes.extend(self.mouse_bytes(if up { 64 } else { 65 }, col, row, event.modifiers, false));
            } else if up {
                bytes.extend(if mode.contains(TermMode::APP_CURSOR) {
                    b"\x1bOA".as_slice()
                } else {
                    b"\x1b[A".as_slice()
                });
            } else {
                bytes.extend(if mode.contains(TermMode::APP_CURSOR) {
                    b"\x1bOB".as_slice()
                } else {
                    b"\x1b[B".as_slice()
                });
            }
        }
        if let Some(job) = self.pty() {
            job.write(&bytes);
        }
        cx.notify();
        true
    }

    /// The report for a mouse button: xterm's SGR form, or the older one. `release` only
    /// differs in the SGR form; `code` carries the button and the wheel bits.
    fn mouse_bytes(
        &self,
        code: u8,
        col: usize,
        row: usize,
        modifiers: Modifiers,
        release: bool,
    ) -> Vec<u8> {
        report(
            self.term.mode().contains(TermMode::SGR_MOUSE),
            code,
            col,
            row,
            modifiers,
            release,
        )
    }

    /// Whether the program in the PTY asked for the mouse. Shift still selects text.
    fn wants_mouse(&self) -> bool {
        self.term.mode().contains(TermMode::MOUSE_MODE) && self.pty().is_some()
    }

    fn send_mouse(&self, bytes: &[u8]) {
        if let Some(job) = self.pty() {
            job.write(bytes);
        }
    }

    /// The xterm button code of a GPUI mouse button.
    fn button_code(button: MouseButton) -> u8 {
        match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            // Back and forward keys are not mouse presses; xterm has no code for them.
            MouseButton::Navigate(_) => 3,
        }
    }

    /// Select the word under a double click, or the row under a triple click.
    fn select_at(&mut self, cell: Cell, clicks: usize) {
        let (glyphs, _) = self.row(cell.row);
        let (from, to) = if clicks >= 3 {
            (0, glyphs.iter().map(Glyph::width).sum())
        } else {
            word_around(&glyphs, cell.col)
        };
        self.selection = Some(Selection {
            anchor: Cell {
                row: cell.row,
                col: from,
            },
            head: Cell {
                row: cell.row,
                col: to,
            },
        });
    }

    fn render_row(&self, index: usize, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (glyphs, _) = self.row(index);
        let cursor = self
            .layout
            .cursor
            .filter(|cursor| cursor.row == index && self.focused)
            .map(|cursor| cursor.col);
        let selected = self.selection.and_then(|selection| selection.columns(index));
        let painter = RowPainter {
            metrics: self.metrics,
            palette,
        };
        painter
            .paint(&glyphs, cursor, selected)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let cell = this.cell(index, event.position.x);
                    // A program that asked for the mouse gets the click; Shift still selects.
                    if this.wants_mouse() && !event.modifiers.shift {
                        let bytes = this.mouse_bytes(
                            Self::button_code(event.button),
                            cell.col,
                            index,
                            event.modifiers,
                            false,
                        );
                        this.pressed = Some((Self::button_code(event.button), cell.col, index));
                        this.send_mouse(&bytes);
                        cx.notify();
                        return;
                    }
                    if event.click_count >= 2 {
                        this.select_at(cell, event.click_count);
                        this.selecting = false;
                    } else {
                        this.selection = Some(Selection {
                            anchor: cell,
                            head: cell,
                        });
                        this.selecting = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let cell = this.cell(index, event.position.x);
                if this.wants_mouse()
                    && !event.modifiers.shift
                    && let Some(button) = event.pressed_button
                    && this
                        .term
                        .mode()
                        .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
                {
                    let bytes = this.mouse_bytes(
                        32 + Self::button_code(button),
                        cell.col,
                        index,
                        event.modifiers,
                        false,
                    );
                    this.pressed = Some((Self::button_code(button), cell.col, index));
                    this.send_mouse(&bytes);
                    return;
                }
                if !this.selecting || event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(selection) = &mut this.selection
                    && selection.head != cell
                {
                    selection.head = cell;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let cell = this.cell(index, event.position.x);
                if this.wheel(index, cell.col, event, cx) {
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }
}

/// Draws one row: backgrounds, selection, cursor, then the characters at their columns.
struct RowPainter<'a> {
    metrics: Metrics,
    palette: &'a Palette,
}

impl RowPainter<'_> {
    fn x(&self, col: usize) -> Pixels {
        px(PAD_X) + self.metrics.char_width * col as f32
    }

    fn quad(&self, col: f32, top: f32, width: f32, height: f32, color: Hsla) -> Div {
        self.rect(col, top, width, height, color, 0.5, 0.0)
    }

    /// A block or box-drawing shape: a hair wider and taller, so shapes side by side and
    /// row over row meet with no seam of the background showing through.
    fn shape_quad(&self, col: f32, top: f32, width: f32, height: f32, color: Hsla) -> Div {
        self.rect(col, top, width, height, color, 1.0, 1.0)
    }

    fn rect(
        &self,
        col: f32,
        top: f32,
        width: f32,
        height: f32,
        color: Hsla,
        wide: f32,
        tall: f32,
    ) -> Div {
        let cell = self.metrics.char_width;
        let line = self.metrics.line_height;
        div()
            .absolute()
            .left(px(PAD_X) + cell * col)
            .top(line * top)
            .w(cell * width + px(wide))
            .h(line * height + px(tall))
            .bg(color)
    }

    fn paint(&self, glyphs: &[Glyph], cursor: Option<usize>, selected: Option<Range<usize>>) -> Div {
        let palette = self.palette;
        let mut back: Vec<Div> = Vec::new();
        let mut front: Vec<AnyElement> = Vec::new();
        let width: usize = glyphs.iter().map(Glyph::width).sum();
        // Backgrounds, merged into one quad per colour run so no seam shows between cells.
        let mut col = 0;
        let mut run: Option<(usize, usize, Hsla)> = None;
        for glyph in glyphs {
            let bg = glyph
                .style
                .highlight(palette)
                .and_then(|look| look.background_color);
            match (run, bg) {
                (Some((start, end, color)), Some(bg)) if end == col && color == bg => {
                    run = Some((start, col + glyph.width(), color));
                }
                (_, bg) => {
                    if let Some((start, end, color)) = run.take() {
                        back.push(self.quad(start as f32, 0.0, (end - start) as f32, 1.0, color));
                    }
                    run = bg.map(|bg| (col, col + glyph.width(), bg));
                }
            }
            col += glyph.width();
        }
        if let Some((start, end, color)) = run {
            back.push(self.quad(start as f32, 0.0, (end - start) as f32, 1.0, color));
        }
        if let Some(selected) = selected {
            let end = selected.end.min(width.max(selected.start + 1));
            if end > selected.start {
                let look = alpha(palette.accent, 0.4);
                back.push(self.quad(
                    selected.start as f32,
                    0.0,
                    (end - selected.start) as f32,
                    1.0,
                    look,
                ));
            }
        }
        if let Some(col) = cursor {
            let wide = glyph_at(glyphs, col).is_some_and(|glyph| glyph.wide);
            let span = if wide { 2.0 } else { 1.0 };
            back.push(self.quad(col as f32, 0.0, span, 1.0, palette.term_text()));
        }
        // Characters: runs of one style as one text, each run placed at its column.
        let mut text = String::new();
        let mut text_style = Style::default();
        let mut text_col = 0;
        let mut col = 0;
        for glyph in glyphs {
            let on_cursor = cursor == Some(col);
            let look = glyph.style.highlight(palette);
            let mut fg = look
                .and_then(|look| look.color)
                .unwrap_or_else(|| palette.term_text());
            if on_cursor {
                fg = palette.bg;
            }
            let character = glyph.text.chars().next().unwrap_or(' ');
            let shapes = shapes(character, self.metrics);
            // Symbols come from fallback fonts, often wider than a cell: each sits alone
            // at its column so the text after it does not shift.
            let symbol = !in_main_font(character);
            let alone = glyph.wide || on_cursor || symbol || shapes.is_some() || character == ' ';
            if alone || glyph.style != text_style {
                self.flush(&mut front, &mut text, text_style, text_col);
            }
            if let Some(shapes) = shapes {
                for (left, top, width, height, opacity) in shapes {
                    let color = alpha(fg, fg.a * opacity);
                    back.push(self.shape_quad(col as f32 + left, top, width, height, color));
                }
            } else if on_cursor || glyph.wide || symbol {
                front.push(self.text(&glyph.text, glyph.style, col, Some(fg)));
            } else if character != ' ' || glyph.style.underline {
                if text.is_empty() {
                    text_col = col;
                    text_style = glyph.style;
                }
                text.push_str(&glyph.text);
            }
            col += glyph.width();
        }
        self.flush(&mut front, &mut text, text_style, text_col);
        div()
            .relative()
            .h(self.metrics.line_height)
            .w_full()
            .children(back)
            .children(front)
    }

    fn flush(&self, front: &mut Vec<AnyElement>, text: &mut String, style: Style, col: usize) {
        if !text.is_empty() {
            front.push(self.text(text, style, col, None));
            text.clear();
        }
    }

    /// A run of text in one style, from column `col`.
    fn text(&self, text: &str, style: Style, col: usize, color: Option<Hsla>) -> AnyElement {
        let mut look = style.highlight(self.palette).unwrap_or_default();
        look.background_color = None;
        if color.is_some() {
            look.color = color;
        }
        div()
            .absolute()
            .left(self.x(col))
            .top_0()
            .h(self.metrics.line_height)
            .whitespace_nowrap()
            .child(StyledText::new(text.to_owned()).with_highlights([(0..text.len(), look)]))
            .into_any_element()
    }
}

/// Letters, digits and punctuation of the Latin scripts, which every monospace font draws
/// one cell wide; anything else may come from a fallback font.
fn in_main_font(character: char) -> bool {
    matches!(character, ' '..='\u{024F}' | '\u{2010}'..='\u{2027}' | '\u{20AC}')
}

/// A rectangle in a cell: left, top, width, height (in cells), and opacity.
type Shape = (f32, f32, f32, f32, f32);

/// Block and box-drawing characters as rectangles: left, top, width, height (in cells),
/// and opacity. Fonts leave gaps between rows; terminals draw these themselves.
fn shapes(character: char, metrics: Metrics) -> Option<Vec<Shape>> {
    let eighth = |count: u32| count as f32 / 8.0;
    let full = |opacity: f32| Some(vec![(0.0, 0.0, 1.0, 1.0, opacity)]);
    let quadrants = |ul: bool, ur: bool, ll: bool, lr: bool| {
        let mut parts = Vec::new();
        for (on, left, top) in [(ul, 0.0, 0.0), (ur, 0.5, 0.0), (ll, 0.0, 0.5), (lr, 0.5, 0.5)] {
            if on {
                parts.push((left, top, 0.5, 0.5, 1.0));
            }
        }
        Some(parts)
    };
    match character {
        '█' => full(1.0),
        '░' => full(0.25),
        '▒' => full(0.5),
        '▓' => full(0.75),
        '▀' => Some(vec![(0.0, 0.0, 1.0, 0.5, 1.0)]),
        '▔' => Some(vec![(0.0, 0.0, 1.0, eighth(1), 1.0)]),
        '▐' => Some(vec![(0.5, 0.0, 0.5, 1.0, 1.0)]),
        '▕' => Some(vec![(1.0 - eighth(1), 0.0, eighth(1), 1.0, 1.0)]),
        // Lower one eighth to seven eighths; `▄` is the lower half.
        '\u{2581}'..='\u{2587}' => {
            let count = character as u32 - 0x2580;
            Some(vec![(0.0, 1.0 - eighth(count), 1.0, eighth(count), 1.0)])
        }
        // Left seven eighths down to one eighth; `▌` is the left half.
        '\u{2589}'..='\u{258F}' => {
            let count = 8 - (character as u32 - 0x2588);
            Some(vec![(0.0, 0.0, eighth(count), 1.0, 1.0)])
        }
        '▖' => quadrants(false, false, true, false),
        '▗' => quadrants(false, false, false, true),
        '▘' => quadrants(true, false, false, false),
        '▝' => quadrants(false, true, false, false),
        '▙' => quadrants(true, false, true, true),
        '▚' => quadrants(true, false, false, true),
        '▛' => quadrants(true, true, true, false),
        '▜' => quadrants(true, true, false, true),
        '▞' => quadrants(false, true, true, false),
        '▟' => quadrants(false, true, true, true),
        _ => box_lines(character).map(|arms| box_shapes(arms, metrics)),
    }
}

/// The arms of a box-drawing character: left, right, up, down; 1 light, 2 heavy, 3 double.
fn box_lines(character: char) -> Option<[u8; 4]> {
    Some(match character {
        '─' => [1, 1, 0, 0],
        '━' => [2, 2, 0, 0],
        '═' => [3, 3, 0, 0],
        '│' => [0, 0, 1, 1],
        '┃' => [0, 0, 2, 2],
        '║' => [0, 0, 3, 3],
        '┌' | '╭' | '╔' => [0, 1, 0, 1],
        '┏' => [0, 2, 0, 2],
        '┐' | '╮' | '╗' => [1, 0, 0, 1],
        '┓' => [2, 0, 0, 2],
        '└' | '╰' | '╚' => [0, 1, 1, 0],
        '┗' => [0, 2, 2, 0],
        '┘' | '╯' | '╝' => [1, 0, 1, 0],
        '┛' => [2, 0, 2, 0],
        '├' | '╠' => [0, 1, 1, 1],
        '┣' => [0, 2, 2, 2],
        '┤' | '╣' => [1, 0, 1, 1],
        '┫' => [2, 0, 2, 2],
        '┬' | '╦' => [1, 1, 0, 1],
        '┳' => [2, 2, 0, 2],
        '┴' | '╩' => [1, 1, 1, 0],
        '┻' => [2, 2, 2, 0],
        '┼' | '╬' => [1, 1, 1, 1],
        '╋' => [2, 2, 2, 2],
        '╴' => [1, 0, 0, 0],
        '╶' => [0, 1, 0, 0],
        '╵' => [0, 0, 1, 0],
        '╷' => [0, 0, 0, 1],
        _ => return None,
    })
}

fn box_shapes(arms: [u8; 4], metrics: Metrics) -> Vec<Shape> {
    let cell_w = f32::from(metrics.char_width);
    let cell_h = f32::from(metrics.line_height);
    let light = (cell_w / 9.0).round().max(1.0);
    // In cells: thickness across and along.
    let thick = |weight: u8| if weight == 2 { light * 2.0 } else { light };
    let (center_x, center_y) = ((cell_w / 2.0).floor(), (cell_h / 2.0).floor());
    let mut parts = Vec::new();
    let mut horizontal = |from: f32, to: f32, weight: u8| {
        let t = thick(weight);
        let offsets: &[f32] = if weight == 3 { &[-light, light] } else { &[0.0] };
        for offset in offsets {
            let top = center_y - (t / 2.0).floor() + offset;
            parts.push((from / cell_w, top / cell_h, (to - from) / cell_w, t / cell_h, 1.0));
        }
    };
    let [left, right, up, down] = arms;
    if left > 0 {
        horizontal(0.0, center_x + thick(left.max(up).max(down)) / 2.0, left);
    }
    if right > 0 {
        horizontal(center_x - thick(right.max(up).max(down)) / 2.0, cell_w, right);
    }
    let mut vertical = |from: f32, to: f32, weight: u8| {
        let t = thick(weight);
        let offsets: &[f32] = if weight == 3 { &[-light, light] } else { &[0.0] };
        for offset in offsets {
            let x = center_x - (t / 2.0).floor() + offset;
            parts.push((x / cell_w, from / cell_h, t / cell_w, (to - from) / cell_h, 1.0));
        }
    };
    if up > 0 {
        vertical(0.0, center_y + thick(up.max(left).max(right)) / 2.0, up);
    }
    if down > 0 {
        vertical(center_y - thick(down.max(left).max(right)) / 2.0, cell_h, down);
    }
    parts
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        None
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        // Text being composed (IME) is taken once it is committed.
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let (family, size) = {
            let font = cx.global::<TermFont>();
            (font.family.clone(), px(font.size))
        };
        let text_system = window.text_system();
        let char_width = text_system
            .advance(text_system.resolve_font(&font(family.clone())), size, 'm')
            .map_or(size * 0.6, |advance| advance.width);
        self.metrics = Metrics {
            line_height: (size * 1.35).round(),
            char_width,
        };
        if self.branch_of != self.state.cwd {
            self.branch = shell::git_branch(&self.state.cwd);
            self.branch_of = self.state.cwd.clone();
        }
        let viewport = window.viewport_size();
        let width = viewport.width - px(PAD_X + SCROLLBAR);
        let height = viewport.height - px(crate::app::TITLE_BAR_HEIGHT + 2.0 * PAD_Y);
        let new_size = Size {
            columns: ((width / char_width).floor() as usize).max(20),
            lines: ((height / self.metrics.line_height).floor() as usize).max(4),
        };
        if new_size != self.size {
            self.size = new_size;
            self.term.resize(new_size);
            self.selection = None;
            if let Some(job) = self.pty() {
                job.resize(new_size.columns, new_size.lines);
            }
        }
        self.focused = self.focus.is_focused(window);
        self.adapt_theme(&palette, window, cx);
        self.lay_out();
        let count = self.row_count();
        if std::mem::take(&mut self.follow) && count > 0 {
            self.scroll.scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
        let rows = uniform_list(
            "rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let palette = Palette::of(cx);
                range
                    .map(|index| this.render_row(index, &palette, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .py(px(PAD_Y));
        let entity = cx.entity();
        let focus = self.focus.clone();
        div()
            .id("terminal")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.term_text())
            .font_family(family)
            .text_size(size)
            .line_height(self.metrics.line_height)
            .cursor(CursorStyle::IBeam)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    if let Some((code, col, row)) = this.pressed.take() {
                        let bytes = this.mouse_bytes(code, col, row, Modifiers::default(), true);
                        this.send_mouse(&bytes);
                    }
                    this.selecting = false;
                    let empty = this
                        .selection
                        .is_some_and(|selection| selection.anchor == selection.head);
                    if empty {
                        this.selection = None;
                    }
                    this.focus(window, cx);
                    cx.notify();
                }),
            )
            // Right click copies the selection, or pastes: as Windows Terminal does.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if !this.copy(cx) {
                        this.paste_clipboard(cx);
                    }
                    this.focus(window, cx);
                    cx.notify();
                }),
            )
            .child(rows)
            .child(Scrollbar::vertical(&self.scroll))
            .child(
                // Where typed text comes in, dead keys and the like done by the system.
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Keys as a terminal sends them to the program; `None` for text, which comes as typed.
fn pty_key(key: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    // xterm's modifier number: 1, plus 1 for Shift, 2 for Alt, 4 for Ctrl.
    let modifier = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.control);
    let arrow = |code: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{code}")
        } else if app_cursor {
            format!("\x1bO{code}")
        } else {
            format!("\x1b[{code}")
        }
    };
    let tilde = |number: u8| {
        if modifier > 1 {
            format!("\x1b[{number};{modifier}~")
        } else {
            format!("\x1b[{number}~")
        }
    };
    let text = match key.key.as_str() {
        "enter" if mods.shift || mods.alt => "\x1b\r".to_owned(),
        "enter" => "\r".to_owned(),
        "backspace" if mods.control => "\x08".to_owned(),
        "backspace" if mods.alt => "\x1b\x7f".to_owned(),
        "backspace" => "\x7f".to_owned(),
        "tab" if mods.shift => "\x1b[Z".to_owned(),
        "tab" => "\t".to_owned(),
        "escape" => "\x1b".to_owned(),
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" => arrow('H'),
        "end" => arrow('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => "\x1bOP".to_owned(),
        "f2" => "\x1bOQ".to_owned(),
        "f3" => "\x1bOR".to_owned(),
        "f4" => "\x1bOS".to_owned(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if mods.control && !mods.alt => "\x00".to_owned(),
        // Ctrl+Alt is AltGr on Windows: it types characters, they come as text.
        name if mods.control && !mods.alt => {
            let [byte] = name.as_bytes() else {
                return None;
            };
            let code = match byte {
                b'a'..=b'z' => byte - b'a' + 1,
                b'[' => 0x1b,
                b'\\' => 0x1c,
                b']' => 0x1d,
                b'^' | b'6' => 0x1e,
                b'_' | b'-' => 0x1f,
                b'@' | b'2' => 0,
                _ => return None,
            };
            return Some(vec![code]);
        }
        _ if mods.alt && !mods.control => format!("\x1b{}", key.key_char.as_deref()?),
        _ => return None,
    };
    Some(text.into_bytes())
}

/// The modifier bits of an xterm mouse report: Shift, Alt, then Ctrl.
fn mouse_modifiers(modifiers: Modifiers) -> u8 {
    u8::from(modifiers.shift) * 4 + u8::from(modifiers.alt) * 8 + u8::from(modifiers.control) * 16
}

/// An xterm mouse report: SGR form (`\e[<b;x;yM`) or the older three bytes; `release`
/// ends with `m` in the SGR form and reports button 3 in the old one.
fn report(
    sgr: bool,
    code: u8,
    col: usize,
    row: usize,
    modifiers: Modifiers,
    release: bool,
) -> Vec<u8> {
    let button = code + mouse_modifiers(modifiers);
    if sgr {
        format!(
            "\x1b[<{};{};{}{}",
            button,
            col + 1,
            row + 1,
            if release { 'm' } else { 'M' }
        )
        .into_bytes()
    } else {
        let button = if release { 3 } else { button };
        vec![
            0x1b,
            b'[',
            b'M',
            32 + button,
            32 + (col + 1).min(223) as u8,
            32 + (row + 1).min(223) as u8,
        ]
    }
}

fn blank(cell: &GridCell) -> bool {
    cell.c == ' '
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES)
}

/// A grid line as glyphs, its blank end cut off, or cut at column `limit`.
fn grid_row(
    row: &alacritty_terminal::grid::Row<GridCell>,
    columns: usize,
    limit: Option<usize>,
) -> (Vec<Glyph>, bool) {
    let wrapped = columns > 0 && row[Column(columns - 1)].flags.contains(Flags::WRAPLINE);
    let used = (0..columns)
        .rev()
        .find(|col| !blank(&row[Column(*col)]))
        .map_or(0, |col| col + 1);
    let end = limit.map_or(used, |limit| limit.min(columns));
    let mut glyphs = Vec::with_capacity(end);
    for col in 0..end {
        let cell = &row[Column(col)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let mut text = String::new();
        let hidden = cell.flags.intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER);
        text.push(if hidden { ' ' } else { cell.c });
        if let Some(extra) = cell.zerowidth() {
            text.extend(extra);
        }
        glyphs.push(Glyph {
            text,
            style: style_of(cell),
            wide: cell.flags.contains(Flags::WIDE_CHAR) && col + 1 < columns,
        });
    }
    (glyphs, wrapped)
}

/// Styled text as glyphs, wide characters taking two columns.
fn glyphs(line: &Line) -> Vec<Glyph> {
    let mut out: Vec<Glyph> = Vec::new();
    for (at, character) in line.text.char_indices() {
        let width = character.width().unwrap_or(0);
        if width == 0 {
            if let Some(last) = out.last_mut() {
                last.text.push(character);
            }
            continue;
        }
        let style = line
            .spans
            .iter()
            .find(|span| span.range.contains(&at))
            .map_or_else(Style::default, |span| span.style);
        out.push(Glyph {
            text: character.to_string(),
            style,
            wide: width > 1,
        });
    }
    out
}

/// Cut glyphs into rows of `columns`; also where glyph `mark` (or the end) lands.
fn wrap(glyphs: Vec<Glyph>, columns: usize, mark: usize) -> (Vec<Vec<Glyph>>, Cell) {
    let mut rows = vec![Vec::new()];
    let mut col = 0;
    let mut at = None;
    for (index, glyph) in glyphs.into_iter().enumerate() {
        if col + glyph.width() > columns {
            rows.push(Vec::new());
            col = 0;
        }
        if index == mark {
            at = Some(Cell {
                row: rows.len() - 1,
                col,
            });
        }
        col += glyph.width();
        if let Some(row) = rows.last_mut() {
            row.push(glyph);
        }
    }
    let at = at.unwrap_or_else(|| {
        if col >= columns {
            rows.push(Vec::new());
            col = 0;
        }
        Cell {
            row: rows.len() - 1,
            col,
        }
    });
    (rows, at)
}

/// The glyph covering column `col`.
fn glyph_at(glyphs: &[Glyph], col: usize) -> Option<&Glyph> {
    let mut at = 0;
    glyphs.iter().find(|glyph| {
        let found = (at..at + glyph.width()).contains(&col);
        at += glyph.width();
        found
    })
}

/// The text of the glyphs starting in `columns`.
fn text_in(glyphs: &[Glyph], columns: Range<usize>) -> String {
    let mut text = String::new();
    let mut col = 0;
    for glyph in glyphs {
        if columns.contains(&col) {
            text.push_str(&glyph.text);
        }
        col += glyph.width();
    }
    text
}

/// Columns of the word around `col`: a run of non-blank characters.
fn word_around(glyphs: &[Glyph], col: usize) -> (usize, usize) {
    let mut starts = Vec::with_capacity(glyphs.len());
    let mut at = 0;
    for glyph in glyphs {
        starts.push(at);
        at += glyph.width();
    }
    let Some(index) = starts.iter().rposition(|start| *start <= col).filter(|_| col < at) else {
        return (col, col);
    };
    let word = |glyph: &Glyph| !glyph.text.starts_with(char::is_whitespace);
    if !word(&glyphs[index]) {
        return (starts[index], starts[index] + glyphs[index].width());
    }
    let first = (0..=index)
        .rev()
        .take_while(|i| word(&glyphs[*i]))
        .last()
        .unwrap_or(index);
    let last = (index..glyphs.len())
        .take_while(|i| word(&glyphs[*i]))
        .last()
        .unwrap_or(index);
    (starts[first], starts[last] + glyphs[last].width())
}

fn tint(color: Color) -> (Tint, bool) {
    match color {
        Color::Spec(Rgb { r, g, b }) => (Tint::Rgb(r, g, b), false),
        Color::Indexed(index) => (Tint::Index(index), false),
        Color::Named(name) => {
            let index = name as usize;
            let dim_black = NamedColor::DimBlack as usize;
            match index {
                0..16 => (Tint::Index(index as u8), false),
                _ if (dim_black..dim_black + 8).contains(&index) => {
                    (Tint::Index((index - dim_black) as u8), true)
                }
                _ => (Tint::Default, name == NamedColor::DimForeground),
            }
        }
    }
}

fn style_of(cell: &GridCell) -> Style {
    let (fg, dim_fg) = tint(cell.fg);
    let (bg, _) = tint(cell.bg);
    let flags = cell.flags;
    Style {
        fg,
        bg,
        bold: flags.contains(Flags::BOLD),
        dim: flags.contains(Flags::DIM) || dim_fg,
        italic: flags.contains(Flags::ITALIC),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        inverse: flags.contains(Flags::INVERSE),
    }
}

fn to_rgb(color: Hsla) -> Rgb {
    let rgba = color.to_rgb();
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb {
        r: byte(rgba.r),
        g: byte(rgba.g),
        b: byte(rgba.b),
    }
}

/// How bright a colour is, from 0 (black) to 1 (white), as the eye sees it.
fn luminance(rgb: Rgb) -> f32 {
    let channel = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
}

/// The folder as shown: the home folder as `~`.
fn short_path(path: &std::path::Path) -> String {
    let full = path.to_string_lossy().into_owned();
    match shell::home().map(|home| home.to_string_lossy().into_owned()) {
        Some(home) if full.starts_with(&home) => format!("~{}", &full[home.len()..]),
        _ => full,
    }
}

fn previous_char(text: &str, at: usize) -> usize {
    text[..at]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_char(text: &str, at: usize) -> usize {
    text[at..]
        .chars()
        .next()
        .map_or(at, |character| at + character.len_utf8())
}

/// Start of the word before `at`, as Ctrl+Left and Ctrl+Backspace go.
fn word_start(text: &str, at: usize) -> usize {
    let before = text[..at].trim_end();
    before.rfind(' ').map_or(0, |space| space + 1)
}

/// End of the word after `at`, as Ctrl+Right goes.
fn word_end(text: &str, at: usize) -> usize {
    let skipped = text[at..].len() - text[at..].trim_start().len();
    let from = at + skipped;
    text[from..].find(' ').map_or(text.len(), |space| from + space)
}

#[cfg(test)]
mod tests {
    // Explicit, so GPUI's `test` macro from the glob import does not shadow it.
    use core::prelude::v1::test;

    use super::*;

    fn plain(text: &str) -> Vec<Glyph> {
        let mut line = Line::default();
        line.push(text, Style::default());
        glyphs(&line)
    }

    fn texts(rows: &[Vec<Glyph>]) -> Vec<String> {
        rows.iter().map(|row| text_in(row, 0..usize::MAX)).collect()
    }

    #[test]
    fn rows_are_cut_at_the_width_wide_characters_whole() {
        let (rows, at) = wrap(plain("abcdéf"), 3, 4);
        assert_eq!(texts(&rows), ["abc", "déf"]);
        assert_eq!(at, Cell { row: 1, col: 1 });
        // A wide character never straddles two rows.
        let (rows, _) = wrap(plain("ab漢c"), 3, 0);
        assert_eq!(texts(&rows), ["ab", "漢c"]);
        // The cursor after a full row goes to the next one.
        let (rows, at) = wrap(plain("abc"), 3, 3);
        assert_eq!(rows.len(), 2);
        assert_eq!(at, Cell { row: 1, col: 0 });
    }

    #[test]
    fn a_selection_spans_its_rows() {
        let selection = Selection {
            anchor: Cell { row: 3, col: 2 },
            head: Cell { row: 1, col: 4 },
        };
        assert_eq!(selection.columns(0), None);
        assert_eq!(selection.columns(1), Some(4..usize::MAX));
        assert_eq!(selection.columns(2), Some(0..usize::MAX));
        assert_eq!(selection.columns(3), Some(0..2));
        assert_eq!(text_in(&plain("a漢bc"), 1..4), "漢b");
    }

    #[test]
    fn double_click_takes_the_word() {
        let row = plain("git commit -m");
        assert_eq!(word_around(&row, 5), (4, 10));
        assert_eq!(word_around(&row, 0), (0, 3));
        assert_eq!(word_around(&row, 3), (3, 4));
        assert_eq!(word_around(&row, 40), (40, 40));
    }

    #[test]
    fn words_for_ctrl_arrows() {
        let text = "git commit  -m";
        assert_eq!(word_start(text, text.len()), 12);
        assert_eq!(word_start(text, 12), 4);
        assert_eq!(word_end(text, 0), 3);
        assert_eq!(word_end(text, 3), 10);
        assert_eq!(previous_char("é", 2), 0);
    }

    #[test]
    fn blocks_and_boxes_are_drawn_as_shapes() {
        let metrics = Metrics {
            line_height: px(18.0),
            char_width: px(8.0),
        };
        assert_eq!(shapes('█', metrics), Some(vec![(0.0, 0.0, 1.0, 1.0, 1.0)]));
        assert_eq!(shapes('▌', metrics), Some(vec![(0.0, 0.0, 0.5, 1.0, 1.0)]));
        assert_eq!(shapes('▁', metrics), Some(vec![(0.0, 0.875, 1.0, 0.125, 1.0)]));
        assert_eq!(shapes('▛', metrics).map(|parts| parts.len()), Some(3));
        // A vertical line runs the whole height of the row: no gap with the next.
        let line = shapes('│', metrics).unwrap();
        assert!(line.iter().any(|part| part.1 == 0.0) && line.iter().any(|part| part.1 + part.3 >= 1.0));
        assert_eq!(shapes('a', metrics), None);
    }

    #[test]
    fn keys_reach_programs_as_a_terminal_sends_them() {
        let key = |text: &'static str| Keystroke::parse(text).unwrap();
        assert_eq!(pty_key(&key("up"), false), Some(b"\x1b[A".to_vec()));
        assert_eq!(pty_key(&key("up"), true), Some(b"\x1bOA".to_vec()));
        assert_eq!(pty_key(&key("ctrl-c"), false), Some(vec![3]));
        assert_eq!(pty_key(&key("ctrl-left"), false), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(pty_key(&key("enter"), false), Some(b"\r".to_vec()));
        assert_eq!(pty_key(&key("a"), false), None);
    }

    #[test]
    fn the_shell_writes_its_prompt_into_the_grid() {
        let size = Size {
            columns: 20,
            lines: 5,
        };
        let mut term = Term::new(Config::default(), &size, Listener::default());
        let mut processor: Processor = Processor::new();
        processor.advance(
            &mut term,
            "\x1b[38;5;12m~ > \x1b[0m\x1b[1mls\x1b[0m\r\nfile 漢\r\n".as_bytes(),
        );
        let (row, wrapped) = grid_row(&term.grid()[GridLine(0)], 20, None);
        assert_eq!(text_in(&row, 0..usize::MAX), "~ > ls");
        assert!(!wrapped);
        assert_eq!(row[0].style.fg, Tint::Index(12));
        assert!(row[4].style.bold);
        let (row, _) = grid_row(&term.grid()[GridLine(1)], 20, None);
        assert_eq!(text_in(&row, 0..usize::MAX), "file 漢");
        assert!(row[5].wide);
        assert_eq!(term.grid().cursor.point.line, GridLine(2));
    }

    #[test]
    fn mouse_reports_use_the_sgr_form_when_asked() {
        let none = Modifiers::default();
        assert_eq!(report(true, 0, 4, 2, none, false), b"\x1b[<0;5;3M".to_vec());
        assert_eq!(report(true, 0, 4, 2, none, true), b"\x1b[<0;5;3m".to_vec());
        assert_eq!(report(true, 64, 0, 0, none, false), b"\x1b[<64;1;1M".to_vec());
        // The old form: release is button 3, coordinates in a printable byte.
        assert_eq!(
            report(false, 0, 0, 0, none, true),
            vec![0x1b, b'[', b'M', 35, 33, 33]
        );
        assert_eq!(
            report(false, 65, 0, 0, none, false),
            vec![0x1b, b'[', b'M', 97, 33, 33]
        );
    }

    #[test]
    fn light_and_dark_follow_luminance() {
        assert!(luminance(Rgb { r: 8, g: 8, b: 8 }) < 0.5);
        assert!(luminance(Rgb {
            r: 250,
            g: 250,
            b: 250
        }) > 0.5);
    }

    #[test]
    #[ignore = "requires an installed Vim and a working pseudo-terminal"]
    fn real_vim_saves_a_file_through_the_pty() {
        use std::time::{Duration, Instant};
        let mut state = State::new();
        state.cwd = std::env::temp_dir();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!("godshell-vim-{unique}.txt");
        let invocation =
            crate::shell::parse::parse(&format!("vim -Nu NONE -i NONE -n {name}")).unwrap();
        let (program, args) = interactive_call(&invocation, &state).unwrap();
        let vim = state
            .find_program(&program)
            .expect("install Vim or Git for Windows");
        let mut job = PtyJob::start(&vim, &args, &state, 80, 24).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let size = Size {
            columns: 80,
            lines: 24,
        };
        let listener = Listener::default();
        let mut term = Term::new(Config::default(), &size, listener.clone());
        let mut processor: Processor = Processor::new();
        let mut screen = Vec::new();
        let mut typed = false;
        while Instant::now() < deadline {
            match job.events.try_recv() {
                Ok(PtyOutput::Bytes(bytes)) => {
                    processor.advance(&mut term, &bytes);
                    for event in listener.0.borrow_mut().drain(..) {
                        if let Event::PtyWrite(reply) = event {
                            job.write(reply.as_bytes());
                        }
                    }
                    screen.extend(bytes);
                    if !typed && screen.windows(name.len()).any(|part| part == name.as_bytes()) {
                        assert!(term.mode().contains(TermMode::ALT_SCREEN));
                        job.write(b":split\r\x17qiGodShell runs real Vim\x1b:wq\r");
                        typed = true;
                    }
                }
                Ok(PtyOutput::Exited(status)) => {
                    job.close();
                    assert_eq!(status, 0, "{}", String::from_utf8_lossy(&screen));
                    let path = state.cwd.join(name);
                    let saved = std::fs::read_to_string(&path).unwrap();
                    std::fs::remove_file(path).unwrap();
                    assert_eq!(saved.trim_end(), "GodShell runs real Vim");
                    return;
                }
                Ok(PtyOutput::Closed) | Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(async_channel::TryRecvError::Closed) => break,
            }
        }
        panic!("Vim did not save and quit: {}", String::from_utf8_lossy(&screen));
    }
}

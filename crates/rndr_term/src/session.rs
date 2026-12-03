//! PTY, parser, and the terminal state machine.
//!
//! The PTY reader advances the session's emulator one bounded chunk at a time.
//! The UI samples that same state for presentation and serializes input and
//! resize with the parser. Neither PTY reads nor text shaping hold its lock.

mod pty_input;

use pty_input::PtyInput;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Side;
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config as TermOptions, Term, TermMode};
use alacritty_terminal::vte::ansi::{Processor, Rgb};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use rndr_core::Wake;

use crate::screen;

pub struct Listener {
    shared: Arc<Shared>,
    reply: Arc<Mutex<Reply>>,
}

impl Listener {
    fn write_reply(&self, bytes: &str) {
        self.shared.input.push(bytes.as_bytes());
        self.shared.request_frame();
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if self.shared.restoring.load(Ordering::Relaxed) {
            // The title is durable state. Bells, clipboard operations and terminal
            // replies belong to the original live exchange.
            match event {
                Event::Title(title) => lock(&self.shared.notes).title = Some(title),
                Event::ResetTitle => lock(&self.shared.notes).title = Some(String::new()),
                _ => {}
            }
            return;
        }
        match event {
            Event::PtyWrite(text) => self.write_reply(&text),
            Event::Title(title) => note(&self.shared, Note::Title(title)),
            Event::ResetTitle => note(&self.shared, Note::Title(String::new())),
            Event::ClipboardStore(_, text) => note(&self.shared, Note::Copy(text)),
            Event::ClipboardLoad(_, reply) => {
                let clip = lock(&self.reply).clipboard.clone();
                self.write_reply(&reply(&clip));
            }
            Event::ColorRequest(index, reply) => {
                let rgb = lock(&self.reply).color(index);
                self.write_reply(&reply(rgb));
            }
            Event::TextAreaSizeRequest(reply) => {
                let size = lock(&self.reply).size;
                self.write_reply(&reply(size));
            }
            Event::Bell => note(&self.shared, Note::Bell),
            Event::Wakeup | Event::MouseCursorDirty | Event::CursorBlinkingChange => {
                self.shared.request_frame();
            }
            Event::Exit | Event::ChildExit(_) => {
                self.shared.eof.store(true, Ordering::Release);
                self.shared.request_frame();
            }
        }
    }
}

struct Reply {
    size: WindowSize,
    clipboard: String,
    colors: Colors,
    palette: screen::TerminalPalette,
}

impl Reply {
    fn color(&self, index: usize) -> Rgb {
        screen::color_slot(&self.colors, index).unwrap_or_else(|| self.palette.report(index))
    }
}

enum Note {
    Title(String),
    Copy(String),
    Bell,
}

#[derive(Default)]
struct PendingNotes {
    title: Option<String>,
    copy: Option<String>,
    bell: bool,
}

struct Shared {
    input: PtyInput,
    restoring: AtomicBool,
    frame_pending: AtomicBool,
    notes: Mutex<PendingNotes>,
    eof: AtomicBool,
    shutdown: AtomicBool,
    wake: Arc<dyn Wake>,
}

impl Shared {
    fn request_frame(&self) {
        if !self.frame_pending.swap(true, Ordering::AcqRel) {
            self.wake.wake();
        }
    }
}

fn note(shared: &Shared, item: Note) {
    let mut pending = lock(&shared.notes);
    match item {
        Note::Title(title) => pending.title = Some(title),
        Note::Copy(text) => pending.copy = Some(text),
        Note::Bell => pending.bell = true,
    }
    drop(pending);
    shared.request_frame();
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

pub struct TermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

pub struct OpenOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<std::path::PathBuf>,
    pub scrollback: usize,
    pub clipboard: String,
    pub cell: (f32, f32),
    pub cols: u16,
    pub rows: u16,
    pub offline: bool,
    pub wake: Arc<dyn Wake>,
}

struct Emulator {
    reply: Arc<Mutex<Reply>>,
    term: Term<Listener>,
    parser: Processor,
}

impl Emulator {
    fn feed(&mut self, bytes: &[u8]) {
        lock(&self.reply).colors = *self.term.colors();
        self.parser.advance(&mut self.term, bytes);
    }
}

pub struct Session {
    shared: Arc<Shared>,
    reply: Arc<Mutex<Reply>>,
    writer: Option<JoinHandle<()>>,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    emulator: Arc<Mutex<Emulator>>,
    thread: Option<JoinHandle<()>>,
    pub cols: u16,
    pub rows: u16,
    pub cell_w: f32,
    pub cell_h: f32,
    reaped: bool,
    pub selecting: bool,
    pub cursor_blinks: bool,
    /// When set, the cell pitch stays at the value passed to [`Session::open`].
    pub pin_cell: bool,
    /// Bytes written while no PTY is attached.
    pub offline_out: Vec<u8>,
}

pub struct Pump {
    pub title: Option<String>,
    pub bell: bool,
    pub copy: Option<String>,
    pub exit: Option<Option<i32>>,
}

impl Session {
    pub fn open(options: OpenOptions) -> Result<Self, String> {
        let (cell_w, cell_h) = options.cell;
        let cols = options.cols.max(2);
        let rows = options.rows.max(1);
        let shared = Arc::new(Shared {
            input: PtyInput::default(),
            restoring: AtomicBool::new(false),
            frame_pending: AtomicBool::new(false),
            notes: Mutex::default(),
            eof: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            wake: options.wake,
        });
        let reply = Arc::new(Mutex::new(Reply {
            size: window_size(cols, rows, cell_w, cell_h),
            clipboard: options.clipboard,
            colors: Colors::default(),
            palette: screen::TerminalPalette::default(),
        }));
        let listener = Listener {
            shared: Arc::clone(&shared),
            reply: Arc::clone(&reply),
        };
        let term_options = TermOptions {
            scrolling_history: options.scrollback,
            ..TermOptions::default()
        };
        let term = Term::new(
            term_options,
            &TermSize {
                columns: cols as usize,
                screen_lines: rows as usize,
            },
            listener,
        );
        let emulator = Arc::new(Mutex::new(Emulator {
            term,
            parser: Processor::new(),
            reply: reply.clone(),
        }));
        if options.offline {
            return Ok(Self {
                shared,
                reply,
                writer: None,
                master: None,
                child: None,
                emulator,
                thread: None,
                cols,
                rows,
                cell_w,
                cell_h,
                reaped: true,
                selecting: false,
                cursor_blinks: false,
                pin_cell: false,
                offline_out: Vec::new(),
            });
        }

        let pty = native_pty_system();
        let size = pty_size(cols, rows, cell_w, cell_h);
        let pair = pty.openpty(size).map_err(|err| err.to_string())?;
        let mut command = CommandBuilder::new(options.program);
        for arg in &options.args {
            command.arg(arg);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Some(cwd) = &options.cwd {
            command.cwd(cwd);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|err| err.to_string())?;
        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| err.to_string())?;
        let writer = pair.master.take_writer().map_err(|err| err.to_string())?;
        let mut session = Self {
            shared,
            reply,
            writer: None,
            master: Some(pair.master),
            child: Some(child),
            emulator,
            thread: None,
            cols,
            rows,
            cell_w,
            cell_h,
            reaped: false,
            selecting: false,
            cursor_blinks: false,
            pin_cell: false,
            offline_out: Vec::new(),
        };
        let shared = session.shared.clone();
        session.writer = Some(
            std::thread::Builder::new()
                .name("rndr-term-write".into())
                .spawn(move || shared.input.run(writer))
                .map_err(|err| err.to_string())?,
        );
        let shared = session.shared.clone();
        let emulator = session.emulator.clone();
        session.thread = Some(
            std::thread::Builder::new()
                .name("rndr-term-read".into())
                .spawn(move || read_loop(reader, shared, emulator))
                .map_err(|err| err.to_string())?,
        );
        Ok(session)
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: f32, cell_h: f32) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            let pitch = (cell_w - self.cell_w).abs() > 0.5 || (cell_h - self.cell_h).abs() > 0.5;
            self.cell_w = cell_w;
            self.cell_h = cell_h;
            if pitch {
                if let Some(master) = &self.master {
                    let _ = master.resize(pty_size(cols, rows, cell_w, cell_h));
                }
                lock(&self.reply).size = window_size(cols, rows, cell_w, cell_h);
            }
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.cell_w = cell_w;
        self.cell_h = cell_h;
        {
            let mut emulator = lock(&self.emulator);
            emulator.term.resize(TermSize {
                columns: cols as usize,
                screen_lines: rows as usize,
            });
            lock(&self.reply).size = window_size(cols, rows, cell_w, cell_h);
        }
        if let Some(master) = &self.master {
            let _ = master.resize(pty_size(cols, rows, cell_w, cell_h));
        }
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        {
            let mut emulator = lock(&self.emulator);
            emulator.term.scroll_display(Scroll::Bottom);
            emulator.term.selection = None;
        }
        self.selecting = false;
        self.write_raw(bytes);
    }

    fn write_raw(&mut self, bytes: &[u8]) {
        if self.writer.is_some() {
            self.shared.input.write_and_flush(bytes);
        } else {
            self.offline_out.extend_from_slice(bytes);
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        lock(&self.emulator).feed(bytes);
    }

    pub fn publish(&mut self, grid: &mut rndr_core::MonoGrid, palette: &screen::TerminalPalette) {
        let mut emulator = lock(&self.emulator);
        self.cursor_blinks = emulator.term.cursor_style().blinking;
        screen::publish(&mut emulator.term, grid, palette);
        let mut reply = lock(&self.reply);
        if reply.palette != *palette {
            reply.palette = *palette;
        }
    }

    pub fn pump(&mut self, clipboard: &str) -> Pump {
        // Re-arm before observing state so output racing publication can wake
        // the following frame.
        self.shared.frame_pending.store(false, Ordering::Release);
        self.prepare_reply(clipboard);
        let (title, bell, copy) = self.flush_notes();
        let exit = self.poll_exit();
        Pump {
            title,
            bell,
            copy,
            exit,
        }
    }

    pub fn modes(&self) -> TermMode {
        *lock(&self.emulator).term.mode()
    }

    pub(super) fn set_restoring(&self, restoring: bool) {
        self.shared.restoring.store(restoring, Ordering::Relaxed);
    }

    pub fn writer_open(&self) -> bool {
        self.writer.is_some()
    }

    pub fn alt_scroll(&self) -> bool {
        let mode = self.modes();
        mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL)
    }

    pub fn scroll_by(&mut self, lines: i32) {
        if lines != 0 {
            lock(&self.emulator)
                .term
                .scroll_display(Scroll::Delta(lines));
        }
    }

    pub fn scroll_page(&mut self, up: bool) {
        let lines = (self.rows.saturating_sub(1) as i32).max(1);
        self.scroll_by(if up { lines } else { -lines });
    }

    pub fn selection_text(&self) -> Option<String> {
        lock(&self.emulator)
            .term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    pub fn start_selection(&mut self, col: usize, row: usize, extend: bool) {
        let mut emulator = lock(&self.emulator);
        let term = &mut emulator.term;
        let point = screen::cell_to_point(term, col, row);
        if extend {
            if let Some(selection) = term.selection.as_mut() {
                selection.update(point, Side::Right);
                return;
            }
        }
        term.selection = Some(Selection::new(SelectionType::Simple, point, Side::Left));
        self.selecting = true;
    }

    pub fn drag_selection(&mut self, col: usize, row: usize) {
        let mut emulator = lock(&self.emulator);
        let term = &mut emulator.term;
        let point = screen::cell_to_point(term, col, row);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    }

    pub(super) fn prepare_reply(&self, clipboard: &str) {
        let mut reply = lock(&self.reply);
        clipboard.clone_into(&mut reply.clipboard);
        reply.size = window_size(self.cols, self.rows, self.cell_w, self.cell_h);
    }

    fn flush_notes(&mut self) -> (Option<String>, bool, Option<String>) {
        let pending = std::mem::take(&mut *lock(&self.shared.notes));
        if self.writer.is_none() {
            self.offline_out.extend(self.shared.input.take_offline());
        }
        (pending.title, pending.bell, pending.copy)
    }

    fn poll_exit(&mut self) -> Option<Option<i32>> {
        if self.reaped {
            return None;
        }
        let child = self.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                self.reaped = true;
                let code = if status.signal().is_some() {
                    None
                } else {
                    Some(status.exit_code() as i32)
                };
                Some(code)
            }
            Ok(None) => None,
            Err(_) => {
                self.reaped = true;
                Some(None)
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.shared.input.close();
        if !self.reaped {
            #[cfg(unix)]
            if let Some(master) = &self.master {
                if let Some(pid) = master.process_group_leader() {
                    unsafe {
                        libc::kill(-pid, libc::SIGHUP);
                    }
                }
            }
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
            }
        }
        // On Windows the reader is blocked in `ReadFile` on the ConPTY output
        // pipe. That call returns when the master drops (`ClosePseudoConsole`).
        // Joining first never comes back, and `close_terminal` hangs.
        self.master.take();
        if !self.reaped {
            if let Some(child) = self.child.as_mut() {
                let _ = child.wait();
                self.reaped = true;
            }
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_loop(
    mut reader: Box<dyn Read + Send>,
    shared: Arc<Shared>,
    emulator: Arc<Mutex<Emulator>>,
) {
    let mut buf = [0u8; 32 * 1024];
    while !shared.shutdown.load(Ordering::Acquire) {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                lock(&emulator).feed(&buf[..n]);
                shared.request_frame();
                shared.input.wait_for_space();
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    shared.eof.store(true, Ordering::Release);
    shared.request_frame();
}

fn pty_size(cols: u16, rows: u16, cell_w: f32, cell_h: f32) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: pixels(cell_w, cols),
        pixel_height: pixels(cell_h, rows),
    }
}

fn pixels(cell: f32, count: u16) -> u16 {
    let value = cell.max(1.0) * f32::from(count);
    if value.is_finite() {
        (value as u16).max(1)
    } else {
        1
    }
}

fn window_size(cols: u16, rows: u16, cell_w: f32, cell_h: f32) -> WindowSize {
    WindowSize {
        num_cols: cols,
        num_lines: rows,
        cell_width: pixels(cell_w, 1),
        cell_height: pixels(cell_h, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn offline_session() -> Session {
        Session::open(OpenOptions {
            program: String::new(),
            args: vec![],
            cwd: None,
            scrollback: 100,
            clipboard: String::new(),
            cell: (16., 16.),
            cols: 20,
            rows: 5,
            offline: true,
            wake: Arc::new(rndr_core::NopWake),
        })
        .unwrap()
    }

    #[test]
    fn reader_and_writer_exchange_queries_without_frames() {
        use std::io::Write;

        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                lock(&self.0).extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut session = offline_session();
        let captured = Capture::default();
        let writer = captured.clone();
        let shared = session.shared.clone();
        session.writer = Some(std::thread::spawn(move || {
            shared.input.run(Box::new(writer))
        }));
        let count = 65536;
        let queries = std::io::Cursor::new(b"\x1b[5n\x1b[6n".repeat(count));
        let shared = session.shared.clone();
        let emulator = session.emulator.clone();
        session.thread = Some(std::thread::spawn(move || {
            read_loop(Box::new(queries), shared, emulator)
        }));
        let expected = b"\x1b[0n\x1b[1;1R".repeat(count);
        let start = Instant::now();
        while lock(&captured.0).len() < expected.len() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(*lock(&captured.0), expected);
    }

    #[test]
    fn reader_parses_past_a_frame_of_output_without_pumping() {
        let mut session = offline_session();
        let mut output = b"some output\r\n".repeat(20_000);
        output.extend_from_slice(b"\x1b[Hdone\x1b]2;first\x07\x1b]2;last\x07\x07");
        read_loop(
            Box::new(std::io::Cursor::new(output)),
            session.shared.clone(),
            session.emulator.clone(),
        );
        let mut grid = rndr_core::MonoGrid::blank(20, 5, 8., 16.);
        session.publish(&mut grid, &screen::TerminalPalette::default());
        assert_eq!(
            grid.cells[..4]
                .iter()
                .map(|cell| cell.ch)
                .collect::<String>(),
            "done"
        );
        let pump = session.pump("");
        assert_eq!(pump.title.as_deref(), Some("last"));
        assert!(pump.bell);
        assert!(!session.pump("").bell);
    }

    #[cfg(unix)]
    #[test]
    fn interrupt_during_a_flood_drains_within_a_second() {
        let wake: Arc<dyn Wake> = Arc::new(rndr_core::NopWake);
        let mut session = Session::open(OpenOptions {
            program: "sh".into(),
            args: vec![
                "-c".into(),
                "while true; do printf 'flood line with some text ABCDEFGHIJ\\n'; done".into(),
            ],
            cwd: None,
            scrollback: 1_000,
            clipboard: String::new(),
            cell: (16., 16.),
            cols: 80,
            rows: 24,
            offline: false,
            wake,
        })
        .expect("pty");
        let start = Instant::now();
        while !session.shared.frame_pending.load(Ordering::Acquire)
            && start.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            session.shared.frame_pending.load(Ordering::Acquire),
            "flood produced no output"
        );
        let recover = Instant::now();
        session.write_bytes(b"\x03");
        // `pump` reports the exit once. Bytes read after that still have to drain.
        let mut saw_exit = false;
        loop {
            let pump = session.pump("");
            saw_exit |= pump.exit.is_some();
            if saw_exit && session.shared.eof.load(Ordering::Acquire) {
                break;
            }
            assert!(
                recover.elapsed() < Duration::from_secs(1),
                "still draining after {:?}",
                recover.elapsed()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

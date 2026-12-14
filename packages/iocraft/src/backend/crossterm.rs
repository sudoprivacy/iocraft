//! The built-in crossterm terminal backend and compatibility conversions.

use super::{Passthrough, TerminalBackend};
use crate::{
    canvas::Canvas,
    color::Color,
    element::Output,
    event::{
        KeyCode, KeyEventKind, KeyModifiers, MediaKeyCode, ModifierKeyCode, MouseButton,
        MouseEventKind,
    },
    terminal::{FullscreenMouseEvent, KeyEvent, TerminalEvent},
};
use ::crossterm::event as ct;
use ::crossterm::{
    cursor,
    event::{self, Event, EventStream},
    terminal, Command, ExecutableCommand, QueueableCommand,
};
use futures::{
    future,
    stream::{self, BoxStream},
    Stream, StreamExt,
};
use std::{
    io::{self, stdin, IsTerminal, Write},
    mem,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

mod output;
mod row_diff;
use output::FrameWriter;

impl From<ct::MediaKeyCode> for MediaKeyCode {
    fn from(c: ct::MediaKeyCode) -> Self {
        match c {
            ct::MediaKeyCode::Play => Self::Play,
            ct::MediaKeyCode::Pause => Self::Pause,
            ct::MediaKeyCode::PlayPause => Self::PlayPause,
            ct::MediaKeyCode::Reverse => Self::Reverse,
            ct::MediaKeyCode::Stop => Self::Stop,
            ct::MediaKeyCode::FastForward => Self::FastForward,
            ct::MediaKeyCode::Rewind => Self::Rewind,
            ct::MediaKeyCode::TrackNext => Self::TrackNext,
            ct::MediaKeyCode::TrackPrevious => Self::TrackPrevious,
            ct::MediaKeyCode::Record => Self::Record,
            ct::MediaKeyCode::LowerVolume => Self::LowerVolume,
            ct::MediaKeyCode::RaiseVolume => Self::RaiseVolume,
            ct::MediaKeyCode::MuteVolume => Self::MuteVolume,
        }
    }
}

impl From<MediaKeyCode> for ct::MediaKeyCode {
    fn from(c: MediaKeyCode) -> Self {
        match c {
            MediaKeyCode::Play => Self::Play,
            MediaKeyCode::Pause => Self::Pause,
            MediaKeyCode::PlayPause => Self::PlayPause,
            MediaKeyCode::Reverse => Self::Reverse,
            MediaKeyCode::Stop => Self::Stop,
            MediaKeyCode::FastForward => Self::FastForward,
            MediaKeyCode::Rewind => Self::Rewind,
            MediaKeyCode::TrackNext => Self::TrackNext,
            MediaKeyCode::TrackPrevious => Self::TrackPrevious,
            MediaKeyCode::Record => Self::Record,
            MediaKeyCode::LowerVolume => Self::LowerVolume,
            MediaKeyCode::RaiseVolume => Self::RaiseVolume,
            MediaKeyCode::MuteVolume => Self::MuteVolume,
        }
    }
}

impl From<ct::ModifierKeyCode> for ModifierKeyCode {
    fn from(c: ct::ModifierKeyCode) -> Self {
        match c {
            ct::ModifierKeyCode::LeftShift => Self::LeftShift,
            ct::ModifierKeyCode::LeftControl => Self::LeftControl,
            ct::ModifierKeyCode::LeftAlt => Self::LeftAlt,
            ct::ModifierKeyCode::LeftSuper => Self::LeftSuper,
            ct::ModifierKeyCode::LeftHyper => Self::LeftHyper,
            ct::ModifierKeyCode::LeftMeta => Self::LeftMeta,
            ct::ModifierKeyCode::RightShift => Self::RightShift,
            ct::ModifierKeyCode::RightControl => Self::RightControl,
            ct::ModifierKeyCode::RightAlt => Self::RightAlt,
            ct::ModifierKeyCode::RightSuper => Self::RightSuper,
            ct::ModifierKeyCode::RightHyper => Self::RightHyper,
            ct::ModifierKeyCode::RightMeta => Self::RightMeta,
            ct::ModifierKeyCode::IsoLevel3Shift => Self::IsoLevel3Shift,
            ct::ModifierKeyCode::IsoLevel5Shift => Self::IsoLevel5Shift,
        }
    }
}

impl From<ModifierKeyCode> for ct::ModifierKeyCode {
    fn from(c: ModifierKeyCode) -> Self {
        match c {
            ModifierKeyCode::LeftShift => Self::LeftShift,
            ModifierKeyCode::LeftControl => Self::LeftControl,
            ModifierKeyCode::LeftAlt => Self::LeftAlt,
            ModifierKeyCode::LeftSuper => Self::LeftSuper,
            ModifierKeyCode::LeftHyper => Self::LeftHyper,
            ModifierKeyCode::LeftMeta => Self::LeftMeta,
            ModifierKeyCode::RightShift => Self::RightShift,
            ModifierKeyCode::RightControl => Self::RightControl,
            ModifierKeyCode::RightAlt => Self::RightAlt,
            ModifierKeyCode::RightSuper => Self::RightSuper,
            ModifierKeyCode::RightHyper => Self::RightHyper,
            ModifierKeyCode::RightMeta => Self::RightMeta,
            ModifierKeyCode::IsoLevel3Shift => Self::IsoLevel3Shift,
            ModifierKeyCode::IsoLevel5Shift => Self::IsoLevel5Shift,
        }
    }
}

impl From<ct::KeyCode> for KeyCode {
    fn from(c: ct::KeyCode) -> Self {
        match c {
            ct::KeyCode::Backspace => Self::Backspace,
            ct::KeyCode::Enter => Self::Enter,
            ct::KeyCode::Left => Self::Left,
            ct::KeyCode::Right => Self::Right,
            ct::KeyCode::Up => Self::Up,
            ct::KeyCode::Down => Self::Down,
            ct::KeyCode::Home => Self::Home,
            ct::KeyCode::End => Self::End,
            ct::KeyCode::PageUp => Self::PageUp,
            ct::KeyCode::PageDown => Self::PageDown,
            ct::KeyCode::Tab => Self::Tab,
            ct::KeyCode::BackTab => Self::BackTab,
            ct::KeyCode::Delete => Self::Delete,
            ct::KeyCode::Insert => Self::Insert,
            ct::KeyCode::F(n) => Self::F(n),
            ct::KeyCode::Char(c) => Self::Char(c),
            ct::KeyCode::Null => Self::Null,
            ct::KeyCode::Esc => Self::Esc,
            ct::KeyCode::CapsLock => Self::CapsLock,
            ct::KeyCode::ScrollLock => Self::ScrollLock,
            ct::KeyCode::NumLock => Self::NumLock,
            ct::KeyCode::PrintScreen => Self::PrintScreen,
            ct::KeyCode::Pause => Self::Pause,
            ct::KeyCode::Menu => Self::Menu,
            ct::KeyCode::KeypadBegin => Self::KeypadBegin,
            ct::KeyCode::Media(m) => Self::Media(m.into()),
            ct::KeyCode::Modifier(m) => Self::Modifier(m.into()),
        }
    }
}

impl From<KeyCode> for ct::KeyCode {
    fn from(c: KeyCode) -> Self {
        match c {
            KeyCode::Backspace => Self::Backspace,
            KeyCode::Enter => Self::Enter,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::Up => Self::Up,
            KeyCode::Down => Self::Down,
            KeyCode::Home => Self::Home,
            KeyCode::End => Self::End,
            KeyCode::PageUp => Self::PageUp,
            KeyCode::PageDown => Self::PageDown,
            KeyCode::Tab => Self::Tab,
            KeyCode::BackTab => Self::BackTab,
            KeyCode::Delete => Self::Delete,
            KeyCode::Insert => Self::Insert,
            KeyCode::F(n) => Self::F(n),
            KeyCode::Char(c) => Self::Char(c),
            KeyCode::Null => Self::Null,
            KeyCode::Esc => Self::Esc,
            KeyCode::CapsLock => Self::CapsLock,
            KeyCode::ScrollLock => Self::ScrollLock,
            KeyCode::NumLock => Self::NumLock,
            KeyCode::PrintScreen => Self::PrintScreen,
            KeyCode::Pause => Self::Pause,
            KeyCode::Menu => Self::Menu,
            KeyCode::KeypadBegin => Self::KeypadBegin,
            KeyCode::Media(m) => Self::Media(m.into()),
            KeyCode::Modifier(m) => Self::Modifier(m.into()),
        }
    }
}

impl From<ct::KeyModifiers> for KeyModifiers {
    fn from(m: ct::KeyModifiers) -> Self {
        // Bit layout is identical, so bits round-trip directly.
        Self::from_bits_retain(m.bits())
    }
}

impl From<KeyModifiers> for ct::KeyModifiers {
    fn from(m: KeyModifiers) -> Self {
        // Bit layout is identical, so bits round-trip directly.
        Self::from_bits_retain(m.bits())
    }
}

impl From<ct::KeyEventKind> for KeyEventKind {
    fn from(k: ct::KeyEventKind) -> Self {
        match k {
            ct::KeyEventKind::Press => Self::Press,
            ct::KeyEventKind::Repeat => Self::Repeat,
            ct::KeyEventKind::Release => Self::Release,
        }
    }
}

impl From<KeyEventKind> for ct::KeyEventKind {
    fn from(k: KeyEventKind) -> Self {
        match k {
            KeyEventKind::Press => Self::Press,
            KeyEventKind::Repeat => Self::Repeat,
            KeyEventKind::Release => Self::Release,
        }
    }
}

impl From<ct::MouseButton> for MouseButton {
    fn from(b: ct::MouseButton) -> Self {
        match b {
            ct::MouseButton::Left => Self::Left,
            ct::MouseButton::Right => Self::Right,
            ct::MouseButton::Middle => Self::Middle,
        }
    }
}

impl From<MouseButton> for ct::MouseButton {
    fn from(b: MouseButton) -> Self {
        match b {
            MouseButton::Left => Self::Left,
            MouseButton::Right => Self::Right,
            MouseButton::Middle => Self::Middle,
        }
    }
}

impl From<ct::MouseEventKind> for MouseEventKind {
    fn from(k: ct::MouseEventKind) -> Self {
        match k {
            ct::MouseEventKind::Down(b) => Self::Down(b.into()),
            ct::MouseEventKind::Up(b) => Self::Up(b.into()),
            ct::MouseEventKind::Drag(b) => Self::Drag(b.into()),
            ct::MouseEventKind::Moved => Self::Moved,
            ct::MouseEventKind::ScrollDown => Self::ScrollDown,
            ct::MouseEventKind::ScrollUp => Self::ScrollUp,
            ct::MouseEventKind::ScrollLeft => Self::ScrollLeft,
            ct::MouseEventKind::ScrollRight => Self::ScrollRight,
        }
    }
}

impl From<MouseEventKind> for ct::MouseEventKind {
    fn from(k: MouseEventKind) -> Self {
        match k {
            MouseEventKind::Down(b) => Self::Down(b.into()),
            MouseEventKind::Up(b) => Self::Up(b.into()),
            MouseEventKind::Drag(b) => Self::Drag(b.into()),
            MouseEventKind::Moved => Self::Moved,
            MouseEventKind::ScrollDown => Self::ScrollDown,
            MouseEventKind::ScrollUp => Self::ScrollUp,
            MouseEventKind::ScrollLeft => Self::ScrollLeft,
            MouseEventKind::ScrollRight => Self::ScrollRight,
        }
    }
}

impl From<Color> for ::crossterm::style::Color {
    fn from(c: Color) -> Self {
        use ::crossterm::style::Color as Ct;
        match c {
            Color::Reset => Ct::Reset,
            Color::Black => Ct::Black,
            Color::DarkGrey => Ct::DarkGrey,
            Color::Red => Ct::Red,
            Color::DarkRed => Ct::DarkRed,
            Color::Green => Ct::Green,
            Color::DarkGreen => Ct::DarkGreen,
            Color::Yellow => Ct::Yellow,
            Color::DarkYellow => Ct::DarkYellow,
            Color::Blue => Ct::Blue,
            Color::DarkBlue => Ct::DarkBlue,
            Color::Magenta => Ct::Magenta,
            Color::DarkMagenta => Ct::DarkMagenta,
            Color::Cyan => Ct::Cyan,
            Color::DarkCyan => Ct::DarkCyan,
            Color::White => Ct::White,
            Color::Grey => Ct::Grey,
            Color::Rgb { r, g, b } => Ct::Rgb { r, g, b },
            Color::AnsiValue(v) => Ct::AnsiValue(v),
        }
    }
}

impl From<::crossterm::style::Color> for Color {
    fn from(c: ::crossterm::style::Color) -> Self {
        use ::crossterm::style::Color as Ct;
        match c {
            Ct::Reset => Color::Reset,
            Ct::Black => Color::Black,
            Ct::DarkGrey => Color::DarkGrey,
            Ct::Red => Color::Red,
            Ct::DarkRed => Color::DarkRed,
            Ct::Green => Color::Green,
            Ct::DarkGreen => Color::DarkGreen,
            Ct::Yellow => Color::Yellow,
            Ct::DarkYellow => Color::DarkYellow,
            Ct::Blue => Color::Blue,
            Ct::DarkBlue => Color::DarkBlue,
            Ct::Magenta => Color::Magenta,
            Ct::DarkMagenta => Color::DarkMagenta,
            Ct::Cyan => Color::Cyan,
            Ct::DarkCyan => Color::DarkCyan,
            Ct::White => Color::White,
            Ct::Grey => Color::Grey,
            Ct::Rgb { r, g, b } => Color::Rgb { r, g, b },
            Ct::AnsiValue(v) => Color::AnsiValue(v),
        }
    }
}

fn clear_canvas_inline(
    dest: &mut (impl Write + ?Sized),
    prev_canvas_height: u16,
) -> io::Result<()> {
    let lines_to_rewind = prev_canvas_height - 1;
    if lines_to_rewind == 0 {
        dest.queue(cursor::MoveToColumn(0))?
            .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
        Ok(())
    } else {
        dest.queue(cursor::MoveToPreviousLine(lines_to_rewind as _))?
            .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
        Ok(())
    }
}

/// Park on a verified blank at the start whenever one is already owned by
/// passthrough output or the canvas. The offset distinguishes those
/// coordinate origins.
#[derive(Clone, Copy, Default)]
enum InlineAnchor {
    #[default]
    Tail,
    CanvasBlank,
    HistoryBlank,
}

impl InlineAnchor {
    fn start_offset(self) -> Option<u16> {
        match self {
            Self::Tail => None,
            Self::CanvasBlank => Some(0),
            Self::HistoryBlank => Some(1),
        }
    }
}

/// A [`TerminalBackend`] that renders ANSI escape sequences to stdout/stderr
/// via crossterm. This is iocraft's default backend.
pub(crate) struct CrosstermBackend<'a> {
    input_is_terminal: bool,
    /// The render destination (whichever of stdout/stderr `output` selects).
    /// Bytes are staged within a frame and sent at its end.
    dest: FrameWriter<'a>,
    /// The other standard stream.
    alt: Box<dyn Write + Send + 'a>,
    /// Which standard stream `dest` corresponds to.
    output: Output,
    fullscreen: bool,
    mouse_capture: bool,
    bracketed_paste: bool,
    focus_change: Arc<AtomicBool>,
    raw_mode_enabled: bool,
    supports_keyboard_enhancement: bool,
    enabled_keyboard_enhancement: bool,
    active_focus_change: bool,
    active_mouse_capture: bool,
    active_bracketed_paste: bool,
    prev_canvas_top_row: u16,
    prev_canvas_height: u16,
    prev_size_on_write: Option<(u16, u16)>,
    size: Option<(u16, u16)>,
    /// Column recorded after a no-newline passthrough write, so the next
    /// `print_above` can re-anchor the cursor. See [`Self::print_above`].
    ///
    /// This is deliberately backend-wide rather than per `use_output` hook:
    /// there is only one physical cursor, so output from different hooks
    /// interleaves the same way plain `print!`/`println!` calls would.
    passthrough_appended_newline: Option<u16>,
    discard_input_before_reopen: bool,
    resume_step: ResumeStep,
    /// The cursor is parked where the next inline frame starts.
    inline_anchored: bool,
    inline_anchor: InlineAnchor,
    inline_saved_start: Option<u16>,
    /// Passthrough output ended with a blank line, which a frame may park on.
    history_blank_anchor: bool,
    resize_pending: bool,
    resize_cursor: Option<(u16, u16)>,
}

#[derive(Default)]
enum ResumeStep {
    HideCursor,
    PrepareScreen,
    Flush,
    #[default]
    Done,
}

impl CrosstermBackend<'_> {
    /// Returns the writer for the given standard stream. `dest` is the render
    /// target; the other stream is `alt`.
    fn stream_writer(&mut self, stream: Output) -> &mut (dyn Write + Send) {
        if stream == self.output {
            &mut self.dest
        } else {
            &mut *self.alt
        }
    }

    /// Sends what was written to `stream`: a barrier before the other stream
    /// writes, or before the cursor is queried.
    fn flush_stream(&mut self, stream: Output) -> io::Result<()> {
        if stream == self.output {
            self.dest.flush_segment()
        } else {
            self.alt.flush()
        }
    }

    /// The fallible body of [`TerminalBackend::print_above`]. Per-message
    /// writes are best effort: a failed message doesn't prevent later messages
    /// (possibly bound for the other stream) from being written. Returns the
    /// first error encountered.
    fn print_above_impl(&mut self, messages: &[Passthrough<'_>]) -> io::Result<()> {
        let needs_carriage_returns = self.raw_mode_enabled;
        let newline: &[u8] = if needs_carriage_returns {
            b"\r\n"
        } else {
            b"\n"
        };

        // If we appended a newline after the last no-newline message, move back
        // up to that column so this batch continues where it left off.
        let mut unfinished = self.passthrough_appended_newline.is_some();
        if let Some(column) = self.passthrough_appended_newline.take() {
            self.dest
                .queue(cursor::MoveUp(1))?
                .queue(cursor::MoveToColumn(column))?;
        }

        // Erase and cursor commands are staged on the render stream. Output on
        // that stream stays in the same batch as the replacement frame; only a
        // stream switch or a cursor query requires a barrier.
        let mut last_stream = Some(self.output);
        let mut trailing_newlines = 0usize;
        let mut first_err = None;
        for msg in messages {
            if let Some(previous) = last_stream.filter(|previous| *previous != msg.stream) {
                self.flush_stream(previous)?;
            }
            last_stream = Some(msg.stream);
            let content_len = msg.content.trim_end_matches(['\r', '\n']).len();
            let newlines = msg.content[content_len..]
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count();
            let w = self.stream_writer(msg.stream);
            let mut result =
                write_passthrough_content(&mut *w, &msg.content, needs_carriage_returns);
            if result.is_ok() && msg.newline {
                result = w.write_all(newline);
            }
            match result {
                Ok(()) => {
                    trailing_newlines = if content_len == 0 {
                        trailing_newlines.saturating_add(newlines)
                    } else {
                        newlines
                    };
                    if msg.newline {
                        trailing_newlines = trailing_newlines.saturating_add(1);
                        unfinished = false;
                    } else if !msg.content.is_empty() {
                        unfinished = !msg.content.ends_with('\n');
                    }
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }

        if let Some(stream) = last_stream.filter(|stream| *stream != self.output || unfinished) {
            self.flush_stream(stream)?;
        }
        if unfinished {
            // The position report arrives as terminal input, which only a
            // terminal input stream can read.
            self.passthrough_appended_newline = if self.input_is_terminal {
                cursor::position().ok().map(|(column, _)| column)
            } else {
                None
            };
            // If the position query is unsupported, finish the line rather
            // than painting the live frame over unfinished output.
            self.dest.write_all(newline)?;
            trailing_newlines = trailing_newlines.saturating_add(1);
        }
        self.history_blank_anchor = trailing_newlines >= 2;
        Ok(())
    }

    fn move_to_inline_tail(&mut self) -> io::Result<()> {
        if let Some(offset) = self.inline_saved_start.take() {
            self.dest.queue(cursor::RestorePosition)?;
            let distance = self
                .prev_canvas_height
                .saturating_sub(1)
                .saturating_add(offset);
            // Unlike CSI E, newlines traverse the full distance even if a
            // queued resize shortened the viewport. Backward tail operations
            // must never reach caller history because a descent was clamped.
            for _ in 0..distance {
                self.dest.write_all(b"\r\n")?;
            }
        }
        Ok(())
    }

    fn retain_unlocated_inline_frame(&mut self) -> io::Result<()> {
        self.history_blank_anchor = false;
        for _ in 0..self.size.map_or(1, |(_, height)| height) {
            self.dest.write_all(b"\r\n")?;
        }
        self.dest.write_all(
            b"[iocraft] Previous live rows could not be located after resize; history retained.\r\n",
        )
    }
}

// crossterm reads input ahead into a process-wide queue, and the reader thread of an `EventStream`
// dropped for a handoff can read a little more before it stops. A new `EventStream` would replay
// those events, so they're discarded on resume. Raw mode is still off then, so input typed since
// the handoff is only readable once a line is complete.
fn discard_buffered_input() {
    // Dropping the event stream wakes its reader thread, which may still be releasing the lock.
    let mut timeout = Duration::from_millis(5);
    while event::poll(timeout).unwrap_or(false) {
        if event::read().is_err() {
            break;
        }
        timeout = Duration::ZERO;
    }
}

/// Writes passthrough content, translating embedded `\n` to `\r\n` when the
/// terminal is in raw mode, where a bare `\n` doesn't return the cursor to
/// column 0 and multi-line content would stair-step.
fn write_passthrough_content(
    w: &mut (dyn Write + Send),
    content: &str,
    needs_carriage_returns: bool,
) -> io::Result<()> {
    if !needs_carriage_returns || !content.contains('\n') {
        return w.write_all(content.as_bytes());
    }
    let bytes = content.as_bytes();
    let mut start = 0;
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            let end = if i > start && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            w.write_all(&bytes[start..end])?;
            w.write_all(b"\r\n")?;
            start = i + 1;
        }
    }
    w.write_all(&bytes[start..])
}

impl TerminalBackend for CrosstermBackend<'_> {
    fn query_size() -> io::Result<(u16, u16)> {
        terminal::size()
    }

    fn write_once<W: Write>(canvas: &Canvas, writer: W) -> io::Result<()> {
        canvas.write_ansi(writer)
    }

    fn refresh_size(&mut self) {
        let size = Self::query_size().ok();
        if size != self.size {
            self.resize_cursor = None;
        }
        self.size = size;
    }

    fn size(&self) -> Option<(u16, u16)> {
        self.size
    }

    fn set_fullscreen(&mut self, enabled: bool) -> io::Result<()> {
        if self.fullscreen != enabled {
            if enabled {
                self.dest.queue(terminal::EnterAlternateScreen)?;
            } else {
                self.dest.queue(terminal::LeaveAlternateScreen)?;
            }
            self.fullscreen = enabled;
        }
        Ok(())
    }

    fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        self.mouse_capture = enabled;
        if self.raw_mode_enabled {
            return self.queue_mouse_capture(true).and(self.dest.flush());
        }
        Ok(())
    }

    fn set_bracketed_paste(&mut self, enabled: bool) -> io::Result<()> {
        self.bracketed_paste = enabled;
        if self.raw_mode_enabled {
            return self.queue_bracketed_paste(true).and(self.dest.flush());
        }
        Ok(())
    }

    fn set_focus_change(&mut self, enabled: bool) -> io::Result<()> {
        self.focus_change.store(enabled, Ordering::Relaxed);
        if self.raw_mode_enabled {
            return self.queue_focus_change(true).and(self.dest.flush());
        }
        Ok(())
    }

    fn begin_frame(&mut self) -> io::Result<()> {
        self.dest.begin();
        self.dest.queue(terminal::BeginSynchronizedUpdate)?;
        Ok(())
    }

    fn end_frame(&mut self) -> io::Result<()> {
        self.dest.queue(terminal::EndSynchronizedUpdate)?;
        self.dest.finish()
    }

    fn flush_output(&mut self) -> io::Result<()> {
        self.dest.flush_segment()
    }

    fn invalidate_geometry(&mut self) {
        self.resize_pending = true;
        self.resize_cursor = None;
    }

    fn resize_pending(&self) -> bool {
        self.resize_pending
    }

    fn needs_cursor_query(&self) -> bool {
        self.inline_anchored
            && self.resize_cursor.is_none()
            && (self.resize_pending || self.prev_size_on_write != self.size)
    }

    fn capture_cursor(&mut self) {
        if self.input_is_terminal {
            let size = self.size;
            let position = cursor::position().ok();
            self.refresh_size();
            // DSR is an asynchronous exchange. A resize during it invalidates
            // both the position and the layout which would have used it.
            self.resize_cursor = (self.size == size).then_some(position).flatten();
        }
    }

    fn reanchor_canvas(&mut self, previous: Option<&Canvas>) -> io::Result<bool> {
        if !self.inline_anchored {
            return Ok(false);
        }
        self.inline_anchored = false;
        if self.resize_pending || self.prev_size_on_write != self.size {
            let rows = previous.map_or(usize::from(self.prev_canvas_height), |canvas| {
                self.size.map_or(canvas.height(), |(columns, _)| {
                    canvas.reflowed_height(usize::from(columns))
                })
            });
            match self.resize_cursor {
                Some((0, row)) if self.inline_anchor.start_offset().is_some() => {
                    let offset = self.inline_anchor.start_offset().unwrap();
                    // Height shrink removes rows below the parked cursor
                    // before width reflow. Only the retained prefix contributes
                    // to the cursor/start displacement; erased rows cannot wrap.
                    let retained =
                        self.size
                            .map_or(usize::from(self.prev_canvas_height), |(_, height)| {
                                if self
                                    .prev_size_on_write
                                    .is_some_and(|(_, previous_height)| height < previous_height)
                                {
                                    usize::from(height.saturating_sub(row).saturating_sub(offset))
                                        .min(usize::from(self.prev_canvas_height))
                                } else {
                                    usize::from(self.prev_canvas_height)
                                }
                            });
                    let projected = previous.map_or(rows, |canvas| {
                        self.size.map_or(retained, |(columns, _)| {
                            canvas.reflowed_prefix_height(usize::from(columns), retained)
                        })
                    });
                    let correction = projected.saturating_sub(retained);
                    if correction <= usize::from(row) {
                        // Move relative to the parked cursor rather than to
                        // `row`. On Windows `row` comes from the console host,
                        // whose model of the screen can disagree with the
                        // terminal after a height shrink and regrowth.
                        if correction > 0 {
                            self.dest
                                .queue(cursor::MoveToPreviousLine(correction as u16))?;
                        } else {
                            self.dest.queue(cursor::MoveToColumn(0))?;
                        }
                        self.dest
                            .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
                        if offset > 0 {
                            // CSI E clamps on the last row; a newline creates
                            // the row below the verified history blank there.
                            self.dest.write_all(b"\r\n")?;
                        }
                    } else {
                        // Narrowing re-wrapped more rows than the screen held
                        // above the anchor, and the terminal scrolled the
                        // frame's first rows into scrollback before this
                        // redraw. Terminals report the anchor no higher than
                        // it is when rows re-wrap, so the frame starts above
                        // the screen: every visible row down to the anchor is
                        // part of it, and history lies wholly above. Redraw
                        // from the top of the screen; scrollback is final.
                        // History's blank boundary, if any, went with it.
                        self.history_blank_anchor = false;
                        self.dest
                            .queue(cursor::MoveTo(0, 0))?
                            .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
                    }
                }
                Some((0, row)) => {
                    // A tail recovery cannot prove the row before a formerly
                    // oversized canvas still contains our history separator.
                    self.history_blank_anchor = false;
                    // When the frame is taller than the rows above the tail,
                    // its first rows are already in scrollback and every
                    // visible row down to the tail is frame: the redraw starts
                    // at the top of the screen, as for a start anchor.
                    let reachable = rows.min(usize::from(row));
                    if reachable > 0 {
                        self.dest
                            .queue(cursor::MoveToPreviousLine(reachable as u16))?;
                    }
                    self.dest
                        .queue(cursor::MoveToColumn(0))?
                        .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
                }
                _ => {
                    // Unknown cursor geometry must never authorize erasing
                    // lines which might belong to the caller's shell history.
                    self.retain_unlocated_inline_frame()?;
                }
            }
            self.prev_canvas_height = 0;
            self.resize_pending = false;
            self.resize_cursor = None;
            return Ok(true);
        }
        if let Some(offset) = self.inline_anchor.start_offset() {
            // Save only for this frame. A frontend resize can overtake bytes
            // already in flight, so tail-relative backward moves are unsafe.
            self.dest.queue(cursor::SavePosition)?;
            self.inline_saved_start = Some(offset);
        } else {
            self.dest.queue(cursor::MoveToPreviousLine(1))?;
        }
        Ok(false)
    }

    fn park_canvas(&mut self) -> io::Result<()> {
        if self.inline_saved_start.take().is_some() {
            self.dest.queue(cursor::RestorePosition)?;
            self.inline_anchored = true;
            return Ok(());
        }
        // Return to the selected blank boundary after each complete frame.
        // A start anchor keeps a height shrink from scrolling live prose away.
        if !self.fullscreen && self.prev_canvas_height > 0 {
            self.dest.write_all(b"\r\n")?;
            if let Some(offset) = self.inline_anchor.start_offset() {
                self.dest.queue(cursor::MoveToPreviousLine(
                    self.prev_canvas_height.saturating_add(offset),
                ))?;
            }
            self.inline_anchored = true;
        }
        Ok(())
    }

    fn suspend(&mut self) -> io::Result<()> {
        self.resume_step = ResumeStep::HideCursor;
        // Windows console records stay readable outside raw mode, and polling reads the console
        // itself, so any drain there also discards keys typed during or just before the handoff.
        // Input crossterm read ahead is delivered after the handoff instead.
        self.discard_input_before_reopen |= self.raw_mode_enabled && !cfg!(windows);
        self.refresh_size();
        // The canvas is drawn again on resume, so leaving it would duplicate it in the scrollback.
        let cleared = self
            .reanchor_canvas(None)
            .and_then(|_| self.move_to_inline_tail())
            .and_then(|()| {
                if self.fullscreen || self.prev_canvas_height == 0 {
                    return Ok(());
                }
                // Only the visible live rows are owned. Never purge scrollback
                // when the canvas is taller than the viewport.
                let height = self.size.map_or(self.prev_canvas_height, |(_, rows)| {
                    self.prev_canvas_height.min(rows.max(1))
                });
                clear_canvas_inline(&mut self.dest, height)
            });
        // Whatever runs while suspended moves the cursor, so the previous canvas can no longer be
        // located or cleared.
        self.prev_canvas_height = 0;
        self.prev_size_on_write = None;
        self.inline_anchored = false;
        self.inline_anchor = InlineAnchor::Tail;
        self.inline_saved_start = None;
        self.history_blank_anchor = false;
        self.resize_cursor = None;
        self.passthrough_appended_newline = None;
        cleared.and(self.restore_terminal())
    }

    fn resume(&mut self) -> io::Result<()> {
        self.refresh_size();
        if matches!(self.resume_step, ResumeStep::HideCursor) {
            self.dest.queue(cursor::Hide)?;
            self.resume_step = ResumeStep::PrepareScreen;
        }
        if matches!(self.resume_step, ResumeStep::PrepareScreen) {
            if self.fullscreen {
                self.dest.queue(terminal::EnterAlternateScreen)?;
            } else {
                // External programs need not end their output with a newline.
                self.dest.write_all(b"\r\n")?;
            }
            self.resume_step = ResumeStep::Flush;
        }
        if matches!(self.resume_step, ResumeStep::Flush) {
            self.dest.flush()?;
            self.resume_step = ResumeStep::Done;
        }
        Ok(())
    }

    fn clear_canvas(&mut self) -> io::Result<()> {
        self.move_to_inline_tail()?;
        if self.prev_canvas_height == 0 {
            return Ok(());
        }

        if self.fullscreen {
            self.dest
                .queue(cursor::MoveTo(0, self.prev_canvas_top_row))?
                .queue(terminal::Clear(terminal::ClearType::FromCursorDown))?;
            return Ok(());
        }

        if let Some(size) = self.size {
            if self.prev_canvas_height >= size.1 {
                // Only the visible display is addressable. Saved lines may
                // include shell output from before this application started;
                // never purge them to remove an offscreen live-frame artifact.
                self.dest
                    .queue(terminal::Clear(terminal::ClearType::All))?
                    .queue(cursor::MoveTo(0, 0))?;
                return Ok(());
            }
        }

        clear_canvas_inline(&mut self.dest, self.prev_canvas_height)
    }

    fn write_canvas(&mut self, prev: Option<&Canvas>, canvas: &Canvas) -> io::Result<()> {
        // Reuse a blank already supplied by passthrough output or layout.
        // Inserting a guard into the canvas would move prose during handoff.
        self.inline_anchor = if !self.fullscreen && canvas.height() > 0 {
            let candidate = if self.history_blank_anchor {
                InlineAnchor::HistoryBlank
            } else if (0..canvas.width())
                .all(|x| canvas.cell(x, 0).is_none_or(|cell| cell.is_empty()))
            {
                InlineAnchor::CanvasBlank
            } else {
                InlineAnchor::Tail
            };
            if candidate.start_offset().is_some_and(|offset| {
                self.size.is_some_and(|(_, rows)| {
                    canvas.height() + usize::from(offset) < usize::from(rows)
                })
            }) {
                candidate
            } else {
                InlineAnchor::Tail
            }
        } else {
            InlineAnchor::Tail
        };
        let Some(prev) = prev else {
            self.move_to_inline_tail()?;
            // No previous canvas: full write.
            if self.fullscreen {
                self.prev_canvas_top_row = 0;
                self.dest.queue(cursor::MoveTo(0, 0))?;
            }
            self.prev_canvas_height = canvas.height() as _;
            self.prev_size_on_write = self.size;
            canvas.write_ansi_without_final_newline(&mut self.dest)?;
            return Ok(());
        };

        if self.fullscreen {
            if self.prev_size_on_write != self.size {
                // If the terminal is changing size, clear it to make sure we don't leave
                // artifacts. This is especially important when the terminal is shrinking, since
                // characters might flow outside of the visible terminal, where they can't be
                // cleared with `\033[K` and oddly may re-enter the terminal as visible characters
                // are cleared.
                self.clear_canvas()?;
                self.prev_canvas_height = canvas.height() as _;
                self.prev_size_on_write = self.size;
                canvas.write_ansi_without_final_newline(&mut self.dest)?;
                return Ok(());
            }

            // Fullscreen: absolute positioning.
            let top_row = self.prev_canvas_top_row;
            let max_height = prev.height().max(canvas.height());
            for y in 0..max_height {
                // XXX: Terminals clamp rows below the screen onto the last row, so writing them
                // would overwrite the visible bottom row.
                if self
                    .size
                    .is_some_and(|(_, height)| usize::from(top_row) + y >= usize::from(height))
                {
                    break;
                }
                if prev.row_eq(canvas, y) {
                    continue;
                }
                self.dest.queue(cursor::MoveTo(0, top_row + y as u16))?;
                if y < canvas.height() {
                    canvas.write_ansi_row_diff(prev, y, &mut self.dest)?;
                } else {
                    self.dest
                        .queue(terminal::Clear(terminal::ClearType::CurrentLine))?;
                }
            }
            if canvas.height() > 0 {
                self.dest
                    .queue(cursor::MoveTo(0, top_row + canvas.height() as u16 - 1))?;
            }
            self.prev_canvas_height = canvas.height() as _;
            return Ok(());
        } else {
            self.prev_size_on_write = self.size;
        }

        // Inline: row diff with relative cursor movement.
        let prev_height = prev.height();
        let new_height = canvas.height();
        let max_height = prev_height.max(new_height);
        let shift = self
            .size
            .and_then(|size| row_diff::RowShift::between(prev, canvas, size));
        let from_start = self.inline_saved_start.filter(|offset| {
            prev_height == new_height
                && shift.is_none()
                && self.inline_anchor.start_offset() == Some(*offset)
        });
        if from_start.is_none() {
            self.move_to_inline_tail()?;
        }
        let mut current_y = match &shift {
            Some(shift) => shift.apply(&mut self.dest, prev_height)?,
            None => prev_height.saturating_sub(1),
        };

        for y in 0..max_height {
            if shift.as_ref().map_or_else(
                || prev.row_eq(canvas, y),
                |shift| shift.row_unchanged(prev, canvas, y),
            ) {
                continue;
            }
            // If a changed row has scrolled off the top of the visible area,
            // we can't reach it with cursor movement — fall back to full rewrite.
            if let Some((_cols, term_h)) = self.size {
                let visible_start = prev_height.saturating_sub(term_h as usize);
                if y < visible_start {
                    self.clear_canvas()?;
                    self.prev_canvas_height = canvas.height() as _;
                    canvas.write_ansi_without_final_newline(&mut self.dest)?;
                    return Ok(());
                }
            }
            if let Some(offset) = from_start {
                self.dest.queue(cursor::RestorePosition)?;
                let distance = y + usize::from(offset);
                if distance > 0 {
                    self.dest.queue(cursor::MoveToNextLine(distance as u16))?;
                }
            } else {
                match y.cmp(&current_y) {
                    std::cmp::Ordering::Less => {
                        self.dest
                            .queue(cursor::MoveToPreviousLine((current_y - y) as u16))?;
                    }
                    std::cmp::Ordering::Greater => {
                        // Lines within the previous canvas already exist in the
                        // terminal and can be reached with MoveToNextLine (CSI E).
                        // Lines beyond prev_height don't exist yet — we must emit
                        // \r\n to create them, since CSI E won't extend the
                        // scrollback when the cursor is at the bottom of the screen.
                        let last_existing_line = prev_height.saturating_sub(1).max(current_y);
                        if y <= last_existing_line {
                            self.dest
                                .queue(cursor::MoveToNextLine((y - current_y) as u16))?;
                        } else {
                            let move_to_last = last_existing_line.saturating_sub(current_y);
                            if move_to_last > 0 {
                                self.dest
                                    .queue(cursor::MoveToNextLine(move_to_last as u16))?;
                            }
                            let new_lines = y - last_existing_line;
                            for _ in 0..new_lines {
                                self.dest.write_all(b"\r\n")?;
                            }
                        }
                    }
                    std::cmp::Ordering::Equal => {
                        self.dest.queue(cursor::MoveToColumn(0))?;
                    }
                }
            }
            current_y = y;

            if y < new_height {
                if shift.is_none() {
                    canvas.write_ansi_row_diff(prev, y, &mut self.dest)?;
                } else {
                    // Insert/delete operations changed the physical row owner.
                    canvas.write_ansi_row_without_newline(y, &mut self.dest)?;
                }
            } else {
                self.dest
                    .queue(terminal::Clear(terminal::ClearType::CurrentLine))?;
            }
        }

        // Reposition cursor to last row of new canvas.
        let target_y = new_height.saturating_sub(1);
        if from_start.is_none() {
            match target_y.cmp(&current_y) {
                std::cmp::Ordering::Greater => {
                    self.dest
                        .queue(cursor::MoveToNextLine((target_y - current_y) as u16))?;
                }
                std::cmp::Ordering::Less => {
                    self.dest
                        .queue(cursor::MoveToPreviousLine((current_y - target_y) as u16))?;
                }
                std::cmp::Ordering::Equal => {}
            }
        }

        self.prev_canvas_height = new_height as _;
        Ok(())
    }

    fn print_above(&mut self, messages: &[Passthrough<'_>]) -> io::Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let result = self.print_above_impl(messages);
        if result.is_err() {
            // After a failed or partial write the cursor position is unknown,
            // so never re-anchor onto it. The worst case is a stray blank line
            // rather than overwriting previously rendered output.
            self.passthrough_appended_newline = None;
            self.history_blank_anchor = false;
        }
        result
    }

    fn event_stream(&mut self) -> io::Result<BoxStream<'static, io::Result<TerminalEvent>>> {
        if !self.input_is_terminal {
            return Ok(stream::pending().boxed());
        }

        let events = EventStream::new();
        if mem::take(&mut self.discard_input_before_reopen) {
            discard_buffered_input();
        }
        self.set_raw_mode_enabled(true)?;

        Ok(terminal_events(events, self.focus_change.clone()))
    }
}

fn terminal_events(
    events: impl Stream<Item = io::Result<Event>> + Send + 'static,
    focus_change: Arc<AtomicBool>,
) -> BoxStream<'static, io::Result<TerminalEvent>> {
    events
        .filter_map(move |event| {
            let event = match event {
                // Windows reports focus changes even when they weren't enabled.
                Ok(Event::FocusGained | Event::FocusLost)
                    if !focus_change.load(Ordering::Relaxed) =>
                {
                    None
                }
                event => Some(event.map(terminal_event)),
            };
            future::ready(event)
        })
        .boxed()
}

fn terminal_event(event: Event) -> TerminalEvent {
    match event {
        Event::Key(event) => TerminalEvent::Key(KeyEvent {
            code: event.code.into(),
            modifiers: event.modifiers.into(),
            kind: event.kind.into(),
        }),
        Event::Mouse(event) => TerminalEvent::FullscreenMouse(FullscreenMouseEvent {
            modifiers: event.modifiers.into(),
            column: event.column,
            row: event.row,
            kind: event.kind.into(),
        }),
        Event::Resize(width, height) => TerminalEvent::Resize(width, height),
        Event::Paste(data) => TerminalEvent::BracketedPaste(data),
        Event::FocusGained => TerminalEvent::FocusGained,
        Event::FocusLost => TerminalEvent::FocusLost,
    }
}

impl<'a> CrosstermBackend<'a> {
    fn new(
        stdout: Box<dyn Write + Send + 'a>,
        stderr: Box<dyn Write + Send + 'a>,
        output: Output,
    ) -> io::Result<Self> {
        // dest is the render destination, alt is the other stream
        let (dest, alt) = match output {
            Output::Stdout => (stdout, stderr),
            Output::Stderr => (stderr, stdout),
        };
        let input_is_terminal = stdin().is_terminal();
        // The probe blocks on a query response, and some terminals (e.g. WezTerm)
        // don't answer queries while a synchronized update is open — probing lazily
        // from within a render would stall until the query times out.
        let supports_keyboard_enhancement =
            input_is_terminal && terminal::supports_keyboard_enhancement().unwrap_or(false);
        let mut term = Self {
            dest: FrameWriter::new(dest),
            alt,
            output,
            input_is_terminal,
            fullscreen: false,
            mouse_capture: false,
            bracketed_paste: false,
            focus_change: Default::default(),
            raw_mode_enabled: false,
            supports_keyboard_enhancement,
            enabled_keyboard_enhancement: false,
            active_focus_change: false,
            active_mouse_capture: false,
            active_bracketed_paste: false,
            prev_canvas_top_row: 0,
            prev_canvas_height: 0,
            size: None,
            prev_size_on_write: None,
            passthrough_appended_newline: None,
            discard_input_before_reopen: false,
            resume_step: ResumeStep::default(),
            inline_anchored: false,
            inline_anchor: InlineAnchor::Tail,
            inline_saved_start: None,
            history_blank_anchor: false,
            resize_pending: false,
            resize_cursor: None,
        };
        term.dest.queue(cursor::Hide)?;
        Ok(term)
    }

    // Attempts every step even if an earlier one fails, returning the first error.
    fn restore_terminal(&mut self) -> io::Result<()> {
        let raw_mode = self.set_raw_mode_enabled(false);
        let screen = if self.fullscreen {
            self.dest.queue(terminal::LeaveAlternateScreen).map(|_| ())
        } else if self.prev_canvas_height > 0 {
            self.dest.write_all(b"\r\n")
        } else {
            Ok(())
        };
        let cursor = self.dest.execute(cursor::Show).map(|_| ());
        raw_mode.and(screen).and(cursor)
    }

    fn set_raw_mode_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.configure_input(enabled, |enabled| {
            if enabled {
                terminal::enable_raw_mode()
            } else {
                terminal::disable_raw_mode()
            }
        })
    }

    fn configure_input(
        &mut self,
        enabled: bool,
        set_raw_mode: impl FnOnce(bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let raw_mode = if self.raw_mode_enabled == enabled {
            Ok(())
        } else {
            set_raw_mode(enabled).map(|()| self.raw_mode_enabled = enabled)
        };
        if enabled {
            raw_mode?;
            self.sync_input_modes(true)
        } else {
            raw_mode.and(self.sync_input_modes(false))
        }
    }

    fn sync_input_modes(&mut self, enabled: bool) -> io::Result<()> {
        self.queue_keyboard_enhancement(enabled)
            .and(self.queue_bracketed_paste(enabled))
            .and(self.queue_mouse_capture(enabled))
            .and(self.queue_focus_change(enabled))
            .and(self.dest.flush())
    }

    fn queue_bracketed_paste(&mut self, enabled: bool) -> io::Result<()> {
        queue_input_mode(
            &mut self.dest,
            &mut self.active_bracketed_paste,
            enabled && self.bracketed_paste,
            event::EnableBracketedPaste,
            event::DisableBracketedPaste,
        )
    }

    fn queue_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        queue_input_mode(
            &mut self.dest,
            &mut self.active_mouse_capture,
            enabled && self.mouse_capture,
            event::EnableMouseCapture,
            event::DisableMouseCapture,
        )
    }

    fn queue_focus_change(&mut self, enabled: bool) -> io::Result<()> {
        queue_input_mode(
            &mut self.dest,
            &mut self.active_focus_change,
            enabled && self.focus_change.load(Ordering::Relaxed),
            event::EnableFocusChange,
            event::DisableFocusChange,
        )
    }

    fn queue_keyboard_enhancement(&mut self, enabled: bool) -> io::Result<()> {
        if self.supports_keyboard_enhancement {
            queue_input_mode(
                &mut self.dest,
                &mut self.enabled_keyboard_enhancement,
                enabled,
                event::PushKeyboardEnhancementFlags(
                    event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES,
                ),
                event::PopKeyboardEnhancementFlags,
            )?;
        }
        Ok(())
    }
}

fn queue_input_mode(
    dest: &mut impl Write,
    active: &mut bool,
    enabled: bool,
    enable: impl Command,
    disable: impl Command,
) -> io::Result<()> {
    if *active != enabled {
        if enabled {
            dest.queue(enable)?;
        } else {
            dest.queue(disable)?;
        }
        *active = enabled;
    }
    Ok(())
}

impl Drop for CrosstermBackend<'_> {
    fn drop(&mut self) {
        if !self.fullscreen && self.prev_canvas_height > 0 && self.inline_anchored {
            // Leave the cursor below the last frame, not where it was parked.
            let _ = self.reanchor_canvas(None);
            let _ = self.move_to_inline_tail();
        }
        let _ = self.restore_terminal();
    }
}

pub(crate) fn new_terminal_backend<'a>(
    stdout: Box<dyn Write + Send + 'a>,
    stderr: Box<dyn Write + Send + 'a>,
    output: Output,
) -> io::Result<Box<dyn TerminalBackend + 'a>> {
    Ok(Box::new(CrosstermBackend::new(stdout, stderr, output)?))
}

pub(crate) fn default_terminal_size() -> io::Result<(u16, u16)> {
    CrosstermBackend::query_size()
}

pub(crate) fn default_terminal_write<W: Write>(canvas: &Canvas, writer: W) -> io::Result<()> {
    CrosstermBackend::write_once(canvas, writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::SgrColor;
    use crate::prelude::*;
    use ::crossterm::QueueableCommand;
    use macro_rules_attribute::apply;
    use smol_macros::test;
    use std::sync::{Arc, Mutex};

    #[component]
    fn UseOutputComponent(mut hooks: Hooks) -> impl Into<AnyElement<'static>> {
        let system = hooks.use_context::<SystemContext>();
        let (stdout, stderr) = hooks.use_output();
        stdout.println("Hello, world!");
        stderr.println("Hello, error!");
        stdout.print("Testing ");
        stdout.print("print ");
        stdout.println("method!");
        stderr.print("Error: ");
        stderr.println("test");
        stderr.print("Warning: ");
        stderr.println("print test");
        system.exit();
        element!(View)
    }

    #[apply(test!)]
    async fn test_use_output() {
        element!(UseOutputComponent).render_loop().await.unwrap();
    }

    #[test]
    fn crossterm_color_roundtrip_and_output_parity() {
        let colors = [
            Color::Reset,
            Color::Black,
            Color::DarkGrey,
            Color::Red,
            Color::DarkRed,
            Color::Green,
            Color::DarkGreen,
            Color::Yellow,
            Color::DarkYellow,
            Color::Blue,
            Color::DarkBlue,
            Color::Magenta,
            Color::DarkMagenta,
            Color::Cyan,
            Color::DarkCyan,
            Color::White,
            Color::Grey,
            Color::Rgb {
                r: 10,
                g: 20,
                b: 30,
            },
            Color::AnsiValue(123),
        ];
        for color in colors {
            let crossterm_color: ::crossterm::style::Color = color.into();
            assert_eq!(
                Color::from(crossterm_color),
                color,
                "roundtrip failed for {color:?}"
            );
            assert_eq!(
                SgrColor::Foreground(color).to_string(),
                ::crossterm::style::Colored::ForegroundColor(crossterm_color).to_string(),
                "foreground SGR mismatch for {color:?}"
            );
            assert_eq!(
                SgrColor::Background(color).to_string(),
                ::crossterm::style::Colored::BackgroundColor(crossterm_color).to_string(),
                "background SGR mismatch for {color:?}"
            );
        }
    }

    #[test]
    fn event_display_matches_crossterm() {
        let codes = [
            ct::KeyCode::Backspace,
            ct::KeyCode::Enter,
            ct::KeyCode::Delete,
            ct::KeyCode::F(12),
            ct::KeyCode::Char(' '),
            ct::KeyCode::Char('q'),
            ct::KeyCode::PageUp,
            ct::KeyCode::Media(ct::MediaKeyCode::PlayPause),
            ct::KeyCode::Modifier(ct::ModifierKeyCode::LeftSuper),
        ];
        for code in codes {
            assert_eq!(
                KeyCode::from(code).to_string(),
                code.to_string(),
                "display mismatch for {code:?}"
            );
        }
        let modifiers = ct::KeyModifiers::SHIFT | ct::KeyModifiers::CONTROL | ct::KeyModifiers::ALT;
        assert_eq!(
            KeyModifiers::from(modifiers).to_string(),
            modifiers.to_string()
        );
    }

    #[test]
    fn key_modifier_bits_match_crossterm() {
        assert_eq!(KeyModifiers::SHIFT.bits(), ct::KeyModifiers::SHIFT.bits());
        assert_eq!(
            KeyModifiers::CONTROL.bits(),
            ct::KeyModifiers::CONTROL.bits()
        );
        assert_eq!(KeyModifiers::ALT.bits(), ct::KeyModifiers::ALT.bits());
        assert_eq!(KeyModifiers::SUPER.bits(), ct::KeyModifiers::SUPER.bits());
        assert_eq!(KeyModifiers::HYPER.bits(), ct::KeyModifiers::HYPER.bits());
        assert_eq!(KeyModifiers::META.bits(), ct::KeyModifiers::META.bits());
    }

    #[test]
    fn crossterm_event_conversions_roundtrip() {
        let media_codes = [
            ct::MediaKeyCode::Play,
            ct::MediaKeyCode::Pause,
            ct::MediaKeyCode::PlayPause,
            ct::MediaKeyCode::Reverse,
            ct::MediaKeyCode::Stop,
            ct::MediaKeyCode::FastForward,
            ct::MediaKeyCode::Rewind,
            ct::MediaKeyCode::TrackNext,
            ct::MediaKeyCode::TrackPrevious,
            ct::MediaKeyCode::Record,
            ct::MediaKeyCode::LowerVolume,
            ct::MediaKeyCode::RaiseVolume,
            ct::MediaKeyCode::MuteVolume,
        ];
        for value in media_codes {
            let ours: MediaKeyCode = value.into();
            let roundtrip: ct::MediaKeyCode = ours.into();
            assert_eq!(roundtrip, value);
        }

        let modifier_codes = [
            ct::ModifierKeyCode::LeftShift,
            ct::ModifierKeyCode::LeftControl,
            ct::ModifierKeyCode::LeftAlt,
            ct::ModifierKeyCode::LeftSuper,
            ct::ModifierKeyCode::LeftHyper,
            ct::ModifierKeyCode::LeftMeta,
            ct::ModifierKeyCode::RightShift,
            ct::ModifierKeyCode::RightControl,
            ct::ModifierKeyCode::RightAlt,
            ct::ModifierKeyCode::RightSuper,
            ct::ModifierKeyCode::RightHyper,
            ct::ModifierKeyCode::RightMeta,
            ct::ModifierKeyCode::IsoLevel3Shift,
            ct::ModifierKeyCode::IsoLevel5Shift,
        ];
        for value in modifier_codes {
            let ours: ModifierKeyCode = value.into();
            let roundtrip: ct::ModifierKeyCode = ours.into();
            assert_eq!(roundtrip, value);
        }

        let key_codes = [
            ct::KeyCode::Backspace,
            ct::KeyCode::Enter,
            ct::KeyCode::Left,
            ct::KeyCode::Right,
            ct::KeyCode::Up,
            ct::KeyCode::Down,
            ct::KeyCode::Home,
            ct::KeyCode::End,
            ct::KeyCode::PageUp,
            ct::KeyCode::PageDown,
            ct::KeyCode::Tab,
            ct::KeyCode::BackTab,
            ct::KeyCode::Delete,
            ct::KeyCode::Insert,
            ct::KeyCode::F(12),
            ct::KeyCode::Char('q'),
            ct::KeyCode::Null,
            ct::KeyCode::Esc,
            ct::KeyCode::CapsLock,
            ct::KeyCode::ScrollLock,
            ct::KeyCode::NumLock,
            ct::KeyCode::PrintScreen,
            ct::KeyCode::Pause,
            ct::KeyCode::Menu,
            ct::KeyCode::KeypadBegin,
            ct::KeyCode::Media(ct::MediaKeyCode::PlayPause),
            ct::KeyCode::Modifier(ct::ModifierKeyCode::LeftSuper),
        ];
        for value in key_codes {
            let ours: KeyCode = value.into();
            let roundtrip: ct::KeyCode = ours.into();
            assert_eq!(roundtrip, value);
        }

        let modifiers = ct::KeyModifiers::SHIFT
            | ct::KeyModifiers::CONTROL
            | ct::KeyModifiers::from_bits_retain(0b1000_0000);
        let ours: KeyModifiers = modifiers.into();
        let roundtrip: ct::KeyModifiers = ours.into();
        assert_eq!(roundtrip, modifiers);

        for value in [
            ct::KeyEventKind::Press,
            ct::KeyEventKind::Repeat,
            ct::KeyEventKind::Release,
        ] {
            let ours: KeyEventKind = value.into();
            let roundtrip: ct::KeyEventKind = ours.into();
            assert_eq!(roundtrip, value);
        }

        for value in [
            ct::MouseButton::Left,
            ct::MouseButton::Right,
            ct::MouseButton::Middle,
        ] {
            let ours: MouseButton = value.into();
            let roundtrip: ct::MouseButton = ours.into();
            assert_eq!(roundtrip, value);
        }

        let mouse_event_kinds = [
            ct::MouseEventKind::Down(ct::MouseButton::Left),
            ct::MouseEventKind::Up(ct::MouseButton::Right),
            ct::MouseEventKind::Drag(ct::MouseButton::Middle),
            ct::MouseEventKind::Moved,
            ct::MouseEventKind::ScrollDown,
            ct::MouseEventKind::ScrollUp,
            ct::MouseEventKind::ScrollLeft,
            ct::MouseEventKind::ScrollRight,
        ];
        for value in mouse_event_kinds {
            let ours: MouseEventKind = value.into();
            let roundtrip: ct::MouseEventKind = ours.into();
            assert_eq!(roundtrip, value);
        }
    }

    #[derive(Clone, Default)]
    struct TestWriter {
        buf: Arc<Mutex<Vec<u8>>>,
        failure: Option<WriteFailure>,
    }

    #[derive(Clone, Copy)]
    enum WriteFailure {
        WriteAfter(usize),
        Flush,
    }

    impl Write for TestWriter {
        fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
            if let Some(WriteFailure::WriteAfter(remaining)) = &mut self.failure {
                if *remaining == 0 {
                    self.failure = None;
                    return Err(io::Error::other("write failed"));
                }
                buf = &buf[..buf.len().min(*remaining)];
                *remaining -= buf.len();
            }
            self.buf.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            if matches!(self.failure, Some(WriteFailure::Flush)) {
                self.failure = None;
                return Err(io::Error::other("flush failed"));
            }
            Ok(())
        }
    }

    fn new_test_writer() -> (TestWriter, Arc<Mutex<Vec<u8>>>) {
        let writer = TestWriter::default();
        let buf = writer.buf.clone();
        (writer, buf)
    }

    #[test]
    fn test_std_terminal() {
        // There's unfortunately not much here we can really test, but we'll do our best.
        // TODO: Is there a library we can use to emulate terminal input/output?
        let mut terminal = Terminal::new(
            Box::new(std::io::stdout()),
            Box::new(std::io::stderr()),
            Output::Stdout,
        )
        .unwrap();
        assert!(!terminal.received_ctrl_c());
        let canvas = Canvas::new(10, 1);
        terminal.present(canvas, &[]).unwrap();
    }

    struct FailingWriter;

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "broken pipe"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn test_print_above_write_error_best_effort() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest, 0);
        term.alt = Box::new(FailingWriter);
        term.passthrough_appended_newline = Some(3);

        let messages = [
            Passthrough {
                stream: Output::Stderr, // the alt stream, which fails
                content: "lost".into(),
                newline: true,
            },
            Passthrough {
                stream: Output::Stdout, // the render stream, which works
                content: "kept".into(),
                newline: true,
            },
        ];
        let result = term.print_above(&messages);
        assert!(result.is_err());

        // Later messages must still be written after an earlier write fails.
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert!(written.contains("kept"), "got: {written:?}");

        // After an error the cursor position is unknown, so the re-anchor
        // state must reset rather than go stale.
        assert_eq!(term.passthrough_appended_newline, None);
    }

    #[test]
    fn test_print_above_translates_newlines_in_raw_mode() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest, 0);
        term.raw_mode_enabled = true;

        let messages = [Passthrough {
            stream: Output::Stdout,
            content: "line1\r\nline2\nline3\rline4".into(),
            newline: true,
        }];
        term.print_above(&messages).unwrap();

        // Embedded newlines must become \r\n in raw mode, or multi-line
        // content stair-steps.
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(written, "line1\r\nline2\r\nline3\rline4\r\n");
        assert_eq!(term.passthrough_appended_newline, None);
    }

    fn key_press(c: char) -> Event {
        Event::Key(ct::KeyEvent::new(
            ct::KeyCode::Char(c),
            ct::KeyModifiers::NONE,
        ))
    }

    async fn collect_terminal_events(focus_change: Arc<AtomicBool>) -> Vec<TerminalEvent> {
        let events = [
            Event::FocusGained,
            key_press('a'),
            Event::FocusLost,
            Event::Resize(80, 24),
        ];
        terminal_events(stream::iter(events.map(Ok)), focus_change)
            .map(Result::unwrap)
            .collect()
            .await
    }

    #[apply(test!)]
    async fn test_focus_events_are_dropped_when_focus_change_is_disabled() {
        let events = collect_terminal_events(Arc::new(AtomicBool::new(false))).await;

        assert!(matches!(
            events.as_slice(),
            [
                TerminalEvent::Key(KeyEvent {
                    code: KeyCode::Char('a'),
                    ..
                }),
                TerminalEvent::Resize(80, 24),
            ]
        ));
    }

    #[apply(test!)]
    async fn test_focus_events_are_delivered_when_focus_change_is_enabled() {
        let events = collect_terminal_events(Arc::new(AtomicBool::new(true))).await;

        assert!(matches!(
            events.as_slice(),
            [
                TerminalEvent::FocusGained,
                TerminalEvent::Key(KeyEvent {
                    code: KeyCode::Char('a'),
                    ..
                }),
                TerminalEvent::FocusLost,
                TerminalEvent::Resize(80, 24),
            ]
        ));
    }

    #[apply(test!)]
    async fn test_focus_events_follow_set_focus_change() {
        let (dest, _) = new_test_writer();
        let mut term = new_inline_term(dest, 0);
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let mut events = terminal_events(rx, term.focus_change.clone());

        tx.unbounded_send(Ok(Event::FocusGained)).unwrap();
        tx.unbounded_send(Ok(key_press('a'))).unwrap();
        assert!(matches!(
            events.next().await,
            Some(Ok(TerminalEvent::Key(_)))
        ));

        term.set_focus_change(true).unwrap();
        tx.unbounded_send(Ok(Event::FocusLost)).unwrap();
        assert!(matches!(
            events.next().await,
            Some(Ok(TerminalEvent::FocusLost))
        ));

        term.set_focus_change(false).unwrap();
        tx.unbounded_send(Ok(Event::FocusGained)).unwrap();
        tx.unbounded_send(Ok(key_press('b'))).unwrap();
        assert!(matches!(
            events.next().await,
            Some(Ok(TerminalEvent::Key(KeyEvent {
                code: KeyCode::Char('b'),
                ..
            })))
        ));
    }

    #[test]
    fn test_set_bracketed_paste_emits_sequence_in_raw_mode() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest, 0);
        term.raw_mode_enabled = true;

        term.set_bracketed_paste(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?2004h",
            "expected EnableBracketedPaste escape sequence"
        );

        term.set_bracketed_paste(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?2004h",
            "set_bracketed_paste must be idempotent"
        );

        term.set_bracketed_paste(false).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?2004h\x1b[?2004l",
            "expected DisableBracketedPaste escape sequence"
        );
    }

    #[test]
    fn test_set_bracketed_paste_does_not_emit_without_raw_mode() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest, 0);

        term.set_bracketed_paste(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert!(written.is_empty(), "must not emit without raw mode");
    }

    #[test]
    fn test_set_focus_change_emits_sequence_in_raw_mode() {
        let (mut dest, dest_buf) = new_test_writer();
        dest.failure = Some(WriteFailure::Flush);
        let mut term = new_inline_term(dest, 0);
        term.raw_mode_enabled = true;

        assert!(term.set_focus_change(true).is_err());
        term.set_focus_change(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?1004h",
            "expected EnableFocusChange escape sequence"
        );

        term.set_focus_change(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?1004h",
            "set_focus_change must be idempotent"
        );

        term.set_focus_change(false).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written, "\x1b[?1004h\x1b[?1004l",
            "expected DisableFocusChange escape sequence"
        );
    }

    #[test]
    fn test_set_focus_change_does_not_emit_without_raw_mode() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest, 0);

        term.set_focus_change(true).unwrap();
        let written = String::from_utf8(dest_buf.lock().unwrap().clone()).unwrap();
        assert!(written.is_empty(), "must not emit without raw mode");
    }

    #[cfg(unix)]
    #[test]
    fn retry_enabling_input_preserves_the_keyboard_enhancement_stack() {
        let mut expected = Vec::new();
        expected
            .queue(event::PushKeyboardEnhancementFlags(
                event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES,
            ))
            .unwrap();
        for failure in [
            WriteFailure::WriteAfter(expected.len()),
            WriteFailure::Flush,
        ] {
            let (dest, dest_buf) = new_test_writer();
            let mut term = new_inline_term(
                TestWriter {
                    failure: Some(failure),
                    ..dest
                },
                0,
            );
            term.supports_keyboard_enhancement = true;
            term.set_bracketed_paste(true).unwrap();
            let mut raw_mode_changes = Vec::new();
            let mut set_raw = |enabled| {
                raw_mode_changes.push(enabled);
                Ok(())
            };

            assert!(term.configure_input(true, &mut set_raw).is_err());
            term.configure_input(true, &mut set_raw).unwrap();
            term.configure_input(false, &mut set_raw).unwrap();

            let mut expected = expected.clone();
            expected
                .queue(event::EnableBracketedPaste)
                .unwrap()
                .queue(event::PopKeyboardEnhancementFlags)
                .unwrap()
                .queue(event::DisableBracketedPaste)
                .unwrap();
            assert_eq!(*dest_buf.lock().unwrap(), expected);
            assert_eq!(raw_mode_changes, [true, false]);
        }
    }

    #[test]
    fn rollback_after_failed_input_cleanup_reenables_raw_mode() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_inline_term(dest.clone(), 0);
        term.set_bracketed_paste(true).unwrap();
        term.set_focus_change(true).unwrap();
        let mut raw_mode_changes = Vec::new();
        let mut set_raw = |enabled| {
            raw_mode_changes.push(enabled);
            Ok(())
        };
        term.configure_input(true, &mut set_raw).unwrap();
        dest_buf.lock().unwrap().clear();
        term.dest = FrameWriter::new(Box::new(TestWriter {
            failure: Some(WriteFailure::WriteAfter(0)),
            ..dest
        }));

        assert!(term.configure_input(false, &mut set_raw).is_err());
        term.configure_input(true, &mut set_raw).unwrap();

        let mut expected = Vec::new();
        expected
            .queue(event::DisableFocusChange)
            .unwrap()
            .queue(event::EnableFocusChange)
            .unwrap();
        assert_eq!(*dest_buf.lock().unwrap(), expected);
        term.configure_input(false, set_raw).unwrap();
        assert_eq!(raw_mode_changes, [true, false, true, false]);
    }

    #[test]
    fn test_suspend_and_resume_fullscreen() {
        let (dest, dest_buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 0, 5);

        term.suspend().unwrap();
        let mut expected = Vec::new();
        expected
            .queue(terminal::LeaveAlternateScreen)
            .unwrap()
            .queue(cursor::Show)
            .unwrap();
        assert_eq!(*dest_buf.lock().unwrap(), expected);
        assert_eq!(term.prev_canvas_height, 0);

        term.resume().unwrap();
        expected
            .queue(cursor::Hide)
            .unwrap()
            .queue(terminal::EnterAlternateScreen)
            .unwrap();
        assert_eq!(*dest_buf.lock().unwrap(), expected);
    }

    #[test]
    fn test_suspend_and_resume_inline() {
        let cases = [
            ("", ["", "Edited draft", "Status", ""]),
            (
                "Editor output\r\n",
                ["Editor output", "", "Edited draft", "Status"],
            ),
            (
                "Editor output",
                ["Editor output", "Edited draft", "Status", ""],
            ),
        ];
        for (child_output, expected_lines) in cases {
            let (dest, dest_buf) = new_test_writer();
            let mut term = new_inline_term_with_size(dest, 0, (40, 5));
            let draft = element!(Text(content: "Draft\nStatus")).render(None);
            term.write_canvas(None, &draft).unwrap();

            term.suspend().unwrap();
            term.dest.write_all(child_output.as_bytes()).unwrap();
            term.resume().unwrap();
            let resumed_len = dest_buf.lock().unwrap().len();
            term.clear_canvas().unwrap();
            assert_eq!(dest_buf.lock().unwrap().len(), resumed_len);

            let edited = element!(Text(content: "Edited draft\nStatus")).render(None);
            term.write_canvas(None, &edited).unwrap();

            let mut vt = avt::Vt::new(40, 5);
            vt.feed_str(std::str::from_utf8(&dest_buf.lock().unwrap()).unwrap());
            let lines: Vec<_> = (0..4)
                .map(|y| vt.line(y).text().trim_end().to_string())
                .collect();
            assert_eq!(lines, expected_lines, "{child_output:?}");
        }
    }

    #[test]
    fn test_failed_suspend_forgets_the_previous_canvas() {
        let (dest, _) = new_test_writer();
        let mut term = new_inline_term(dest, 3);
        term.dest = FrameWriter::new(Box::new(FailingWriter));
        term.passthrough_appended_newline = Some(4);
        assert!(term.suspend().is_err());
        assert_eq!(term.prev_canvas_height, 0);
        assert_eq!(term.passthrough_appended_newline, None);
    }

    #[test]
    fn retry_resume_preserves_successful_screen_operations() {
        let mut hide_cursor = Vec::new();
        hide_cursor.queue(cursor::Hide).unwrap();
        for fullscreen in [false, true] {
            let mut expected = hide_cursor.clone();
            if fullscreen {
                expected.queue(terminal::EnterAlternateScreen).unwrap();
            } else {
                expected.extend_from_slice(b"\r\n");
            }
            for failure in [
                WriteFailure::WriteAfter(hide_cursor.len()),
                WriteFailure::Flush,
            ] {
                let (dest, dest_buf) = new_test_writer();
                let mut term = new_inline_term(dest.clone(), 0);
                term.fullscreen = fullscreen;
                term.suspend().unwrap();
                dest_buf.lock().unwrap().clear();
                term.dest = FrameWriter::new(Box::new(TestWriter {
                    failure: Some(failure),
                    ..dest
                }));

                assert!(term.resume().is_err());
                term.resume().unwrap();

                assert_eq!(*dest_buf.lock().unwrap(), expected);
            }
        }
    }

    fn render_canvas_to_vt(canvas: &Canvas, cols: usize, rows: usize) -> avt::Vt {
        render_canvases_to_vt(&[canvas], cols, rows)
    }

    fn render_canvases_to_vt(canvases: &[&Canvas], cols: usize, rows: usize) -> avt::Vt {
        let mut buf = Vec::new();
        for (i, canvas) in canvases.iter().enumerate() {
            if i > 0 {
                super::clear_canvas_inline(&mut buf, canvases[i - 1].height() as _).unwrap();
            }
            canvas.write_ansi_without_final_newline(&mut buf).unwrap();
        }
        let mut vt = avt::Vt::new(cols, rows);
        vt.feed_str(&String::from_utf8(buf).unwrap());
        vt
    }

    #[test]
    fn test_inline_rewrite_single_line_cursor() {
        let mut canvas = Canvas::new(10, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hello", CanvasTextStyle::default());

        let vt = render_canvas_to_vt(&canvas, 10, 5);

        assert_eq!(vt.line(0).text(), "hello     ");
        assert_eq!(vt.cursor().row, 0, "cursor should stay on the first row");

        // clear and rerender with new content
        let mut canvas2 = Canvas::new(10, 1);
        canvas2
            .subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "world", CanvasTextStyle::default());

        let vt = render_canvases_to_vt(&[&canvas, &canvas2], 10, 5);

        assert_eq!(vt.line(0).text(), "world     ");
        assert_eq!(vt.cursor().row, 0);
    }

    #[test]
    fn test_inline_rewrite_multi_line_cursor() {
        let mut canvas = Canvas::new(10, 3);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "line1", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 2, "line3", CanvasTextStyle::default());

        let vt = render_canvas_to_vt(&canvas, 10, 5);

        assert_eq!(vt.line(0).text(), "line1     ");
        assert_eq!(vt.line(1).text(), "          ");
        assert_eq!(vt.line(2).text(), "line3     ");
        assert_eq!(
            vt.cursor().row,
            2,
            "cursor should be on the last content row"
        );

        // clear and rerender with fewer lines
        let mut canvas2 = Canvas::new(10, 2);
        canvas2
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "new1", CanvasTextStyle::default());
        canvas2
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "new2", CanvasTextStyle::default());

        let vt = render_canvases_to_vt(&[&canvas, &canvas2], 10, 5);

        assert_eq!(vt.line(0).text(), "new1      ");
        assert_eq!(vt.line(1).text(), "new2      ");
        assert_eq!(
            vt.line(2).text(),
            "          ",
            "old line 3 should be cleared"
        );
        assert_eq!(vt.cursor().row, 1);
    }

    #[test]
    fn test_inline_rewrite_no_extra_blank_line() {
        let mut canvas = Canvas::new(10, 2);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "second", CanvasTextStyle::default());

        let vt = render_canvas_to_vt(&canvas, 10, 5);

        assert_eq!(vt.line(0).text(), "first     ");
        assert_eq!(vt.line(1).text(), "second    ");
        assert_eq!(vt.cursor().row, 1, "cursor stays on last content row");

        // clear and rerender
        let mut canvas2 = Canvas::new(10, 2);
        canvas2
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "third", CanvasTextStyle::default());
        canvas2
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "fourth", CanvasTextStyle::default());

        let vt = render_canvases_to_vt(&[&canvas, &canvas2], 10, 5);

        assert_eq!(vt.line(0).text(), "third     ");
        assert_eq!(vt.line(1).text(), "fourth    ");
        assert_eq!(vt.cursor().row, 1);
    }

    #[test]
    fn test_fullscreen_diff_preserves_origin() {
        let mut prev = Canvas::new(10, 2);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "second", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "changed", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 1, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        write!(setup, "log\r\n").unwrap();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "log       ");
        assert_eq!(vt.line(1).text(), "first     ");
        assert_eq!(vt.line(2).text(), "changed   ");
        assert_eq!(
            vt.cursor().row,
            2,
            "cursor should stay on the canvas bottom"
        );
    }

    #[test]
    fn test_fullscreen_clear_preserves_output_above() {
        let mut canvas = Canvas::new(10, 2);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "second", CanvasTextStyle::default());

        let (dest, clear_buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 1, canvas.height() as _);
        term.clear_canvas().unwrap();

        let mut setup = Vec::new();
        write!(setup, "log\r\n").unwrap();
        canvas.write_ansi_without_final_newline(&mut setup).unwrap();
        write!(setup, "\r\ntail").unwrap();
        setup.queue(cursor::MoveTo(0, 0)).unwrap();
        setup.extend_from_slice(&clear_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "log       ");
        assert_eq!(vt.line(1).text(), "          ");
        assert_eq!(vt.line(2).text(), "          ");
        assert_eq!(vt.line(3).text(), "          ");
    }

    fn new_fullscreen_term(
        dest: TestWriter,
        prev_canvas_top_row: u16,
        prev_canvas_height: u16,
    ) -> CrosstermBackend<'static> {
        CrosstermBackend {
            input_is_terminal: false,
            dest: FrameWriter::new(Box::new(dest)),
            alt: Box::new(io::sink()),
            output: Output::Stdout,
            fullscreen: true,
            mouse_capture: false,
            bracketed_paste: false,
            focus_change: Default::default(),
            raw_mode_enabled: false,
            supports_keyboard_enhancement: false,
            enabled_keyboard_enhancement: false,
            active_focus_change: false,
            active_mouse_capture: false,
            active_bracketed_paste: false,
            prev_canvas_top_row,
            prev_canvas_height,
            size: None,
            prev_size_on_write: None,
            passthrough_appended_newline: None,
            discard_input_before_reopen: false,
            resume_step: ResumeStep::default(),
            inline_anchored: false,
            inline_anchor: InlineAnchor::Tail,
            inline_saved_start: None,
            history_blank_anchor: false,
            resize_pending: false,
            resize_cursor: None,
        }
    }

    fn new_inline_term(dest: TestWriter, prev_canvas_height: u16) -> CrosstermBackend<'static> {
        new_inline_term_with_size(dest, prev_canvas_height, (10, 10))
    }

    fn new_inline_term_with_size(
        dest: TestWriter,
        prev_canvas_height: u16,
        term_size: (u16, u16),
    ) -> CrosstermBackend<'static> {
        CrosstermBackend {
            input_is_terminal: false,
            dest: FrameWriter::new(Box::new(dest)),
            alt: Box::new(io::sink()),
            output: Output::Stdout,
            fullscreen: false,
            mouse_capture: false,
            bracketed_paste: false,
            focus_change: Default::default(),
            raw_mode_enabled: false,
            supports_keyboard_enhancement: false,
            enabled_keyboard_enhancement: false,
            active_focus_change: false,
            active_mouse_capture: false,
            active_bracketed_paste: false,
            prev_canvas_top_row: 0,
            prev_canvas_height,
            size: Some(term_size),
            prev_size_on_write: None,
            passthrough_appended_newline: None,
            discard_input_before_reopen: false,
            resume_step: ResumeStep::default(),
            inline_anchored: false,
            inline_anchor: InlineAnchor::Tail,
            inline_saved_start: None,
            history_blank_anchor: false,
            resize_pending: false,
            resize_cursor: None,
        }
    }

    /// Run an inline diff (prev → next) and return the raw diff bytes plus
    /// an `avt::Vt` showing the final visible state.
    fn inline_diff_vt(prev: &Canvas, next: &Canvas, term_size: (u16, u16)) -> (Vec<u8>, avt::Vt) {
        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, prev.height() as _, term_size);
        term.write_canvas(Some(prev), next).unwrap();

        let diff = diff_buf.lock().unwrap().clone();
        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff);

        let mut vt = avt::Vt::new(term_size.0 as _, term_size.1 as _);
        vt.feed_str(&String::from_utf8(setup).unwrap());
        (diff, vt)
    }

    #[test]
    fn test_inline_diff_unchanged_row_skipped() {
        let mut prev = Canvas::new(10, 2);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "second", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "first", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "changed", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        // Build vt: render prev, then apply diff output.
        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "first     ");
        assert_eq!(vt.line(1).text(), "changed   ");
        assert_eq!(vt.cursor().row, 1);
    }

    #[test]
    fn test_inline_diff_shrinking() {
        let mut prev = Canvas::new(10, 3);
        prev.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 1, "bbb", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 2, "ccc", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "ddd", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "aaa       ");
        assert_eq!(vt.line(1).text(), "ddd       ");
        assert_eq!(
            vt.line(2).text(),
            "          ",
            "old row 2 should be cleared"
        );
        assert_eq!(vt.cursor().row, 1, "cursor on last row of new canvas");
    }

    #[test]
    fn test_inline_diff_growing() {
        let mut prev = Canvas::new(10, 2);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "bbb", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 3);
        next.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 1, "bbb", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 2, "ccc", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "aaa       ");
        assert_eq!(vt.line(1).text(), "bbb       ");
        assert_eq!(vt.line(2).text(), "ccc       ");
        assert_eq!(vt.cursor().row, 2, "cursor on last row of new canvas");
    }

    #[test]
    fn test_inline_diff_non_adjacent_rows_forward() {
        // Two non-adjacent rows change within the existing canvas. The diff
        // visits row 1 first (moving the cursor up from row 4), then row 3
        // (moving forward but still within the old canvas). This exercises the
        // Greater branch when y < prev_height.
        let style = CanvasTextStyle::default();

        let mut prev = Canvas::new(10, 5);
        for i in 0..5 {
            prev.subview_mut(0, 0, 0, 0, 10, 5)
                .set_text(0, i, &format!("row{i}"), style);
        }

        let mut next = Canvas::new(10, 5);
        for i in 0..5 {
            next.subview_mut(0, 0, 0, 0, 10, 5)
                .set_text(0, i, &format!("row{i}"), style);
        }
        // Use same-length replacements to avoid masking the bug with
        // trailing-cell issues in write_ansi_row_without_newline.
        next.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 1, "AAA1", style);
        next.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 3, "BBB3", style);

        let (_diff, vt) = inline_diff_vt(&prev, &next, (10, 10));

        assert_eq!(vt.line(0).text(), "row0      ");
        assert_eq!(vt.line(1).text(), "AAA1      ");
        assert_eq!(vt.line(2).text(), "row2      ");
        assert_eq!(vt.line(3).text(), "BBB3      ");
        assert_eq!(vt.line(4).text(), "row4      ");
    }

    #[test]
    fn test_inline_diff_growing_at_bottom_of_screen() {
        // Simulate the canvas being at the bottom of the terminal so that
        // growing from 1 row to 2 requires scrolling. MoveToNextLine (CSI E)
        // won't create new lines at the screen bottom — only \r\n will.
        let style = CanvasTextStyle::default();

        let mut prev = Canvas::new(10, 1);
        prev.subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hello", style);

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", style);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "world", style);

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        // Fill the VT so the canvas starts on the last row, then apply the diff.
        let mut setup = Vec::new();
        let vt_rows = 5;
        for i in 0..vt_rows - 1 {
            write!(setup, "line{i}\r\n").unwrap();
        }
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, vt_rows);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        // The VT should have scrolled: line0 is gone, canvas occupies last 2 rows.
        assert_eq!(vt.line(vt_rows - 2).text(), "hello     ");
        assert_eq!(vt.line(vt_rows - 1).text(), "world     ");
        assert_eq!(
            vt.cursor().row,
            vt_rows - 1,
            "cursor on last row of new canvas"
        );
    }

    #[test]
    fn test_inline_diff_identical_canvas_is_noop() {
        let mut canvas = Canvas::new(10, 2);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "world", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, canvas.height() as _);
        term.write_canvas(Some(&canvas), &canvas).unwrap();

        assert!(
            diff_buf.lock().unwrap().is_empty(),
            "identical canvas should produce no output"
        );
    }

    #[test]
    fn test_fullscreen_diff_identical_canvas_is_noop() {
        let mut canvas = Canvas::new(10, 2);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "world", CanvasTextStyle::default());

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 0, canvas.height() as _);
        term.write_canvas(Some(&canvas), &canvas).unwrap();

        // Fullscreen always queues a final MoveTo for cursor repositioning,
        // but no row content should be written. Verify by checking the output
        // contains no row data (the only bytes are the trailing MoveTo).
        let buf = diff_buf.lock().unwrap();
        let s = String::from_utf8(buf.clone()).unwrap();
        assert!(
            !s.contains("hello") && !s.contains("world"),
            "identical canvas should not rewrite any row content"
        );
    }

    #[test]
    fn test_inline_diff_styled_text_preserved() {
        let bold_style = CanvasTextStyle {
            weight: Weight::Bold,
            color: Some(Color::Red),
            ..Default::default()
        };

        let mut prev = Canvas::new(10, 2);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", bold_style);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "old", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", bold_style);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "new", bold_style);

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_inline_term(dest, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        // Row 0 unchanged: bold red "hello"
        let row0 = vt.line(0);
        assert_eq!(row0.text(), "hello     ");
        assert!(row0.cells()[0].pen().is_bold());
        assert!(row0.cells()[0].pen().foreground().is_some());

        // Row 1 updated: bold red "new"
        let row1 = vt.line(1);
        assert_eq!(row1.text(), "new       ");
        assert!(row1.cells()[0].pen().is_bold());
        assert!(row1.cells()[0].pen().foreground().is_some());
    }

    #[test]
    fn test_fullscreen_diff_styled_text_preserved() {
        let underline_style = CanvasTextStyle {
            underline: true,
            color: Some(Color::Green),
            ..Default::default()
        };

        let mut prev = Canvas::new(10, 2);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "keep", underline_style);
        prev.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "old", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 2);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "keep", underline_style);
        next.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "new", underline_style);

        let (dest, diff_buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 0, prev.height() as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&diff_buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 5);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        // Row 0 unchanged
        let row0 = vt.line(0);
        assert_eq!(row0.text(), "keep      ");
        assert!(row0.cells()[0].pen().is_underline());

        // Row 1 updated with underline green
        let row1 = vt.line(1);
        assert_eq!(row1.text(), "new       ");
        assert!(row1.cells()[0].pen().is_underline());
        assert!(row1.cells()[0].pen().foreground().is_some());
    }

    #[test]
    fn test_inline_diff_at_terminal_height_boundary() {
        // Canvas height == terminal height uses the normal diff path when only
        // visible rows changed (no off-screen changes trigger a fallback).
        let mut prev = Canvas::new(10, 5);
        prev.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        prev.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 4, "bbb", CanvasTextStyle::default());

        let mut next = Canvas::new(10, 5);
        next.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 0, "aaa", CanvasTextStyle::default());
        next.subview_mut(0, 0, 0, 0, 10, 5)
            .set_text(0, 4, "ccc", CanvasTextStyle::default());

        let (_diff, vt) = inline_diff_vt(&prev, &next, (10, 5));

        assert_eq!(vt.line(0).text(), "aaa       ");
        assert_eq!(vt.line(4).text(), "ccc       ");
    }

    #[test]
    fn test_inline_diff_tall_canvas_visible_change() {
        // Canvas (8 rows) taller than terminal (5 rows). Only the last row
        // changes, which is in the visible area — the normal diff path should
        // handle it without a full clear+rewrite.
        let style = CanvasTextStyle::default();

        let mut prev = Canvas::new(10, 8);
        for i in 0..8 {
            prev.subview_mut(0, 0, 0, 0, 10, 8)
                .set_text(0, i, &format!("row{i}"), style);
        }

        let mut next = Canvas::new(10, 8);
        for i in 0..7 {
            next.subview_mut(0, 0, 0, 0, 10, 8)
                .set_text(0, i, &format!("row{i}"), style);
        }
        next.subview_mut(0, 0, 0, 0, 10, 8)
            .set_text(0, 7, "CHANGED", style);

        let (diff, vt) = inline_diff_vt(&prev, &next, (10, 5));

        // Should NOT contain a full clear (ClearAll = ESC[2J)
        let diff_str = String::from_utf8_lossy(&diff);
        assert!(
            !diff_str.contains("\x1b[2J"),
            "expected row-level diff, not full clear; got: {diff_str:?}"
        );

        // The bottom 5 rows of the 8-row canvas are visible in the terminal.
        assert_eq!(vt.line(0).text(), "row3      ");
        assert_eq!(vt.line(4).text(), "CHANGED   ");
    }

    #[test]
    fn test_inline_diff_tall_canvas_offscreen_change() {
        // Canvas (8 rows) taller than terminal (5 rows). A row above the
        // visible area changes — this must trigger the full-rewrite fallback
        // since we can't cursor to an off-screen row.
        let style = CanvasTextStyle::default();

        let mut prev = Canvas::new(10, 8);
        for i in 0..8 {
            prev.subview_mut(0, 0, 0, 0, 10, 8)
                .set_text(0, i, &format!("row{i}"), style);
        }

        let mut next = Canvas::new(10, 8);
        for i in 0..8 {
            next.subview_mut(0, 0, 0, 0, 10, 8)
                .set_text(0, i, &format!("row{i}"), style);
        }
        // Change row 1, which is above the visible area (visible_start = 8-5 = 3).
        next.subview_mut(0, 0, 0, 0, 10, 8)
            .set_text(0, 1, "OFFSCR", style);

        let (diff, vt) = inline_diff_vt(&prev, &next, (10, 5));

        // Should contain a full clear (ClearAll = ESC[2J, because
        // prev_canvas_height >= term_height triggers the heavy clear path).
        let diff_str = String::from_utf8_lossy(&diff);
        assert!(
            diff_str.contains("\x1b[2J"),
            "expected full clear fallback; got: {diff_str:?}"
        );

        // After full rewrite, the bottom 5 rows of the new canvas are visible.
        assert_eq!(vt.line(0).text(), "row3      ");
        assert_eq!(vt.line(4).text(), "row7      ");
    }

    #[test]
    fn test_inline_diff_sequential_updates() {
        let style = CanvasTextStyle::default();

        let mut c1 = Canvas::new(10, 2);
        c1.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", style);
        c1.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "bbb", style);

        let mut c2 = Canvas::new(10, 2);
        c2.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", style);
        c2.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "ccc", style);

        let mut c3 = Canvas::new(10, 3);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "xxx", style);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 1, "ccc", style);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 2, "ddd", style);

        let (dest, buf) = new_test_writer();
        let mut term = new_inline_term(dest, c1.height() as _);

        // First diff: c1 -> c2
        term.write_canvas(Some(&c1), &c2).unwrap();
        // Second diff: c2 -> c3
        term.write_canvas(Some(&c2), &c3).unwrap();

        let mut setup = Vec::new();
        c1.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 6);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "xxx       ");
        assert_eq!(vt.line(1).text(), "ccc       ");
        assert_eq!(vt.line(2).text(), "ddd       ");
        assert_eq!(vt.cursor().row, 2, "cursor on last row of final canvas");
    }

    #[test]
    fn test_fullscreen_diff_sequential_updates() {
        let style = CanvasTextStyle::default();

        let mut c1 = Canvas::new(10, 2);
        c1.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", style);
        c1.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "bbb", style);

        let mut c2 = Canvas::new(10, 2);
        c2.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "aaa", style);
        c2.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "ccc", style);

        let mut c3 = Canvas::new(10, 3);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "xxx", style);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 1, "ccc", style);
        c3.subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 2, "ddd", style);

        let (dest, buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 0, c1.height() as _);

        term.write_canvas(Some(&c1), &c2).unwrap();
        term.write_canvas(Some(&c2), &c3).unwrap();

        let mut setup = Vec::new();
        c1.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&buf.lock().unwrap());

        let mut vt = avt::Vt::new(10, 6);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "xxx       ");
        assert_eq!(vt.line(1).text(), "ccc       ");
        assert_eq!(vt.line(2).text(), "ddd       ");
        assert_eq!(vt.cursor().row, 2, "cursor on last row of final canvas");
    }

    #[test]
    fn test_borrowed_writers() {
        let mut stdout_buf: Vec<u8> = Vec::new();
        let mut stderr_buf: Vec<u8> = Vec::new();

        {
            let mut terminal = Terminal::new(
                Box::new(&mut stdout_buf),
                Box::new(&mut stderr_buf),
                Output::Stdout,
            )
            .unwrap();
            let canvas = Canvas::new(10, 1);
            terminal.present(canvas, &[]).unwrap();
        }

        assert!(!stdout_buf.is_empty());
    }

    /// Helper: build a pair of 10×5 canvases (4 content rows + 1 footer) that
    /// differ only in a single cell's background color on `changed_row`,
    /// simulating a mouse-highlight overlay.
    fn make_fullscreen_diff_canvases(changed_row: usize) -> (Canvas, Canvas) {
        let style = CanvasTextStyle::default();
        let width = 10;
        let height = 5;

        let build = |highlight: bool| {
            let mut c = Canvas::new(width, height);
            let mut sv = c.subview_mut(0, 0, 0, 0, width, height);
            for y in 0..4u32 {
                sv.set_text(0, y as isize, &format!("row{y}"), style);
            }
            sv.set_text(0, 4, "FOOTER", style);
            sv.set_background_color(0, 4, width, 1, Color::Green);
            if highlight {
                sv.set_background_color(0, changed_row as isize, 1, 1, Color::Yellow);
            }
            c
        };

        (build(false), build(true))
    }

    /// Verify that with `prev_canvas_top_row = 0` the fullscreen row-level
    /// diff writes each changed row to its correct terminal position.
    ///
    /// Uses a layout with numbered content rows and a distinct footer, where
    /// a single cell changes between frames (as a mouse-highlight overlay
    /// would cause).
    #[test]
    fn test_fullscreen_diff_zero_top_row_renders_correctly() {
        let (prev, next) = make_fullscreen_diff_canvases(2);
        let width = prev.width();
        let height = prev.height();

        let (dest, buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 0, height as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        // Replay: write prev canvas as the baseline already on screen,
        // then apply the diff on top.
        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&buf.lock().unwrap());

        let mut vt = avt::Vt::new(width, height + 2);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        assert_eq!(vt.line(0).text(), "row0      ");
        assert_eq!(vt.line(1).text(), "row1      ");
        assert_eq!(vt.line(2).text(), "row2      ");
        assert_eq!(vt.line(3).text(), "row3      ");
        assert_eq!(
            vt.line(4).text(),
            "FOOTER    ",
            "every row must appear at its correct terminal position"
        );
    }

    /// Counterpart: with a non-zero `prev_canvas_top_row`, every changed row Y
    /// is written to terminal line `top_row + Y` instead of line Y.  Unchanged
    /// rows are skipped by `row_eq`, so the corruption is never self-correcting.
    ///
    /// This demonstrates why `prev_canvas_top_row` must be anchored at 0 in
    /// fullscreen mode — any stale cursor position causes the entire diff to
    /// be offset.
    #[test]
    fn test_fullscreen_diff_nonzero_top_row_offsets_changed_rows() {
        let (prev, next) = make_fullscreen_diff_canvases(1);
        let width = prev.width();
        let height = prev.height();

        // With top_row = 2 (simulating a stale cursor value), the diff for
        // changed row 1 writes to terminal position 2+1 = 3 instead of 1.
        let (dest, buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 2, height as _);
        term.write_canvas(Some(&prev), &next).unwrap();

        let mut setup = Vec::new();
        prev.write_ansi_without_final_newline(&mut setup).unwrap();
        setup.extend_from_slice(&buf.lock().unwrap());

        let mut vt = avt::Vt::new(width, height + 4);
        vt.feed_str(&String::from_utf8(setup).unwrap());

        // The changed background lands on row 3 with a stale origin. Cell
        // damage no longer rewrites the unrelated row text to demonstrate it.
        assert_eq!(
            vt.line(3).text(),
            "row3      ",
            "unchanged text is preserved even when the origin is wrong"
        );
        assert!(
            vt.line(3)[0].pen().background().is_some(),
            "the highlight is misplaced onto row 3"
        );
    }

    /// Regression test: exercises the full initial-write → diff pipeline.
    ///
    /// `write_canvas(None, …)` must set `prev_canvas_top_row` to 0.  This path
    /// runs both on the very first frame and whenever `clear_terminal_output()`
    /// triggers a full rewrite on a subsequent frame — in either case the
    /// cursor may not be at (0, 0), so the code must reset it explicitly.
    ///
    /// Without the fix, the old code called `cursor::position()` which returns
    /// a stale value inside `BeginSynchronizedUpdate` on real terminals, and
    /// fails outright in non-TTY test environments (timeout → panic).
    #[test]
    fn test_fullscreen_initial_write_sets_zero_top_row() {
        let (initial, next) = make_fullscreen_diff_canvases(2);
        let width = initial.width();
        let height = initial.height();

        let (dest, buf) = new_test_writer();
        let mut term = new_fullscreen_term(dest, 99, 0); // start with intentionally wrong value

        // The initial write must set prev_canvas_top_row = 0 (the fix).
        // Without the fix, this panics due to cursor::position() timeout.
        term.write_canvas(None, &initial).unwrap();
        assert_eq!(
            term.prev_canvas_top_row, 0,
            "initial fullscreen write must anchor prev_canvas_top_row at 0"
        );

        // Subsequent diff should render correctly with top_row = 0.
        term.write_canvas(Some(&initial), &next).unwrap();

        let mut vt = avt::Vt::new(width, height + 2);
        vt.feed_str(&String::from_utf8(buf.lock().unwrap().clone()).unwrap());

        assert_eq!(vt.line(0).text(), "row0      ");
        assert_eq!(vt.line(1).text(), "row1      ");
        assert_eq!(vt.line(2).text(), "row2      ");
        assert_eq!(vt.line(3).text(), "row3      ");
        assert_eq!(vt.line(4).text(), "FOOTER    ");
    }

    // A cached canvas may still be taller after the backend observes a resize.
    fn fullscreen_shrink_canvases() -> (Canvas, Canvas, Canvas) {
        assert_eq!(unicode_width::UnicodeWidthStr::width("╰────────╯"), 10);
        fn canvas(height: usize, bottom: &str) -> Canvas {
            let mut canvas = Canvas::new(10, height);
            let mut view = canvas.subview_mut(0, 0, 0, 0, 10, height);
            for (row, text) in [(0, "TITLE"), (1, "body"), (2, "FOOTER"), (3, bottom)] {
                view.set_text(0, row, text, CanvasTextStyle::default());
            }
            if height > 4 {
                view.set_text(0, 4, "old tail4", CanvasTextStyle::default());
                view.set_text(0, 5, "old tail5", CanvasTextStyle::default());
            }
            canvas
        }
        (
            canvas(6, "old bottom"),
            canvas(4, "╰────────╯"),
            canvas(4, "old bottom"),
        )
    }

    fn fullscreen_shrink_terminal(
        previous_size: (u16, u16),
    ) -> (CrosstermBackend<'static>, Arc<Mutex<Vec<u8>>>) {
        let (writer, bytes) = new_test_writer();
        let mut terminal = new_fullscreen_term(writer, 0, 6);
        terminal.size = Some((10, 4));
        terminal.prev_size_on_write = Some(previous_size);
        (terminal, bytes)
    }

    fn fullscreen_shrink_vt(seed: &Canvas) -> avt::Vt {
        let mut bytes = Vec::new();
        seed.write_ansi_without_final_newline(&mut bytes).unwrap();
        let mut vt = avt::Vt::new(10, 4);
        vt.feed_str(&String::from_utf8(bytes).unwrap());
        vt
    }

    fn fullscreen_shrink_feed(vt: &mut avt::Vt, bytes: &Arc<Mutex<Vec<u8>>>) {
        let bytes = std::mem::take(&mut *bytes.lock().unwrap());
        vt.feed_str(&String::from_utf8(bytes).unwrap());
    }

    fn fullscreen_shrink_assert_border(vt: &avt::Vt) {
        assert_eq!(vt.line(0).text(), "TITLE     ");
        assert_eq!(vt.line(2).text(), "FOOTER    ");
        assert_eq!(
            vt.line(3).text(),
            "╰────────╯",
            "actual VT must retain bottom border"
        );
    }

    #[test]
    fn fullscreen_shrink_regression_retains_bottom_after_stale_tall_canvas() {
        let (previous, next, seed) = fullscreen_shrink_canvases();
        let (mut terminal, bytes) = fullscreen_shrink_terminal((10, 4));
        let mut vt = fullscreen_shrink_vt(&seed);
        terminal.write_canvas(Some(&previous), &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        fullscreen_shrink_assert_border(&vt);
        // This persistence assertion is only reached once the shrink passes.
        terminal.write_canvas(Some(&next), &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        fullscreen_shrink_assert_border(&vt);
    }

    #[test]
    fn fullscreen_shrink_control_size_change_full_rewrite() {
        let (previous, next, seed) = fullscreen_shrink_canvases();
        let (mut terminal, bytes) = fullscreen_shrink_terminal((10, 6));
        let mut vt = fullscreen_shrink_vt(&seed);
        terminal.write_canvas(Some(&previous), &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        fullscreen_shrink_assert_border(&vt);
    }

    #[test]
    fn fullscreen_shrink_control_equal_height_diff() {
        let (_, next, seed) = fullscreen_shrink_canvases();
        let (mut terminal, bytes) = fullscreen_shrink_terminal((10, 4));
        terminal.prev_canvas_height = 4;
        let mut vt = fullscreen_shrink_vt(&seed);
        terminal.write_canvas(Some(&seed), &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        fullscreen_shrink_assert_border(&vt);
    }

    #[test]
    fn fullscreen_shrink_control_explicit_full_rewrite_recovery() {
        let (previous, next, seed) = fullscreen_shrink_canvases();
        let (mut terminal, bytes) = fullscreen_shrink_terminal((10, 4));
        let mut vt = fullscreen_shrink_vt(&seed);
        terminal.write_canvas(Some(&previous), &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        terminal.write_canvas(None, &next).unwrap();
        fullscreen_shrink_feed(&mut vt, &bytes);
        fullscreen_shrink_assert_border(&vt);
    }

    #[test]
    fn queued_inline_diff_cannot_overwrite_history_after_frontend_shrink() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (60, 40));
        term.history_blank_anchor = true;
        let mut vt = avt::Vt::new(60, 40);
        for index in 0..70 {
            vt.feed_str(&format!("Earlier history line {index}\r\n"));
        }
        vt.feed_str("\r\n");
        let canvas = |status: &str| {
            let mut canvas = Canvas::new(60, 13);
            for (row, text) in [(0, "Live prose"), (6, status), (12, "DraftKept")] {
                canvas.subview_mut(0, 0, 0, 0, 60, 13).set_text(
                    0,
                    row,
                    text,
                    CanvasTextStyle::default(),
                );
            }
            canvas
        };
        let previous = canvas("Old spinner");
        term.write_canvas(None, &previous).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());

        // Encode with the last preflight's dimensions, then resize the frontend
        // before it receives those bytes. No application-side recheck can
        // invalidate output which is already in flight.
        assert!(!term.reanchor_canvas(Some(&previous)).unwrap());
        term.write_canvas(Some(&previous), &canvas("New spinner"))
            .unwrap();
        term.park_canvas().unwrap();
        let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
        vt.resize(40, 12);
        vt.feed_str(&frame);
        let lines = vt.text();
        for index in 0..70 {
            let expected = format!("Earlier history line {index}");
            assert_eq!(
                lines.iter().filter(|line| **line == expected).count(),
                1,
                "queued diff lost or duplicated {expected}: {lines:?}"
            );
        }
    }

    #[test]
    fn test_inline_frame_anchor_survives_height_changes_without_erasing_history() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (80, 20));
        let mut vt = avt::Vt::new(80, 20);
        vt.feed_str("HistorySentinel\r\n");
        let mut previous = None;
        // avt retains each existing line as-is when its width changes. Real
        // host reflow is covered by inline_history_pty.cjs; this parser can
        // meaningfully exercise height changes and the emitted cursor moves.
        for (cols, rows) in [(80, 20), (80, 40), (80, 20), (80, 8), (80, 20)] {
            vt.resize(cols, rows);
            term.size = Some((cols as u16, rows as u16));
            term.resize_cursor = Some((vt.cursor().col as u16, vt.cursor().row as u16));
            if term.reanchor_canvas(previous.as_ref()).unwrap() {
                previous = None;
            }
            let canvas = element! {
                View(width: cols as u32, flex_direction: FlexDirection::Column) {
                    Text(content: "StatusMarker long status with enough text to wrap at narrow widths")
                    Text(content: "TodoMarker")
                    Text(content: "─".repeat(cols))
                    Text(content: "InputMarker")
                }
            }.render(Some(cols));
            term.write_canvas(previous.as_ref(), &canvas).unwrap();
            term.park_canvas().unwrap();
            previous = Some(canvas);
            let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
            assert!(
                !frame.contains("\x1b[2J"),
                "must not clear the whole screen"
            );
            assert!(!frame.contains("\x1b[3J"), "must not purge scrollback");
            vt.feed_str(&frame);
            let text = vt.text().join("\n");
            for marker in [
                "HistorySentinel",
                "StatusMarker",
                "TodoMarker",
                "InputMarker",
            ] {
                assert_eq!(text.matches(marker).count(), 1, "{cols} columns: {text}");
            }
        }
    }

    #[test]
    fn repeated_rows_do_not_force_extra_repainting() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (40, 20));
        let mut vt = avt::Vt::new(40, 20);
        vt.feed_str("CallerHistory\r\n");
        let repeated = "Repeated colored prose stays in place";
        let mut previous = None;
        for first in ["Original first line", repeated] {
            term.reanchor_canvas(previous.as_ref()).unwrap();
            let canvas = element! {
                Text(content: format!("{first}\n{repeated}\n{repeated}\nFooterKeep"), color: Color::Green)
            }.render(Some(40));
            term.write_canvas(previous.as_ref(), &canvas).unwrap();
            term.park_canvas().unwrap();
            let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
            assert!(
                !frame.contains("\x1b[1M") && !frame.contains("\x1b[2M"),
                "a move must save actual row bytes"
            );
            vt.feed_str(&frame);
            assert_eq!(vt.line(1).text().trim_end(), first);
            for row in [2, 3] {
                assert_eq!(vt.line(row).text().trim_end(), repeated);
            }
            previous = Some(canvas);
        }
    }

    #[test]
    fn growing_and_rolling_prose_keeps_footer_draft_history_and_cell_styles() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (40, 30));
        term.history_blank_anchor = true;
        let mut vt = avt::Vt::new(40, 30);
        vt.feed_str("CallerHistory\r\n\r\n");
        let body = [
            "Alpha 界 e\u{301}",
            "Beta ordinary prose",
            "Gamma ordinary prose",
            "Delta ordinary prose",
            "Epsilon ordinary prose",
            "Zeta ordinary prose",
            "Eta ordinary prose",
            "Theta ordinary prose",
            "Iota ordinary prose",
            "Kappa ordinary prose",
        ];
        let mut previous = None;
        for (start, end) in [(0, 6), (0, 8), (2, 10)] {
            term.reanchor_canvas(previous.as_ref()).unwrap();
            let mut canvas = Canvas::new(40, end - start + 4);
            for (row, text) in body[start..end].iter().enumerate() {
                canvas
                    .subview_mut(0, 0, 0, 0, 40, end - start + 4)
                    .set_text(
                        0,
                        row as isize,
                        text,
                        CanvasTextStyle {
                            color: Some(Color::Green),
                            underline: true,
                            ..CanvasTextStyle::default()
                        },
                    );
            }
            for (offset, text) in ["StatusKeep", "UpperSeparator", "DraftKept", "FooterKeep"]
                .iter()
                .enumerate()
            {
                canvas
                    .subview_mut(0, 0, 0, 0, 40, end - start + 4)
                    .set_text(
                        0,
                        (end - start + offset) as isize,
                        text,
                        CanvasTextStyle::default(),
                    );
            }
            term.write_canvas(previous.as_ref(), &canvas).unwrap();
            term.park_canvas().unwrap();
            let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
            if end == 8 {
                assert!(
                    frame.contains("\x1b[2L"),
                    "growing prose should reuse its footer"
                );
            }
            if start == 2 {
                assert!(
                    frame.contains("\x1b[2M"),
                    "rolling prose should reuse retained rows"
                );
            }
            vt.feed_str(&frame);
            for (row, text) in body[start..end].iter().enumerate() {
                let line = vt.line(row + 2);
                assert_eq!(line.text().trim_end(), *text);
                assert!(line.cells()[0].pen().is_underline());
                assert!(line.cells()[0].pen().foreground().is_some());
            }
            let contents = vt.text().join("\n");
            for marker in [
                "CallerHistory",
                "StatusKeep",
                "UpperSeparator",
                "DraftKept",
                "FooterKeep",
            ] {
                assert_eq!(contents.matches(marker).count(), 1, "{contents}");
            }
            previous = Some(canvas);
        }
    }

    #[test]
    fn history_blank_anchor_does_not_survive_external_ownership() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (80, 20));
        let mut vt = avt::Vt::new(80, 20);
        vt.feed_str("CallerHistory\r\n\r\n");
        let canvas = element! {
            Text(content: "StatusMarker\nInputMarker")
        }
        .render(Some(80));
        term.history_blank_anchor = true;
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());

        // Align the fake writer with suspend's OS sample before the handoff;
        // this scenario exercises ownership, not a concurrent OS resize.
        term.refresh_size();
        term.prev_size_on_write = term.size;
        term.suspend().unwrap();
        term.dest.write_all(b"ExternalOwner").unwrap();
        term.resume().unwrap();
        term.size = Some((80, 20));
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());

        vt.resize(80, 10);
        term.size = Some((80, 10));
        term.resize_cursor = Some((vt.cursor().col as u16, vt.cursor().row as u16));
        assert!(term.reanchor_canvas(Some(&canvas)).unwrap());
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());
        let contents = (0..10)
            .map(|row| vt.line(row).text())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(contents.matches("CallerHistory").count(), 1, "{contents}");
        assert_eq!(contents.matches("ExternalOwner").count(), 1, "{contents}");
        assert_eq!(contents.matches("StatusMarker").count(), 1, "{contents}");
    }

    #[test]
    fn test_inline_frame_restores_diff_origin_and_output_clear() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (40, 10));
        let mut vt = avt::Vt::new(40, 10);
        vt.feed_str("HistorySentinel\r\n");
        let mut previous = None;
        for label in ["OldFooter", "NewFooter"] {
            assert!(!term.reanchor_canvas(None).unwrap());
            let canvas = element! {
                View(flex_direction: FlexDirection::Column) {
                    Text(content: "StatusMarker")
                    Text(content: label)
                }
            }
            .render(Some(40));
            term.write_canvas(previous.as_ref(), &canvas).unwrap();
            term.park_canvas().unwrap();
            previous = Some(canvas);
            let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
            if label == "NewFooter" {
                assert!(
                    !frame.contains("StatusMarker"),
                    "unchanged rows still use diffing"
                );
            }
            vt.feed_str(&frame);
        }
        assert_eq!(vt.cursor().row, 3, "idle cursor follows the live frame");
        assert!(!term.reanchor_canvas(None).unwrap());
        term.clear_canvas().unwrap();
        write!(term.dest, "CommittedOutput\r\n").unwrap();
        let canvas = element!(Text(content: "ReplacementChrome")).render(Some(40));
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());
        let text = vt.text().join("\n");
        for marker in ["HistorySentinel", "CommittedOutput", "ReplacementChrome"] {
            assert_eq!(text.matches(marker).count(), 1, "{text}");
        }
        assert!(!text.contains("Footer"));
        assert!(!text.contains("StatusMarker"));
    }

    #[test]
    fn frame_writer_defers_canvas_flush_until_explicit_boundary() {
        let (dest, bytes) = new_test_writer();
        let mut writer = FrameWriter::new(Box::new(dest));
        writer.begin();
        Canvas::new(4, 2)
            .write_ansi_without_final_newline(&mut writer)
            .unwrap();
        assert!(
            bytes.lock().unwrap().is_empty(),
            "Canvas must not flush half a frame"
        );
        writer.write_all(b"tail").unwrap();
        writer.flush_segment().unwrap();
        assert!(bytes.lock().unwrap().ends_with(b"tail"));
        writer.write_all(b"next segment").unwrap();
        assert!(!bytes.lock().unwrap().ends_with(b"next segment"));
        writer.finish().unwrap();
        assert!(bytes.lock().unwrap().ends_with(b"next segment"));
    }

    fn frame(content: &str) -> Passthrough<'_> {
        Passthrough {
            stream: Output::Stdout,
            content: content.into(),
            newline: false,
        }
    }

    #[test]
    fn explicit_component_clear_reaches_wire_before_external_output() {
        let (dest, bytes) = new_test_writer();
        let mut external = dest.clone();
        let mut term = Terminal::with_backend(Box::new(new_inline_term(dest, 0)));
        term.synchronized_update(|term| term.present(Canvas::new(10, 2), &[]))
            .unwrap();
        bytes.lock().unwrap().clear();
        term.synchronized_update(|term| {
            term.clear_canvas()?;
            assert!(bytes.lock().unwrap().ends_with(b"\x1b[J"));
            external.write_all(b"ExternalOutput\r\n")?;
            term.present(Canvas::new(10, 1), &[])
        })
        .unwrap();
        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(text.find("\x1b[J").unwrap() < text.find("ExternalOutput").unwrap());
    }

    #[test]
    fn component_clear_between_frames_keeps_history_above_a_parked_frame() {
        let (dest, bytes) = new_test_writer();
        let mut backend = new_inline_term_with_size(dest, 0, (40, 10));
        backend.history_blank_anchor = true;
        let mut term = Terminal::with_backend(Box::new(backend));
        let mut vt = avt::Vt::new(40, 10);
        vt.feed_str("HistoryOne\r\nHistoryTwo\r\n\r\n");
        let canvas =
            element!(Text(content: "StatusMarker\nDraftMarker\nFooterMarker")).render(Some(40));
        term.synchronized_update(|term| term.present(canvas, &[]))
            .unwrap();
        // Between frames, as from a component's render: the cursor is parked
        // above the frame, on the history's blank line.
        term.clear_canvas().unwrap();
        let replacement = element!(Text(content: "Replacement")).render(Some(40));
        term.synchronized_update(|term| term.present(replacement, &[]))
            .unwrap();
        vt.feed_str(&String::from_utf8(bytes.lock().unwrap().clone()).unwrap());
        let text = vt.text().join("\n");
        for marker in ["HistoryOne", "HistoryTwo", "Replacement"] {
            assert_eq!(text.matches(marker).count(), 1, "{text}");
        }
        for marker in ["StatusMarker", "DraftMarker", "FooterMarker"] {
            assert!(!text.contains(marker), "{text}");
        }
    }

    #[test]
    fn complete_same_stream_history_stays_in_the_live_frame_batch() {
        for output in [Output::Stdout, Output::Stderr] {
            let (dest, bytes) = new_test_writer();
            let mut backend = new_inline_term(dest, 0);
            backend.output = output;
            let mut term = Terminal::with_backend(Box::new(backend));
            term.synchronized_update(|term| term.present(Canvas::new(10, 2), &[]))
                .unwrap();
            bytes.lock().unwrap().clear();
            let message = Passthrough {
                stream: output,
                content: "CommittedOutput".into(),
                newline: true,
            };
            term.synchronized_update(|term| {
                term.present(
                    element!(Text(content: "NewFrame")).render(Some(10)),
                    std::slice::from_ref(&message),
                )?;
                assert!(
                    bytes.lock().unwrap().is_empty(),
                    "same-stream output must not expose an erased or partial frame"
                );
                Ok(())
            })
            .unwrap();
            let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
            assert!(text.find("CommittedOutput").unwrap() < text.find("NewFrame").unwrap());
            assert!(text.ends_with("\x1b[?2026l"));
        }
    }

    #[test]
    fn synchronized_frame_returns_final_flush_error() {
        struct FlushFailure;
        impl Write for FlushFailure {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::other("frame flush failed"))
            }
        }
        let (dest, _) = new_test_writer();
        let mut backend = new_inline_term(dest, 0);
        backend.dest = FrameWriter::new(Box::new(FlushFailure));
        let mut term = Terminal::with_backend(Box::new(backend));
        let error = term
            .synchronized_update(|term| term.present(Canvas::new(10, 1), &[]))
            .unwrap_err();
        assert_eq!(error.to_string(), "frame flush failed");
    }

    #[test]
    fn synchronized_frame_closes_on_body_error_and_panic() {
        for panic in [false, true] {
            let (dest, bytes) = new_test_writer();
            let mut term = Terminal::with_backend(Box::new(new_inline_term(dest, 0)));
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                term.synchronized_update(|term| {
                    term.present(Canvas::new(10, 1), &[frame("partial frame")])?;
                    if panic {
                        panic!("injected component panic");
                    }
                    Err(io::Error::other("injected paint error"))
                })
            }));
            if panic {
                assert!(outcome.is_err());
            } else {
                assert_eq!(
                    outcome.unwrap().unwrap_err().to_string(),
                    "injected paint error"
                );
            }
            let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
            assert!(text.starts_with("\x1b[?2026h"), "{text:?}");
            assert!(text.contains("partial frame"), "{text:?}");
            assert!(text.ends_with("\x1b[?2026l"), "{text:?}");
        }
    }

    #[test]
    fn test_handoff_restores_inline_terminal_after_work_panics() {
        let (writer, bytes) = new_test_writer();
        let mut term = Terminal::with_backend(Box::new(new_inline_term(writer, 0)));
        term.synchronized_update(|term| term.present(Canvas::new(10, 2), &[]))
            .unwrap();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = smol::block_on(term.suspend(async { panic!("external operation failed") }));
        }));
        assert!(panic.is_err());
        let bytes = bytes.lock().unwrap();
        let output = String::from_utf8_lossy(&bytes);
        assert!(output.contains("\x1b[?25h"), "handoff must show the cursor");
        assert!(
            output.ends_with("\x1b[?25l\r\n"),
            "resume must start a fresh inline frame: {output:?}"
        );
        assert!(
            !output.contains("\x1b[3J"),
            "handoff must preserve scrollback"
        );
        assert!(
            !output.contains("1049"),
            "inline handoff must not switch screens"
        );
    }

    #[test]
    fn resize_and_history_handoff_keep_the_finished_body_next_to_the_live_frame() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term_with_size(dest, 0, (40, 20));
        let mut vt = avt::Vt::new(40, 20);
        vt.feed_str("CallerHistory\r\n");
        let canvas = element!(Text(content: "StatusMarker\nDraftKept")).render(Some(40));
        assert!(!term.reanchor_canvas(None).unwrap());
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        vt.feed_str(&String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap());

        vt.resize(40, 40);
        term.size = Some((40, 40));
        term.resize_cursor = Some((vt.cursor().col as u16, vt.cursor().row as u16));
        assert!(term.reanchor_canvas(Some(&canvas)).unwrap());
        term.clear_canvas().unwrap();
        term.print_above(&[frame("FinalFirst\r\nFinalSecond\r\n\r\n")])
            .unwrap();
        term.write_canvas(None, &canvas).unwrap();
        term.park_canvas().unwrap();
        let frame = String::from_utf8(std::mem::take(&mut *bytes.lock().unwrap())).unwrap();
        assert!(!frame.contains("\x1b[3J"));
        vt.feed_str(&frame);
        let rows = vt.text();
        let text = rows.join("\n");
        for marker in ["FinalFirst", "FinalSecond", "StatusMarker", "DraftKept"] {
            assert_eq!(text.matches(marker).count(), 1, "{text}");
        }
        let body = rows
            .iter()
            .position(|row| row.contains("FinalSecond"))
            .unwrap();
        let status = rows
            .iter()
            .position(|row| row.contains("StatusMarker"))
            .unwrap();
        assert_eq!(
            status,
            body + 2,
            "output and live frame must remain adjacent"
        );
    }

    fn passthrough(stream: Output, content: &str, newline: bool) -> Passthrough<'_> {
        Passthrough {
            stream,
            content: content.into(),
            newline,
        }
    }

    #[test]
    fn output_keeps_stream_order_within_a_staged_frame() {
        for output in [Output::Stdout, Output::Stderr] {
            let (dest, bytes) = new_test_writer();
            let mut term = new_inline_term(dest.clone(), 0);
            term.alt = Box::new(dest);
            term.output = output;
            term.raw_mode_enabled = true;
            term.begin_frame().unwrap();
            term.print_above(&[
                passthrough(Output::Stdout, "one", false),
                passthrough(Output::Stderr, "two", false),
                passthrough(Output::Stdout, "three", true),
            ])
            .unwrap();
            term.end_frame().unwrap();
            let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
            assert_eq!(text, "\x1b[?2026honetwothree\r\n\x1b[?2026l", "{output:?}");
        }
    }

    #[test]
    fn unfinished_output_continues_on_its_line_in_the_next_batch() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term(dest.clone(), 0);
        term.alt = Box::new(dest);
        term.raw_mode_enabled = true;
        // As recorded after an unfinished line ended at column 7.
        term.passthrough_appended_newline = Some(7);
        term.print_above(&[passthrough(Output::Stderr, "-continued", true)])
            .unwrap();
        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert_eq!(text, "\x1b[1A\x1b[8G-continued\r\n");
        assert_eq!(term.passthrough_appended_newline, None);
    }

    #[test]
    fn missing_cursor_query_still_separates_output_from_the_live_frame() {
        let (dest, bytes) = new_test_writer();
        let mut term = new_inline_term(dest, 0);
        term.raw_mode_enabled = true;
        term.print_above(&[passthrough(Output::Stdout, "partial", false)])
            .unwrap();
        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert_eq!(text, "partial\r\n");
        assert_eq!(term.passthrough_appended_newline, None);
    }
}

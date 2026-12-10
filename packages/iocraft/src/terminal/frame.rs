//! Presentation state for one render loop: the live frame last written and a
//! spare render buffer.
//!
//! This is not a transcript cache. Only the last live frame is retained, so
//! the next one can be diffed against it. Cursor geometry and passthrough
//! bookkeeping belong to the backend.

use crate::{
    backend::{Passthrough, TerminalBackend},
    canvas::Canvas,
};
use std::io;

#[derive(Default)]
pub(super) struct PresentationState {
    previous: Option<Canvas>,
    recycled: Option<Canvas>,
    /// The backend was asked to clear since the last canvas was written.
    cleared: bool,
}

impl PresentationState {
    pub(super) fn take_render_buffer(&mut self) -> Option<Canvas> {
        self.recycled.take()
    }

    pub(super) fn recycle_render_buffer(&mut self, canvas: Canvas) {
        // Keep one buffer no larger than the current live frame. Finishing a
        // large preview must not retain its rows in an idle screen's cache.
        self.recycled = self.previous.as_ref().and_then(|current| {
            (canvas.width() <= current.width() && canvas.height() <= current.height())
                .then_some(canvas)
        });
    }

    pub(super) fn previous(&self) -> Option<&Canvas> {
        self.previous.as_ref()
    }

    pub(super) fn needs_presentation(&self, canvas: &Canvas) -> bool {
        self.previous.as_ref() != Some(canvas)
    }

    #[inline]
    pub(super) fn invalidate(&mut self) {
        self.previous = None;
        self.recycled = None;
    }

    pub(super) fn begin_frame(&mut self, backend: &mut dyn TerminalBackend) -> io::Result<()> {
        if backend.reanchor_canvas(self.previous.as_ref())? {
            self.invalidate();
        }
        Ok(())
    }

    /// Clears the canvas at most once between writes: a backend's inline
    /// cursor bookkeeping assumes its canvas is still on screen.
    pub(super) fn clear(&mut self, backend: &mut dyn TerminalBackend) -> io::Result<()> {
        if !self.cleared {
            backend.clear_canvas()?;
            self.cleared = true;
        }
        self.invalidate();
        Ok(())
    }

    /// Writes passthrough output above the live frame, then the frame itself.
    pub(super) fn present(
        &mut self,
        backend: &mut dyn TerminalBackend,
        messages: &[Passthrough<'_>],
        canvas: Canvas,
    ) -> io::Result<()> {
        if !messages.is_empty() {
            self.clear(backend)?;
            // Output is written best effort: a failed message must not stop
            // the frame that follows it.
            let _ = backend.print_above(messages);
        }
        if self.needs_presentation(&canvas) {
            backend.write_canvas(self.previous.as_ref(), &canvas)?;
            self.cleared = false;
        }
        // Do not acknowledge a failed write by advancing the diff baseline.
        if let Some(previous) = self.previous.replace(canvas) {
            self.recycle_render_buffer(previous);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{element::Output, terminal::TerminalEvent};
    use futures::stream::{self, BoxStream, StreamExt};
    use std::mem;

    #[derive(Default)]
    struct Backend {
        clears: usize,
        paints: Vec<bool>,
        printed: Vec<String>,
        invalidate: bool,
        fail_paint: bool,
    }

    impl TerminalBackend for Backend {
        fn reanchor_canvas(&mut self, _previous: Option<&Canvas>) -> io::Result<bool> {
            Ok(mem::take(&mut self.invalidate))
        }
        fn clear_canvas(&mut self) -> io::Result<()> {
            self.clears += 1;
            Ok(())
        }
        fn write_canvas(&mut self, previous: Option<&Canvas>, _canvas: &Canvas) -> io::Result<()> {
            if self.fail_paint {
                return Err(io::Error::other("injected paint failure"));
            }
            self.paints.push(previous.is_some());
            Ok(())
        }
        fn print_above(&mut self, messages: &[Passthrough<'_>]) -> io::Result<()> {
            self.printed
                .extend(messages.iter().map(|message| message.content.to_string()));
            Err(io::Error::other("injected output failure"))
        }
        fn event_stream(&mut self) -> io::Result<BoxStream<'static, io::Result<TerminalEvent>>> {
            Ok(stream::pending().boxed())
        }
    }

    fn message(content: &str) -> Passthrough<'static> {
        Passthrough {
            stream: Output::Stdout,
            content: content.to_string().into(),
            newline: true,
        }
    }

    #[test]
    fn one_owner_invalidates_clear_and_resize_and_preserves_unchanged_frames() {
        let mut state = PresentationState::default();
        let mut backend = Backend::default();
        for _ in 0..2 {
            state.present(&mut backend, &[], Canvas::new(8, 1)).unwrap();
        }
        assert_eq!(backend.paints, [false], "unchanged frames do not paint");
        assert!(state.recycled.is_some());
        state.clear(&mut backend).unwrap();
        assert!(
            state.take_render_buffer().is_none(),
            "clear releases spare rows"
        );
        state.clear(&mut backend).unwrap();
        assert_eq!(backend.clears, 1, "a second clear has nothing to erase");
        state.present(&mut backend, &[], Canvas::new(8, 1)).unwrap();
        backend.invalidate = true;
        state.begin_frame(&mut backend).unwrap();
        state.present(&mut backend, &[], Canvas::new(8, 1)).unwrap();
        state.present(&mut backend, &[], Canvas::new(8, 2)).unwrap();
        assert_eq!(backend.paints, [false, false, false, true]);
    }

    #[test]
    fn output_shares_one_clear_and_a_failed_message_does_not_stop_the_frame() {
        let mut state = PresentationState::default();
        let mut backend = Backend::default();
        state.present(&mut backend, &[], Canvas::new(8, 1)).unwrap();
        state
            .present(
                &mut backend,
                &[message("one"), message("two")],
                Canvas::new(8, 1),
            )
            .unwrap();
        assert_eq!(backend.printed, ["one", "two"]);
        assert_eq!(backend.clears, 1);
        assert_eq!(
            backend.paints,
            [false, false],
            "output invalidates the diff baseline"
        );
    }

    #[test]
    fn failed_paint_does_not_advance_the_frame() {
        let mut state = PresentationState::default();
        let mut backend = Backend {
            fail_paint: true,
            ..Default::default()
        };
        assert!(state.present(&mut backend, &[], Canvas::new(8, 1)).is_err());
        assert!(state.previous.is_none());
        assert!(backend.paints.is_empty());
    }

    #[test]
    fn failed_repaint_retains_the_last_successful_baseline() {
        let mut state = PresentationState::default();
        let mut backend = Backend::default();
        state.present(&mut backend, &[], Canvas::new(8, 1)).unwrap();
        backend.fail_paint = true;
        assert!(state.present(&mut backend, &[], Canvas::new(8, 2)).is_err());
        assert_eq!(state.previous.as_ref().unwrap().height(), 1);
    }
}

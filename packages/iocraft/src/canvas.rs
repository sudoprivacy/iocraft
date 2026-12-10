use crate::color::{color_output_disabled, csi, sgr, SgrColor};
use crate::style::{Color, Weight};
use crate::width::{grapheme_columns, str_columns};
use std::{
    env,
    fmt::{self, Display},
    io::{self, Write},
    ops::{Deref, Range},
    sync::{Arc, Once, OnceLock},
};
use taffy::{Point, Rect};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq)]
struct Character {
    value: Arc<str>,
    style: Arc<CanvasTextStyle>,
}

static mut HANDLES_VS16_INCORRECTLY: bool = false;
static INIT_HANDLES_VS16_INCORRECTLY: Once = Once::new();

// Some terminals incorrectly only advance the cursor one space for emoji with VS16, so we need to
// add whitespace to compensate.
//
// https://www.jeffquast.com/post/ucs-detect-test-results/
// https://darrenburns.net/posts/emoji-in-the-terminal/
//
// Windows and iTerm2 seem to do the right thing. We add exceptions below for the ones that don't.
// Hopefully one day we'll be able to remove this hack.
pub(crate) fn handles_vs16_incorrectly() -> bool {
    unsafe {
        INIT_HANDLES_VS16_INCORRECTLY.call_once(|| {
            HANDLES_VS16_INCORRECTLY = env::var("TERM_PROGRAM")
                .map(|s| s == "Apple_Terminal")
                .unwrap_or(false)
                || env::var("GNOME_TERMINAL_SCREEN").is_ok_and(|v| !v.is_empty())
        });
        HANDLES_VS16_INCORRECTLY
    }
}

// Share bounded ASCII glyphs and keep each cell's ownership pointer compact.
// Multibyte glyphs retain their original UTF-8 bytes in owned shared storage.
static ASCII_CELLS: OnceLock<[Arc<str>; 128]> = OnceLock::new();

impl Character {
    fn new(value: &str, style: Arc<CanvasTextStyle>) -> Self {
        let value = if let [byte] = value.as_bytes() {
            // A valid single-byte UTF-8 string is always ASCII.
            let cells = ASCII_CELLS.get_or_init(|| {
                std::array::from_fn(|index| {
                    let byte = u8::try_from(index).expect("ASCII indices fit in u8");
                    Arc::from(char::from(byte).to_string())
                })
            });
            Arc::clone(&cells[usize::from(*byte)])
        } else {
            Arc::from(value)
        };
        Self { value, style }
    }

    /// Columns the glyph covers, as the terminal draws it (`crate::width`). A
    /// zero-width group still takes one cell, written over a blank base.
    fn width(&self) -> usize {
        str_columns(&self.value)
    }

    fn required_padding(&self, width: usize, compatibility: impl FnOnce() -> bool) -> usize {
        if width > 1 && self.value.contains('\u{fe0f}') && compatibility() {
            width - 1
        } else {
            0
        }
    }
}

/// Describes the style of text to be rendered via a [`Canvas`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CanvasTextStyle {
    /// The color of the text.
    pub color: Option<Color>,

    /// The weight of the text.
    pub weight: Weight,

    /// Whether the text is dim, independently of its weight. `Weight::Light`
    /// also enables dim text for backwards compatibility.
    pub dim: bool,

    /// Whether the text has a strikethrough decoration.
    pub strikethrough: bool,

    /// Whether the text is underlined.
    pub underline: bool,

    /// Whether the text is italicized.
    pub italic: bool,

    /// Whether the foreground and background colors should be inverted.
    pub invert: bool,
}

impl CanvasTextStyle {
    fn is_dim(self) -> bool {
        self.dim || self.weight == Weight::Light
    }
}

/// Where a row's tail of cells holding only one background colour begins, and
/// that colour, when the tail reaches the canvas edge and that edge is the
/// terminal's (`Canvas::at_terminal_edge`). Such a tail is
/// painted with EL rather than written as spaces: written spaces are text to a
/// terminal and wrap when it narrows, while erased cells keep the colour and
/// never wrap. Writing and reflow prediction both follow this rule.
fn erased_tail(row: &[CanvasCell], canvas: &Canvas) -> Option<(usize, Color)> {
    if !canvas.at_terminal_edge || row.len() != canvas.width {
        return None;
    }
    let color = row.last()?.background_color?;
    let start = row
        .iter()
        .rposition(|cell| {
            cell.character.is_some()
                || cell.hyperlink.is_some()
                || cell.background_color != Some(color)
        })
        .map_or(0, |index| index + 1);
    Some((start, color))
}

/// A single cell on a [`Canvas`], containing optional text and background color.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasCell {
    /// The background color of this cell, if set.
    pub background_color: Option<Color>,
    /// The OSC 8 hyperlink target for this cell, if set.
    pub hyperlink: Option<Arc<str>>,
    character: Option<Character>,
}

impl CanvasCell {
    /// Returns the text content of this cell, or `None` if empty.
    pub fn text(&self) -> Option<&str> {
        self.character.as_ref().map(|ch| ch.value.as_ref())
    }

    /// Returns the text style of this cell, or `None` if the cell is empty.
    pub fn text_style(&self) -> Option<&CanvasTextStyle> {
        self.character.as_ref().map(|ch| ch.style.as_ref())
    }

    /// Returns `true` if the cell has no content and no background color.
    pub fn is_empty(&self) -> bool {
        self.background_color.is_none() && self.character.is_none()
    }
}

/// `Canvas` is the medium that output is drawn to before being rendered to the terminal or other
/// destinations.
///
/// Typical use of the library doesn't require direct interaction with this struct. It is primarily useful for two cases:
///
/// - When implementing low-level components, you'll need to utilize the `Canvas` drawing methods.
/// - When implementing unit tests for components, you may want to render to a `Canvas` for inspection.
#[derive(Clone)]
pub struct Canvas {
    width: usize,
    cells: Vec<CanvasRow>,
    empty_row: Arc<Vec<CanvasCell>>,
    /// The right edge is the terminal's own edge (a live frame exactly as
    /// wide as the terminal), so a shaded tail may be erased in its
    /// background rather than written; see [`erased_tail`]. Elsewhere the
    /// terminal may be wider, and EL would paint past the canvas.
    at_terminal_edge: bool,
}

#[derive(Clone)]
struct CanvasRow {
    cells: Arc<Vec<CanvasCell>>,
    pristine: bool,
}

impl CanvasRow {
    #[inline]
    fn writable(&mut self) -> &mut Vec<CanvasCell> {
        self.pristine = false;
        Arc::make_mut(&mut self.cells)
    }
}

impl Deref for CanvasRow {
    type Target = Vec<CanvasCell>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.cells
    }
}

impl PartialEq for CanvasRow {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cells, &other.cells) || self.cells == other.cells
    }
}

impl PartialEq for Canvas {
    fn eq(&self, other: &Self) -> bool {
        // The edge flag changes how an identical row is written.
        self.width == other.width
            && self.at_terminal_edge == other.at_terminal_edge
            && self.cells == other.cells
    }
}

pub(crate) struct CanvasRows {
    width: usize,
    rows: Vec<CanvasRow>,
}

const MAX_CACHED_CELLS: usize = 16 * 1024;

impl Canvas {
    /// Constructs a new canvas with the given dimensions.
    pub fn new(width: usize, height: usize) -> Self {
        let mut canvas = Self {
            width,
            cells: Vec::new(),
            empty_row: Arc::new(Vec::new()),
            at_terminal_edge: false,
        };
        canvas.clear_and_resize(width, height);
        canvas
    }

    pub(crate) fn set_at_terminal_edge(&mut self, at_terminal_edge: bool) {
        self.at_terminal_edge = at_terminal_edge;
    }

    pub(crate) fn clear_and_resize(&mut self, width: usize, height: usize) {
        let is_narrower = width < self.width;
        self.width = width;
        if self.empty_row.len() != width {
            self.empty_row = Arc::new(vec![CanvasCell::default(); width]);
        }
        self.cells.resize_with(height, || CanvasRow {
            cells: Arc::clone(&self.empty_row),
            pristine: true,
        });
        for row in &mut self.cells {
            // Reuse uniquely owned allocations; retained painted rows stay
            // immutable while the next frame starts with shared blank rows.
            if let Some(cells) = Arc::get_mut(&mut row.cells) {
                cells.clear();
                if is_narrower {
                    cells.shrink_to(width);
                }
                cells.resize_with(width, CanvasCell::default);
            } else if !Arc::ptr_eq(&row.cells, &self.empty_row) {
                row.cells = Arc::clone(&self.empty_row);
            }
            row.pristine = true;
        }
    }

    /// Returns the width of the canvas.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Returns the height of the canvas.
    pub fn height(&self) -> usize {
        self.cells.len()
    }

    /// Returns a reference to the cell at the given position, or `None` if
    /// out of bounds.
    pub fn cell(&self, x: usize, y: usize) -> Option<&CanvasCell> {
        self.cells.get(y).and_then(|row| row.get(x))
    }

    /// Extracts plain text from a rectangular region of the canvas.
    ///
    /// Each row within the region produces one line in the result, separated
    /// by newlines. Trailing whitespace on each line is trimmed. Out-of-bounds
    /// coordinates are clamped silently.
    /// A character that crosses a horizontal edge is not included.
    pub fn get_text(&self, x: usize, y: usize, w: usize, h: usize) -> String {
        let mut lines = Vec::with_capacity(h);
        for offset in 0..h {
            let Some(row) = y.checked_add(offset).and_then(|row| self.cells.get(row)) else {
                lines.push(String::new());
                continue;
            };
            let start = x.min(row.len());
            let end = x.saturating_add(w).min(row.len());
            let slice = &row[start..end];
            let last_non_empty = slice.iter().rposition(|cell| cell.character.is_some());
            let trim_end = match last_non_empty {
                Some(i) => i + 1,
                None => {
                    lines.push(String::new());
                    continue;
                }
            };
            let mut s = String::with_capacity(trim_end);
            let mut col = 0;
            while col < trim_end {
                match slice[col].character.as_ref() {
                    Some(ch) => {
                        let width = ch.width().max(1);
                        if width > slice.len() - col {
                            break;
                        }
                        s.push_str(&ch.value);
                        col += width;
                    }
                    None => {
                        s.push(' ');
                        col += 1;
                    }
                }
            }
            s.truncate(s.trim_end().len());
            lines.push(s);
        }
        lines.join(
            "
",
        )
    }

    // Wide characters are only stored in their first cell, so when a cell is overwritten or
    // cleared, any earlier character extending into it must be removed as well.
    fn clear_overlapping_character(row: &mut [CanvasCell], x: usize) {
        if let Some(prev) = row[..x].iter().rposition(|cell| cell.character.is_some()) {
            let end = (prev + row[prev].character.as_ref().unwrap().width()).min(row.len());
            if end > x {
                row[prev].character = None;
                for cell in &mut row[prev..end] {
                    cell.hyperlink = None;
                }
            }
        }
    }

    fn clear_partial_glyphs(row: &mut [CanvasCell], start: usize, end: usize) {
        Self::clear_overlapping_character(row, start);
        if end < row.len() {
            Self::clear_overlapping_character(&mut row[start..], end - start);
        }
    }

    fn clear_text(&mut self, x: usize, y: usize, w: usize, h: usize) {
        for y in y..y + h {
            if let Some(row) = self.cells.get_mut(y) {
                let end = (x + w).min(row.len());
                if x >= end {
                    continue;
                }
                let row = row.writable();
                Self::clear_partial_glyphs(row, x, end);
                for cell in &mut row[x..end] {
                    cell.character = None;
                    cell.hyperlink = None;
                }
            }
        }
    }

    fn set_background_color(&mut self, x: usize, y: usize, w: usize, h: usize, color: Color) {
        for y in y..y + h {
            if let Some(row) = self.cells.get_mut(y).map(CanvasRow::writable) {
                for x in x..x + w {
                    if x < row.len() {
                        row[x].background_color = Some(color);
                    }
                }
            }
        }
    }

    fn set_hyperlink(&mut self, x: usize, y: usize, w: usize, h: usize, url: Option<Arc<str>>) {
        for y in y..y + h {
            if let Some(row) = self.cells.get_mut(y).map(CanvasRow::writable) {
                for x in x..x + w {
                    if x < row.len() {
                        row[x].hyperlink = url.clone();
                    }
                }
            }
        }
    }

    fn set_text_row(
        &mut self,
        mut x: isize,
        y: usize,
        text: &str,
        style: CanvasTextStyle,
        clip: std::ops::Range<isize>,
        hyperlink: Option<&Arc<str>>,
    ) {
        if x >= clip.end {
            return;
        }
        let row = self.cells[y].writable();
        let style = Arc::new(style);
        let mut paint_character = |value: &str, width: usize| {
            if x >= clip.end {
                return false;
            }
            let width = width.max(1) as isize;
            if x >= clip.start && x + width <= clip.end {
                let start = x as usize;
                let end = start + width as usize;
                Self::clear_partial_glyphs(row, start, end);
                row[start].hyperlink = hyperlink.cloned();
                for cell in &mut row[start + 1..end] {
                    cell.character = None;
                    cell.hyperlink = hyperlink.cloned();
                }
                row[start].character = Some(Character::new(value, Arc::clone(&style)));
            }
            x += width;
            true
        };

        // Each character is a grapheme cluster as wide as the terminal draws
        // it (`crate::width`). A zero-width cluster joins the one before it.
        let mut graphemes = text.grapheme_indices(true);
        if let Some((mut start, first)) = graphemes.next() {
            let mut width = grapheme_columns(first);
            for (index, grapheme) in graphemes {
                let next_width = grapheme_columns(grapheme);
                if next_width > 0 {
                    if !paint_character(&text[start..index], width) {
                        return;
                    }
                    start = index;
                    width = next_width;
                }
            }
            paint_character(&text[start..], width);
        }
    }

    /// Gets a subview of the canvas for writing.
    pub fn subview_mut(
        &mut self,
        x: isize,
        y: isize,
        clip_x: isize,
        clip_y: isize,
        clip_width: usize,
        clip_height: usize,
    ) -> CanvasSubviewMut<'_> {
        self.subview_mut_with_clip(
            Point {
                x: x as i64,
                y: y as i64,
            },
            Rect {
                left: clip_x as i64,
                right: i64::try_from(clip_x as i128 + clip_width as i128).unwrap_or(i64::MAX),
                top: clip_y as i64,
                bottom: i64::try_from(clip_y as i128 + clip_height as i128).unwrap_or(i64::MAX),
            },
        )
    }

    pub(crate) fn subview_mut_with_clip(
        &mut self,
        origin: Point<i64>,
        clip: Rect<i64>,
    ) -> CanvasSubviewMut<'_> {
        CanvasSubviewMut {
            origin,
            clip,
            canvas: self,
        }
    }

    fn row(&self, y: usize) -> Option<&[CanvasCell]> {
        let row = self.cells.get(y)?;
        let last_non_empty = row.iter().rposition(|cell| !cell.is_empty());
        Some(&row[..last_non_empty.map_or(0, |i| i + 1)])
    }

    // Used by built-in backends to locate a canvas the terminal reflowed. A
    // build may select no built-in backend.
    #[allow(dead_code)]
    pub(crate) fn reflowed_height(&self, columns: usize) -> usize {
        self.reflowed_prefix_height(columns, self.height())
    }

    #[allow(dead_code)]
    pub(crate) fn reflowed_prefix_height(&self, columns: usize, height: usize) -> usize {
        let columns = columns.max(1);
        (0..height.min(self.height()))
            .map(|y| {
                let row = self.row(y).unwrap_or(&[]);
                let end = erased_tail(row, self).map_or(row.len(), |(start, _)| start);
                let (mut source, mut column, mut rows) = (0, 0, 1);
                while source < end {
                    let width = row[source]
                        .character
                        .as_ref()
                        .map_or(1, |c| c.width().max(1));
                    if column > 0 && column + width > columns {
                        rows += 1;
                        column = 0;
                    }
                    column += width;
                    source += width;
                }
                rows
            })
            .sum()
    }

    // Available to built-in backends for frame diffing. A build may select no
    // built-in backend, in which case this crate-private helper is unused.
    #[allow(dead_code)]
    pub(crate) fn row_eq(&self, other: &Self, y: usize) -> bool {
        self.row_eq_at(other, y, y)
    }

    #[inline]
    pub(crate) fn row_eq_at(&self, other: &Self, row: usize, other_row: usize) -> bool {
        self.width == other.width
            && (self
                .cells
                .get(row)
                .zip(other.cells.get(other_row))
                .is_some_and(|(a, b)| Arc::ptr_eq(&a.cells, &b.cells))
                || self.row(row) == other.row(other_row))
    }

    fn write_hyperlink<W: Write>(w: &mut W, url: &str) -> io::Result<()> {
        w.write_all(b"\x1b]8;;")?;
        let mut start = 0;
        for (index, character) in url.char_indices() {
            if character.is_control() {
                w.write_all(&url.as_bytes()[start..index])?;
                let mut bytes = [0; 4];
                for byte in character.encode_utf8(&mut bytes).as_bytes() {
                    write!(w, "%{byte:02X}")?;
                }
                start = index + character.len_utf8();
            }
        }
        w.write_all(&url.as_bytes()[start..])?;
        w.write_all(b"\x1b\\")
    }

    /// Writes a single row.
    ///
    /// In ANSI mode the caller must ensure that SGR state is reset (e.g. via
    /// `CSI 0 m`) before invoking this method; the function does not emit a
    /// leading reset of its own. It always leaves SGR state reset on return,
    /// so consecutive calls (or any subsequent writer use) start from a clean
    /// state.
    fn write_row_impl<W: Write>(
        &self,
        y: usize,
        mut w: W,
        ansi: bool,
        color: bool,
    ) -> io::Result<()> {
        let row = self.row(y).unwrap_or(&[]);
        self.write_row_range(y, 0..row.len(), &mut w, ansi, color, true)
    }

    /// Paint a range with independent SGR/link state. A partial range must not
    /// erase the unchanged suffix; a default-only tail can still use EL.
    fn write_row_range<W: Write>(
        &self,
        y: usize,
        range: Range<usize>,
        mut w: W,
        ansi: bool,
        color: bool,
        clear_tail: bool,
    ) -> io::Result<()> {
        let row = self.cells.get(y).map(|row| row.as_slice()).unwrap_or(&[]);

        let mut background_color = None;
        let mut hyperlink: Option<Arc<str>> = None;
        let mut text_style = CanvasTextStyle::default();
        let mut col = range.start;
        let mut did_clear_line = false;
        let erased = (ansi && clear_tail)
            .then(|| erased_tail(&row[..range.end], self))
            .flatten();
        while col < range.end {
            if let Some((_, tail_color)) = erased.filter(|&(start, _)| col >= start) {
                if hyperlink.is_some() {
                    write!(w, "\x1b]8;;\x1b\\")?;
                    hyperlink = None;
                }
                write!(w, csi!("0m"))?;
                if color {
                    write!(w, csi!("{}m"), SgrColor::Background(tail_color))?;
                    background_color = Some(tail_color);
                } else {
                    background_color = None;
                }
                write!(w, csi!("K"))?;
                did_clear_line = true;
                break;
            }
            let cell = &row[col];
            let character_width = cell.character.as_ref().map_or(1, Character::width);

            if ansi {
                let mut needs_reset = false;
                if let Some(c) = &cell.character {
                    // SGR bold and dim are independent. Enabling one does not
                    // turn the other off, so reset when either is removed.
                    if (text_style.weight == Weight::Bold && c.style.weight != Weight::Bold)
                        || (text_style.is_dim() && !c.style.is_dim())
                    {
                        needs_reset = true;
                    }
                    if !c.style.strikethrough && text_style.strikethrough {
                        needs_reset = true;
                    }
                    if !c.style.underline && text_style.underline {
                        needs_reset = true;
                    }
                    if !c.style.italic && text_style.italic {
                        needs_reset = true;
                    }
                    if !c.style.invert && text_style.invert {
                        needs_reset = true;
                    }
                } else if text_style.underline || text_style.invert || text_style.strikethrough {
                    needs_reset = true;
                }
                if needs_reset {
                    write!(w, csi!("0m"))?;
                    background_color = None;
                    text_style = CanvasTextStyle::default();
                }

                if let Some(c) = &cell.character {
                    if color && c.style.color != text_style.color {
                        write!(
                            w,
                            csi!("{}m"),
                            SgrColor::Foreground(c.style.color.unwrap_or(Color::Reset))
                        )?;
                    }

                    if c.style.weight == Weight::Bold && text_style.weight != Weight::Bold {
                        write!(w, csi!("{}m"), sgr::BOLD)?;
                    }

                    if c.style.is_dim() && !text_style.is_dim() {
                        write!(w, csi!("{}m"), sgr::DIM)?;
                    }

                    if c.style.strikethrough && !text_style.strikethrough {
                        write!(w, csi!("{}m"), sgr::CROSSED_OUT)?;
                    }

                    if c.style.underline && !text_style.underline {
                        write!(w, csi!("{}m"), sgr::UNDERLINED)?;
                    }

                    if c.style.italic && !text_style.italic {
                        write!(w, csi!("{}m"), sgr::ITALIC)?;
                    }

                    if c.style.invert && !text_style.invert {
                        write!(w, csi!("{}m"), sgr::REVERSE)?;
                    }

                    text_style = *c.style;
                }
            }

            col += character_width.max(1);

            if ansi && clear_tail && col >= self.width {
                if hyperlink.is_some() {
                    write!(w, "\x1b]8;;\x1b\\")?; // close any open OSC 8 link
                    hyperlink = None;
                }
                if background_color.is_some() {
                    write!(w, csi!("{}m"), SgrColor::Background(Color::Reset))?;
                    background_color = None;
                }

                write!(w, csi!("K"))?;
                did_clear_line = true;
            }

            if color && cell.background_color != background_color {
                write!(
                    w,
                    csi!("{}m"),
                    SgrColor::Background(cell.background_color.unwrap_or(Color::Reset))
                )?;
                background_color = cell.background_color;
            }

            if ansi && cell.hyperlink != hyperlink {
                // OSC 8: close the previous link, then open the new one (if any).
                match &cell.hyperlink {
                    Some(url) => Self::write_hyperlink(&mut w, url)?,
                    None => write!(w, "\x1b]8;;\x1b\\")?,
                }
                hyperlink = cell.hyperlink.clone();
            }

            if let Some(c) = &cell.character {
                if character_width == 0 {
                    w.write_all(b" ")?;
                }
                w.write_all(c.value.as_bytes())?;
                for _ in 0..c.required_padding(character_width, handles_vs16_incorrectly) {
                    w.write_all(b" ")?;
                }
            } else {
                w.write_all(b" ")?;
            }
        }
        if ansi {
            if hyperlink.is_some() {
                write!(w, "\x1b]8;;\x1b\\")?; // close any open OSC 8 link
            }
            if background_color.is_some() {
                write!(w, csi!("{}m"), SgrColor::Background(Color::Reset))?;
            }
            if clear_tail && !did_clear_line {
                write!(w, csi!("K"))?;
            }
            write!(w, csi!("0m"))?;
        }
        Ok(())
    }

    /// Writes a single row's ANSI representation without a trailing newline.
    ///
    /// The caller must ensure SGR state is reset before this is called (the
    /// terminal's default state qualifies). The function leaves SGR state
    /// reset on return, so a sequence of calls — separated only by cursor
    /// movement — will each start from a clean state.
    #[allow(dead_code)]
    pub(crate) fn write_ansi_row_without_newline<W: Write>(
        &self,
        y: usize,
        w: W,
    ) -> io::Result<()> {
        self.write_row_impl(y, w, true, !color_output_disabled())
    }

    /// Update only changed cells when both canvases own the same row geometry.
    /// Glyph boundaries include the old glyph too, so replacing/removing a wide
    /// character never leaves its other cell behind or starts inside it.
    #[allow(dead_code)]
    pub(crate) fn write_ansi_row_diff<W: Write>(
        &self,
        previous: &Self,
        y: usize,
        mut w: W,
    ) -> io::Result<()> {
        if self.width != previous.width || previous.cells.get(y).is_none() {
            return self.write_ansi_row_without_newline(y, w);
        }
        let Some(current) = self.cells.get(y) else {
            return Ok(());
        };
        let old = &previous.cells[y];
        let Some(start) = current.iter().zip(old.iter()).position(|(a, b)| a != b) else {
            return Ok(());
        };
        let end = current
            .iter()
            .zip(old.iter())
            .rposition(|(a, b)| a != b)
            .expect("changed cell")
            + 1;
        let mut range = start..end;
        loop {
            let before = range.clone();
            for row in [old, current] {
                let mut column = 0;
                while column < range.end {
                    let width = row[column]
                        .character
                        .as_ref()
                        .map_or(1, |c| c.width().max(1));
                    if column < range.start && range.start < column + width {
                        range.start = column;
                    }
                    if column < range.end && range.end < column + width {
                        range.end = (column + width).min(self.width);
                    }
                    column += width;
                }
            }
            if before == range {
                break;
            }
        }
        if range.start > 0 {
            let column = u16::try_from(range.start).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "canvas column exceeds terminal geometry",
                )
            })?;
            // CHA is 1-based.
            write!(w, csi!("{}G"), u32::from(column) + 1)?;
        }
        let content_end = self.row(y).map_or(0, <[CanvasCell]>::len);
        let clear_tail = range.end >= content_end;
        if clear_tail {
            range.end = content_end.max(range.start);
        }
        self.write_row_range(y, range, w, true, !color_output_disabled(), clear_tail)
    }

    fn write_impl<W: Write>(
        &self,
        mut w: W,
        ansi: bool,
        omit_final_newline: bool,
    ) -> io::Result<()> {
        if ansi {
            // Seed clean SGR state for the first row. Subsequent rows rely on
            // the trailing reset of the previous row.
            write!(w, csi!("0m"))?;
        }
        let color = ansi && !color_output_disabled();
        for y in 0..self.cells.len() {
            self.write_row_impl(y, &mut w, ansi, color)?;
            let is_final_line = y == self.cells.len() - 1;
            if !omit_final_newline || !is_final_line {
                if ansi {
                    // add a carriage return in case we're in raw mode
                    w.write_all(b"\r\n")?;
                } else {
                    w.write_all(b"\n")?;
                }
            }
        }
        w.flush()?;
        Ok(())
    }

    /// Writes the canvas to the given writer with ANSI escape codes.
    pub fn write_ansi<W: Write>(&self, w: W) -> io::Result<()> {
        self.write_impl(w, true, false)
    }

    #[allow(dead_code)]
    pub(crate) fn write_ansi_without_final_newline<W: Write>(&self, w: W) -> io::Result<()> {
        self.write_impl(w, true, true)
    }

    /// Writes the canvas to the given writer as unstyled text, without ANSI escape codes.
    pub fn write<W: Write>(&self, w: W) -> io::Result<()> {
        self.write_impl(w, false, false)
    }
}

impl Display for Canvas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = Vec::with_capacity(self.width * self.cells.len());
        self.write(&mut buf).unwrap();
        f.write_str(&String::from_utf8_lossy(&buf))?;
        Ok(())
    }
}

/// Represents a writeable region of a [`Canvas`]. All coordinates provided to functions of this
/// type are relative to the region's top-left corner.
pub struct CanvasSubviewMut<'a> {
    origin: Point<i64>,
    clip: Rect<i64>,
    canvas: &'a mut Canvas,
}

impl CanvasSubviewMut<'_> {
    // Widen before adding: a valid clipped region need not fit in isize.
    fn clipped_rect(&self, x: isize, y: isize, w: usize, h: usize) -> (usize, usize, usize, usize) {
        let left = i128::from(self.origin.x) + x as i128;
        let top = i128::from(self.origin.y) + y as i128;
        let width = self.canvas.width() as i128;
        let height = self.canvas.height() as i128;
        let start_x = left.max(i128::from(self.clip.left)).clamp(0, width);
        let start_y = top.max(i128::from(self.clip.top)).clamp(0, height);
        let end_x = (left + w as i128)
            .min(i128::from(self.clip.right))
            .clamp(start_x, width);
        let end_y = (top + h as i128)
            .min(i128::from(self.clip.bottom))
            .clamp(start_y, height);
        (
            start_x as usize,
            start_y as usize,
            (end_x - start_x) as usize,
            (end_y - start_y) as usize,
        )
    }

    /// The canvas rows this subview may replace wholesale: it starts at the
    /// left edge, covers the full width, and its clip does not cut its top.
    #[inline]
    fn cache_region(&self) -> Option<Range<usize>> {
        let start = usize::try_from(self.origin.y).ok()?;
        let end = usize::try_from(self.clip.bottom.max(0))
            .unwrap_or(usize::MAX)
            .min(self.canvas.height());
        let canvas_width = i64::try_from(self.canvas.width).ok()?;
        if self.origin.x != 0
            || self.clip.left != 0
            || self.clip.top > self.origin.y
            || self.clip.right < canvas_width
            || self.canvas.width == 0
            || start >= end
            || self.canvas.width.saturating_mul(end - start) > MAX_CACHED_CELLS
        {
            return None;
        }
        Some(start..end)
    }

    #[inline]
    pub(crate) fn has_pristine_rows(&self) -> bool {
        self.cache_region()
            .is_some_and(|range| self.canvas.cells[range].iter().all(|row| row.pristine))
    }

    pub(crate) fn capture_rows(&self) -> Option<CanvasRows> {
        let range = self.cache_region()?;
        Some(CanvasRows {
            width: self.canvas.width,
            rows: self.canvas.cells[range].to_vec(),
        })
    }

    /// Reuse a full-width painting only over untouched cells. Colored parent
    /// fills, overlapping siblings and partial clips use normal composition.
    pub(crate) fn restore_rows(&mut self, rows: &CanvasRows) -> bool {
        let Some(range) = self.cache_region() else {
            return false;
        };
        if rows.width != self.canvas.width
            || rows.rows.len() != range.len()
            || !self.canvas.cells[range.clone()]
                .iter()
                .all(|row| row.pristine)
        {
            return false;
        }
        self.canvas.cells[range].clone_from_slice(&rows.rows);
        true
    }

    /// Returns a reference to a cell at the given **relative** subview position.
    ///
    /// Returns `None` if the resulting absolute position is out of bounds or
    /// outside the clip region.
    pub fn cell(&self, x: isize, y: isize) -> Option<&CanvasCell> {
        let (x, y, w, h) = self.clipped_rect(x, y, 1, 1);
        if w == 0 || h == 0 {
            return None;
        }
        self.canvas.cell(x, y)
    }

    /// Extracts plain text from a rectangular region using **relative** subview
    /// coordinates. The region is clamped to the clip bounds.
    pub fn get_text(&self, x: isize, y: isize, w: usize, h: usize) -> String {
        let (x, y, w, h) = self.clipped_rect(x, y, w, h);
        self.canvas.get_text(x, y, w, h)
    }

    /// Fills the region with the given color.
    pub fn set_background_color(&mut self, x: isize, y: isize, w: usize, h: usize, color: Color) {
        let (x, y, w, h) = self.clipped_rect(x, y, w, h);
        self.canvas.set_background_color(x, y, w, h, color);
    }

    /// Sets the OSC 8 hyperlink for a rectangular region.
    /// Control characters in the target are percent-encoded when written as ANSI.
    pub fn set_hyperlink(&mut self, x: isize, y: isize, w: usize, h: usize, url: Option<Arc<str>>) {
        let (x, y, w, h) = self.clipped_rect(x, y, w, h);
        self.canvas.set_hyperlink(x, y, w, h, url);
    }

    /// Removes text and hyperlinks from the region, leaving its background intact.
    pub fn clear_text(&mut self, x: isize, y: isize, w: usize, h: usize) {
        let (x, y, w, h) = self.clipped_rect(x, y, w, h);
        self.canvas.clear_text(x, y, w, h);
    }

    /// Writes text to the region.
    ///
    /// Characters that don't fully fit within the region are not written.
    pub fn set_text(&mut self, x: isize, y: isize, text: &str, style: CanvasTextStyle) {
        self.set_text_with_hyperlink(x, y, text, style, None);
    }

    pub(crate) fn set_text_with_hyperlink(
        &mut self,
        x: isize,
        y: isize,
        text: &str,
        style: CanvasTextStyle,
        hyperlink: Option<&Arc<str>>,
    ) {
        let Ok(x) = isize::try_from(i128::from(self.origin.x) + x as i128) else {
            return;
        };
        let min_x = self.clip.left.max(0);
        let max_x = self.clip.right.min(self.canvas.width() as i64);
        let min_y = i128::from(self.clip.top.max(0));
        let max_y = i128::from(self.clip.bottom).min(self.canvas.height() as i128);
        if max_x <= min_x || max_y <= min_y {
            return;
        }
        let columns = min_x as isize..max_x as isize;
        let start_y = i128::from(self.origin.y) + y as i128;
        for (offset, line) in text.lines().enumerate() {
            let y = start_y + offset as i128;
            if y >= max_y {
                break;
            }
            if y >= min_y {
                self.canvas
                    .set_text_row(x, y as usize, line, style, columns.clone(), hyperlink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn test_canvas_keeps_extended_graphemes_with_their_following_text() {
        for text in ["👩‍💻x", "👩🏽x"] {
            let mut canvas = Canvas::new(3, 1);
            canvas
                .subview_mut(0, 0, 0, 0, 3, 1)
                .set_text(0, 0, text, CanvasTextStyle::default());
            assert_eq!(canvas.to_string(), format!("{text}\n"));
        }
    }

    #[test]
    fn test_canvas_keeps_zero_width_suffixes_in_their_character_group() {
        for (width, text, expected) in [
            (2, "a\u{200b}b", "a\u{200b}b\n"),
            (1, "a\u{200b}b", "a\u{200b}\n"),
            (2, "界\u{200b}x", "界\u{200b}\n"),
            (2, "a\u{200b}\u{2060}b", "a\u{200b}\u{2060}b\n"),
            (2, "\u{200b}b", " \u{200b}b\n"),
        ] {
            let mut canvas = Canvas::new(width, 1);
            canvas.subview_mut(0, 0, 0, 0, width, 1).set_text(
                0,
                0,
                text,
                CanvasTextStyle::default(),
            );
            assert_eq!(canvas.to_string(), expected, "width {width}, text {text:?}");
        }
    }

    #[test]
    fn test_leading_combining_mark_does_not_join_sibling_text() {
        let canvas = element! {
            View {
                Text(color: Color::Red, content: "e")
                Text(color: Color::Blue, content: "\u{301}x")
            }
        }
        .render(None);
        assert_eq!(canvas.cell(0, 0).unwrap().text(), Some("e"));
        assert_eq!(
            canvas.cell(0, 0).unwrap().text_style().unwrap().color,
            Some(Color::Red),
        );
    }

    #[test]
    fn test_canvas_clips_an_entire_regional_indicator_pair() {
        let mut canvas = Canvas::new(1, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 1, 1)
            .set_text(0, 0, "🇷🇺", CanvasTextStyle::default());
        assert_eq!(canvas.to_string(), "\n");
    }

    #[test]
    fn test_required_padding_zero_width_compatibility() {
        // Force the compatibility branch without mutating cached process environment.
        for (value, compatibility, expected) in [
            ("\u{fe0f}", true, 0),
            ("❤\u{fe0f}", true, 1),
            ("❤\u{fe0f}", false, 0),
            ("界", true, 0),
        ] {
            let character = Character {
                value: value.into(),
                style: Arc::new(CanvasTextStyle::default()),
            };
            assert_eq!(
                character.required_padding(crate::width::str_columns(&character.value), || {
                    compatibility
                }),
                expected,
                "{value:?}, compatibility={compatibility}",
            );
        }
    }

    #[test]
    fn test_canvas_background_color() {
        let mut canvas = Canvas::new(6, 3);
        assert_eq!(canvas.width(), 6);
        assert_eq!(canvas.height(), 3);

        canvas
            .subview_mut(2, 0, 2, 0, 3, 2)
            .set_background_color(0, 0, 5, 5, Color::Red);

        let mut actual = Vec::new();
        canvas.write_ansi(&mut actual).unwrap();

        let mut expected = Vec::new();
        // row 0
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "  ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, "   ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();
        // row 1
        write!(expected, "  ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, "   ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();
        // row 2
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_canvas_hyperlink() {
        let mut canvas = Canvas::new(5, 1);
        let url: Arc<str> = Arc::from("http://x");
        {
            let mut sub = canvas.subview_mut(0, 0, 0, 0, 5, 1);
            sub.set_text(0, 0, "link", CanvasTextStyle::default());
            sub.set_hyperlink(0, 0, 4, 1, Some(url.clone()));
        }

        let mut actual = Vec::new();
        canvas.write_ansi(&mut actual).unwrap();

        let mut expected = Vec::new();
        write!(expected, csi!("0m")).unwrap();
        // OSC 8 open, the linked text, then OSC 8 close before clearing the row.
        write!(expected, "\x1b]8;;{url}\x1b\\").unwrap();
        write!(expected, "link").unwrap();
        write!(expected, "\x1b]8;;\x1b\\").unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_canvas_full_background_color() {
        let mut canvas = Canvas::new(6, 3);
        assert_eq!(canvas.width(), 6);
        assert_eq!(canvas.height(), 3);

        canvas
            .subview_mut(0, 0, 0, 0, 6, 6)
            .set_background_color(0, 0, 6, 6, Color::Red);

        let mut actual = Vec::new();
        canvas.write_ansi(&mut actual).unwrap();

        // the important thing here is that the background color is reset before each line is
        // cleared and before each newline
        // see: https://github.com/ccbrown/iocraft/issues/142

        let mut expected = Vec::new();

        // line 1
        write!(expected, csi!("0m")).unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, "     ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, " ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        // line 2
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, "     ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, " ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        // line 3
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, "     ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Red)).unwrap();
        write!(expected, " ").unwrap();
        write!(expected, csi!("{}m"), SgrColor::Background(Color::Reset)).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_canvas_weight_transitions_clear_previous_intensity() {
        let mut canvas = Canvas::new(3, 1);
        for (x, weight, text) in [
            (0, Weight::Bold, "B"),
            (1, Weight::Light, "L"),
            (2, Weight::Bold, "B"),
        ] {
            canvas.subview_mut(0, 0, 0, 0, 3, 1).set_text(
                x,
                0,
                text,
                CanvasTextStyle {
                    weight,
                    ..Default::default()
                },
            );
        }
        let mut bytes = Vec::new();
        canvas.write_ansi(&mut bytes).unwrap();
        let output = String::from_utf8(bytes).unwrap();
        let tokens = regex::Regex::new(r"\x1b\[([0-9;]*)m|([BL])").unwrap();
        let (mut bold, mut faint) = (false, false);
        let mut cells = Vec::new();
        for token in tokens.captures_iter(&output) {
            if let Some(parameters) = token.get(1) {
                for parameter in parameters.as_str().split(';') {
                    let code = parameter.parse::<u16>().ok();
                    let reset = parameter.is_empty() || matches!(code, Some(0 | 22));
                    bold = !reset && (bold || code == Some(1));
                    faint = !reset && (faint || code == Some(2));
                }
            } else {
                cells.push((token[2].as_bytes()[0], bold, faint));
            }
        }
        assert_eq!(
            cells,
            vec![
                (b'B', true, false),
                (b'L', false, true),
                (b'B', true, false)
            ]
        );
    }

    #[test]
    fn test_canvas_keeps_bold_across_suppressed_color_changes() {
        let mut canvas = Canvas::new(4, 1);
        let mut view = canvas.subview_mut(0, 0, 0, 0, 4, 1);
        let mut style = CanvasTextStyle {
            weight: Weight::Bold,
            color: Some(Color::Red),
            ..Default::default()
        };
        view.set_text(0, 0, "A", style);
        style.color = Some(Color::Green);
        view.set_text(1, 0, "B", style);

        let mut output = Vec::new();
        canvas.write_row_impl(0, &mut output, true, false).unwrap();
        let mut vt = avt::Vt::new(4, 1);
        vt.feed_str(std::str::from_utf8(&output).unwrap());
        let line = vt.line(0);
        assert_eq!(line.text(), "AB  ");
        for cell in &line.cells()[..2] {
            assert!(cell.pen().is_bold());
            assert_eq!(cell.pen().foreground(), None);
        }
    }

    #[test]
    fn test_canvas_text_styles() {
        let mut canvas = Canvas::new(100, 1);

        canvas
            .subview_mut(0, 0, 0, 0, 1, 1)
            .set_text(0, 0, ".", CanvasTextStyle::default());
        canvas.subview_mut(1, 0, 1, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Red),
                weight: Weight::Bold,
                underline: true,
                ..Default::default()
            },
        );
        canvas.subview_mut(2, 0, 2, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Red),
                weight: Weight::Bold,
                italic: true,
                ..Default::default()
            },
        );
        canvas.subview_mut(3, 0, 3, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Red),
                weight: Weight::Bold,
                ..Default::default()
            },
        );
        canvas.subview_mut(4, 0, 4, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Red),
                weight: Weight::Light,
                ..Default::default()
            },
        );
        canvas.subview_mut(5, 0, 5, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Red),
                ..Default::default()
            },
        );
        canvas.subview_mut(6, 0, 6, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Green),
                ..Default::default()
            },
        );
        canvas.subview_mut(7, 0, 7, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Green),
                invert: true,
                ..Default::default()
            },
        );
        canvas.subview_mut(8, 0, 8, 0, 1, 1).set_text(
            0,
            0,
            ".",
            CanvasTextStyle {
                color: Some(Color::Green),
                ..Default::default()
            },
        );

        let mut actual = Vec::new();
        canvas.write_ansi(&mut actual).unwrap();

        let mut vt = avt::Vt::new(100, 2);
        vt.feed_str(std::str::from_utf8(&actual).unwrap());
        let line = vt.line(0);
        for (i, (color, weight, underline, italic, invert)) in [
            (None, Weight::Normal, false, false, false),
            (Some(9), Weight::Bold, true, false, false),
            (Some(9), Weight::Bold, false, true, false),
            (Some(9), Weight::Bold, false, false, false),
            (Some(9), Weight::Light, false, false, false),
            (Some(9), Weight::Normal, false, false, false),
            (Some(10), Weight::Normal, false, false, false),
            (Some(10), Weight::Normal, false, false, true),
            (Some(10), Weight::Normal, false, false, false),
        ]
        .into_iter()
        .enumerate()
        {
            let pen = line.cells()[i].pen();
            assert_eq!(pen.foreground(), color.map(avt::Color::Indexed), "{i}");
            assert_eq!(pen.is_bold(), weight == Weight::Bold, "{i}");
            assert_eq!(pen.is_faint(), weight == Weight::Light, "{i}");
            assert_eq!(pen.is_underline(), underline, "{i}");
            assert_eq!(pen.is_italic(), italic, "{i}");
            assert_eq!(pen.is_inverse(), invert, "{i}");
        }
    }

    #[test]
    fn test_canvas_text_clipping() {
        let mut canvas = Canvas::new(10, 5);
        assert_eq!(canvas.width(), 10);
        assert_eq!(canvas.height(), 5);

        canvas.subview_mut(2, 2, 2, 2, 4, 2).set_text(
            -2,
            -1,
            "line 1\nline 2\nline 3\nline 4",
            CanvasTextStyle::default(),
        );

        let actual = canvas.to_string();
        assert_eq!(actual, "\n\n  ne 2\n  ne 3\n\n");
    }

    #[test]
    fn test_canvas_wide_text_clipping_preserves_right_sibling() {
        let mut canvas = Canvas::new(3, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 1, 1)
            .set_text(0, 0, "界", CanvasTextStyle::default());
        canvas
            .subview_mut(1, 0, 1, 0, 1, 1)
            .set_text(0, 0, "R", CanvasTextStyle::default());

        assert_eq!(canvas.to_string(), " R\n");
    }

    #[test]
    fn test_canvas_wide_text_clipping_preserves_left_coordinates() {
        let mut canvas = Canvas::new(3, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 3, 1)
            .set_text(-1, 0, "界R", CanvasTextStyle::default());

        assert_eq!(canvas.to_string(), " R\n");
    }

    #[test]
    fn test_canvas_text_clipping_keeps_combining_suffix() {
        let mut canvas = Canvas::new(1, 1);
        canvas.subview_mut(0, 0, 0, 0, 1, 1).set_text(
            0,
            0,
            "e\u{301}X",
            CanvasTextStyle::default(),
        );

        assert_eq!(canvas.to_string(), "e\u{301}\n");
    }

    #[test]
    fn test_canvas_write_over_partial_character() {
        let mut canvas = Canvas::new(10, 1);

        canvas.subview_mut(0, 0, 0, 0, 10, 1).set_text(
            0,
            0,
            "一二三四五",
            CanvasTextStyle::default(),
        );

        // This "x" should overwrite the "三" character, but leave the others intact.
        canvas
            .subview_mut(5, 0, 5, 0, 5, 1)
            .set_text(0, 0, "x", CanvasTextStyle::default());

        assert_eq!(canvas.to_string(), "一二 x四五\n");
    }

    #[test]
    fn test_canvas_text_clearing() {
        let mut canvas = Canvas::new(10, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hello!", CanvasTextStyle::default());
        assert_eq!(canvas.to_string(), "hello!\n");

        canvas.subview_mut(0, 0, 0, 0, 10, 1).clear_text(0, 0, 3, 1);
        assert_eq!(canvas.to_string(), "   lo!\n");
    }

    #[test]
    fn test_canvas_clear_partial_character() {
        let mut canvas = Canvas::new(10, 1);

        canvas.subview_mut(0, 0, 0, 0, 10, 1).set_text(
            0,
            0,
            "一二三四五",
            CanvasTextStyle::default(),
        );

        // Clearing the second half of "三" should remove it, but leave the others intact.
        canvas.subview_mut(0, 0, 0, 0, 10, 1).clear_text(5, 0, 1, 1);

        assert_eq!(canvas.to_string(), "一二  四五\n");
    }

    #[test]
    fn test_write_ansi_without_final_newline() {
        let mut canvas = Canvas::new(10, 3);

        canvas
            .subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "hello!", CanvasTextStyle::default());

        let mut actual = Vec::new();
        canvas
            .write_ansi_without_final_newline(&mut actual)
            .unwrap();

        let mut expected = Vec::new();
        // row 0
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "hello!").unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();
        // row 1
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();
        // row 2 (final, no newline)
        write!(expected, csi!("K")).unwrap();
        write!(expected, csi!("0m")).unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_zero_width_character_reserves_its_column() {
        let mut canvas = Canvas::new(4, 1);
        canvas.subview_mut(0, 0, 0, 0, 4, 1).set_text(
            0,
            0,
            "\u{fe0f}X",
            CanvasTextStyle::default(),
        );
        assert_eq!(canvas.to_string(), " \u{fe0f}X\n");

        let mut output = Vec::new();
        canvas
            .write_ansi_without_final_newline(&mut output)
            .unwrap();
        assert!(std::str::from_utf8(&output).unwrap().contains(" \u{fe0f}X"));
    }

    #[test]
    fn test_ansi_erase_for_full_rows() {
        let mut canvas = Canvas::new(10, 1);

        canvas.subview_mut(0, 0, 0, 0, 10, 1).set_text(
            0,
            0,
            "1234512345",
            CanvasTextStyle::default(),
        );

        let mut actual = Vec::new();
        canvas.write_ansi(&mut actual).unwrap();

        let mut expected = Vec::new();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "123451234").unwrap();
        write!(expected, csi!("K")).unwrap();
        write!(expected, "5").unwrap();
        write!(expected, csi!("0m")).unwrap();
        write!(expected, "\r\n").unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_cell_read() {
        let mut canvas = Canvas::new(10, 3);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 3)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        assert_eq!(canvas.cell(0, 0).and_then(|c| c.text()), Some("h"));
        assert_eq!(canvas.cell(4, 0).and_then(|c| c.text()), Some("o"));
        assert_eq!(canvas.cell(5, 0).and_then(|c| c.text()), None);
        assert_eq!(canvas.cell(99, 99), None);
    }

    #[test]
    fn test_get_text_single_row() {
        let mut canvas = Canvas::new(10, 3);
        let mut sv = canvas.subview_mut(0, 0, 0, 0, 10, 3);
        sv.set_text(0, 0, "hello", CanvasTextStyle::default());
        sv.set_text(2, 1, "ab", CanvasTextStyle::default());
        assert_eq!(canvas.get_text(0, 0, 10, 1), "hello");
        assert_eq!(canvas.get_text(0, 1, 10, 1), "  ab");
        assert_eq!(canvas.get_text(0, 2, 10, 1), "");
    }

    #[test]
    fn test_get_text_wide_character_columns() {
        let mut canvas = Canvas::new(10, 2);
        let mut sv = canvas.subview_mut(0, 0, 0, 0, 10, 2);
        sv.set_text(0, 0, "界a🙂b", CanvasTextStyle::default());
        sv.set_text(0, 1, "a\u{301}", CanvasTextStyle::default());
        sv.set_text(2, 1, "界b", CanvasTextStyle::default());

        assert_eq!(canvas.get_text(0, 0, 10, 1), "界a🙂b");
        assert_eq!(canvas.get_text(1, 0, 5, 1), " a🙂b");
        assert_eq!(canvas.get_text(2, 0, 2, 1), "a");
        assert_eq!(canvas.get_text(2, 0, 3, 1), "a🙂");
        assert_eq!(canvas.get_text(0, 1, 10, 1), "a\u{301} 界b");

        let sv = canvas.subview_mut(2, 0, 0, 0, 10, 2);
        assert_eq!(sv.get_text(0, 0, 4, 1), "a🙂b");
    }

    #[test]
    fn test_get_text_multi_row() {
        let mut canvas = Canvas::new(10, 3);
        let mut sv = canvas.subview_mut(0, 0, 0, 0, 10, 3);
        sv.set_text(0, 0, "line one", CanvasTextStyle::default());
        sv.set_text(0, 1, "line two", CanvasTextStyle::default());
        assert_eq!(
            canvas.get_text(0, 0, 10, 3),
            "line one
line two
"
        );
    }

    #[test]
    fn test_get_text_partial_row() {
        let mut canvas = Canvas::new(10, 1);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "abcdef", CanvasTextStyle::default());
        assert_eq!(canvas.get_text(2, 0, 3, 1), "cde");
    }

    #[test]
    fn test_cell_text_style() {
        let mut canvas = Canvas::new(10, 1);
        let style = CanvasTextStyle {
            weight: Weight::Bold,
            invert: true,
            ..Default::default()
        };
        canvas
            .subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hi", style);
        let cell = canvas.cell(0, 0).unwrap();
        let ts = cell.text_style().unwrap();
        assert_eq!(ts.weight, Weight::Bold);
        assert!(ts.invert);
        // Empty cell returns None.
        assert!(canvas.cell(5, 0).unwrap().text_style().is_none());
    }

    #[test]
    fn test_cell_is_empty() {
        let mut canvas = Canvas::new(5, 1);
        assert!(canvas.cell(0, 0).unwrap().is_empty());
        canvas
            .subview_mut(0, 0, 0, 0, 5, 1)
            .set_text(0, 0, "a", CanvasTextStyle::default());
        assert!(!canvas.cell(0, 0).unwrap().is_empty());
    }

    #[test]
    fn test_subview_with_a_wide_origin_and_empty_clip() {
        let mut canvas = Canvas::new(4, 2);
        let origin = Point { x: 0, y: -80_000 };
        canvas
            .subview_mut_with_clip(
                origin,
                Rect {
                    left: 1,
                    right: 3,
                    top: 1,
                    bottom: 2,
                },
            )
            .set_text(0, 80_001, "abcd", CanvasTextStyle::default());
        canvas
            .subview_mut_with_clip(
                origin,
                Rect {
                    left: 3,
                    right: 1,
                    top: 1,
                    bottom: 2,
                },
            )
            .set_text(0, 80_001, "wxyz", CanvasTextStyle::default());
        assert_eq!(canvas.to_string(), "\n bc\n");
    }

    #[test]
    fn test_subview_cell_relative_coords() {
        let mut canvas = Canvas::new(10, 5);
        // Subview at offset (2, 1) with clip matching subview area
        let mut sv = canvas.subview_mut(2, 1, 2, 1, 6, 3);
        sv.set_text(0, 0, "abc", CanvasTextStyle::default());
        // Read back via subview using relative coordinates
        assert_eq!(sv.cell(0, 0).and_then(|c| c.text()), Some("a"));
        assert_eq!(sv.cell(2, 0).and_then(|c| c.text()), Some("c"));
        // Out of clip bounds → None
        assert_eq!(sv.cell(-1, 0), None);
        assert_eq!(sv.cell(6, 0), None);
        assert_eq!(sv.cell(0, -1), None);
        assert_eq!(sv.cell(0, 3), None);
    }

    #[test]
    fn test_subview_get_text_relative_coords() {
        let mut canvas = Canvas::new(10, 5);
        let mut sv = canvas.subview_mut(2, 1, 2, 1, 6, 3);
        sv.set_text(0, 0, "hello", CanvasTextStyle::default());
        sv.set_text(0, 1, "world", CanvasTextStyle::default());
        // Read back relative to subview origin
        assert_eq!(sv.get_text(0, 0, 6, 1), "hello");
        assert_eq!(sv.get_text(0, 0, 6, 2), "hello\nworld");
    }

    #[test]
    fn test_row_eq_same_content() {
        let mut a = Canvas::new(10, 2);
        let mut b = Canvas::new(10, 2);
        a.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        b.subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", CanvasTextStyle::default());

        assert!(a.row_eq(&b, 0));
        assert!(a.row_eq(&b, 1));
    }

    #[test]
    fn test_row_eq_different_content() {
        let mut a = Canvas::new(10, 1);
        let mut b = Canvas::new(10, 1);
        a.subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        b.subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "world", CanvasTextStyle::default());

        assert!(!a.row_eq(&b, 0));
    }

    #[test]
    fn test_row_eq_different_widths() {
        let mut a = Canvas::new(10, 1);
        let mut b = Canvas::new(20, 1);
        a.subview_mut(0, 0, 0, 0, 10, 1)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        b.subview_mut(0, 0, 0, 0, 20, 1)
            .set_text(0, 0, "hello", CanvasTextStyle::default());

        assert!(!a.row_eq(&b, 0));
    }

    #[test]
    fn test_row_eq_out_of_bounds() {
        let a = Canvas::new(10, 1);
        let b = Canvas::new(10, 2);

        // row 1 is out of bounds for a, but exists (empty) in b
        assert!(!a.row_eq(&b, 1));
    }

    #[test]
    fn test_write_ansi_row_without_newline() {
        let mut canvas = Canvas::new(10, 2);
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 0, "hello", CanvasTextStyle::default());
        canvas
            .subview_mut(0, 0, 0, 0, 10, 2)
            .set_text(0, 1, "world", CanvasTextStyle::default());

        // Each row renders without a leading reset (caller's contract is to
        // provide clean SGR state) but always leaves SGR state reset on return.
        let mut row0 = Vec::new();
        canvas.write_ansi_row_without_newline(0, &mut row0).unwrap();

        let mut expected0 = Vec::new();
        write!(expected0, "hello").unwrap();
        write!(expected0, csi!("K")).unwrap();
        write!(expected0, csi!("0m")).unwrap();
        assert_eq!(row0, expected0);

        let mut row1 = Vec::new();
        canvas.write_ansi_row_without_newline(1, &mut row1).unwrap();

        let mut expected1 = Vec::new();
        write!(expected1, "world").unwrap();
        write!(expected1, csi!("K")).unwrap();
        write!(expected1, csi!("0m")).unwrap();
        assert_eq!(row1, expected1);
    }
    #[test]
    fn test_extraction_trims_stored_whitespace_without_trimming_the_start() {
        let mut canvas = Canvas::new(12, 2);
        canvas.subview_mut(0, 0, 0, 0, 12, 2).set_text(
            0,
            0,
            " a \u{2003}\n   ",
            CanvasTextStyle::default(),
        );
        assert_eq!(canvas.get_text(0, 0, 12, 2), " a\n");
    }

    #[test]
    fn test_extreme_rectangles_clip_before_narrowing() {
        let mut canvas = Canvas::new(2, 1);
        assert_eq!(canvas.get_text(usize::MAX, 0, 1, 1), "");
        assert_eq!(canvas.get_text(0, usize::MAX, 1, 2), "\n");
        let mut view = canvas.subview_mut(0, 0, 0, 0, usize::MAX, usize::MAX);
        view.set_text(0, 0, "ok", CanvasTextStyle::default());
        view.set_background_color(0, 0, usize::MAX, usize::MAX, Color::Blue);
        assert_eq!(view.get_text(0, 0, usize::MAX, 1), "ok");
        assert_eq!(view.cell(1, 0).unwrap().background_color, Some(Color::Blue));
        view.clear_text(isize::MAX, 0, usize::MAX, 1);
        assert_eq!(view.get_text(0, 0, 2, 1), "ok");
        let mut negative = canvas.subview_mut(isize::MIN, 0, 0, 0, 2, 1);
        negative.set_background_color(isize::MIN, 0, usize::MAX, 1, Color::Red);
        negative.set_text(isize::MIN, 0, "bad", CanvasTextStyle::default());
        assert_eq!(
            canvas.cell(0, 0).unwrap().background_color,
            Some(Color::Blue)
        );
        assert_eq!(canvas.get_text(0, 0, 2, 1), "ok");
        assert_eq!(
            canvas.subview_mut(1, 0, 0, 0, 2, 1).cell(isize::MAX, 0),
            None
        );
    }

    #[test]
    fn test_hyperlink_controls_cannot_terminate_the_osc() {
        let mut canvas = Canvas::new(5, 1);
        let mut view = canvas.subview_mut(0, 0, 0, 0, 5, 1);
        view.set_text(0, 0, "label", CanvasTextStyle::default());
        view.set_hyperlink(
            0,
            0,
            5,
            1,
            Some(Arc::from("https://example.test/\x1b\\\x1b[31m\u{7}\u{9b}")),
        );
        let mut output = Vec::new();
        canvas.write_ansi(&mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("\x1b]8;;https://example.test/%1B\\%1B[31m%07%C2%9B\x1b\\"));
        assert!(!output.contains("\x1b[31m"));
        assert!(!output.contains('\u{7}'));
        assert_eq!(canvas.get_text(0, 0, 5, 1), "label");
    }

    fn prompt_canvas(text: &str, width: usize) -> super::Canvas {
        let mut canvas = super::Canvas::new(width, 3);
        let mut view = canvas.subview_mut(0, 0, 0, 0, width, 3);
        view.set_background_color(0, 0, width, 1, crate::Color::Blue);
        view.set_text(
            0,
            0,
            text,
            super::CanvasTextStyle {
                color: Some(crate::Color::White),
                ..Default::default()
            },
        );
        view.set_text(0, 1, "Unchanged suffix", super::CanvasTextStyle::default());
        view.set_text(0, 2, "FOOTER", super::CanvasTextStyle::default());
        canvas
    }

    #[test]
    fn retained_rows_preserve_unicode_links_and_previous_frames() {
        use super::{Canvas, CanvasTextStyle};
        let mut canvas = Canvas::new(24, 3);
        let rows = {
            let mut view = canvas.subview_mut(0, 0, 0, 0, 24, 3);
            assert!(view.has_pristine_rows());
            view.set_text(0, 0, "界🙂e\u{301}", CanvasTextStyle::default());
            view.set_background_color(0, 0, 6, 1, crate::Color::Blue);
            view.set_hyperlink(0, 0, 6, 1, Some("https://example.org".into()));
            view.set_text(0, 2, "last row", CanvasTextStyle::default());
            view.capture_rows().unwrap()
        };
        let previous = canvas.clone();
        let mut original_wire = Vec::new();
        previous.write_ansi(&mut original_wire).unwrap();
        canvas.clear_and_resize(24, 3);
        assert!(canvas.subview_mut(0, 0, 0, 0, 24, 3).restore_rows(&rows));
        let mut restored_wire = Vec::new();
        canvas.write_ansi(&mut restored_wire).unwrap();
        assert_eq!(restored_wire, original_wire);
        canvas.subview_mut(0, 0, 0, 0, 24, 3).set_text(
            0,
            0,
            "new frame",
            CanvasTextStyle::default(),
        );
        let mut previous_wire = Vec::new();
        previous.write_ansi(&mut previous_wire).unwrap();
        assert_eq!(
            previous_wire, original_wire,
            "painting must detach shared rows"
        );
        canvas.clear_and_resize(8, 2);
        assert!(!canvas.subview_mut(0, 0, 0, 0, 8, 2).restore_rows(&rows));
        let mut after_resize = Vec::new();
        previous.write_ansi(&mut after_resize).unwrap();
        assert_eq!(
            after_resize, original_wire,
            "resizing must retain old frames"
        );
    }

    #[test]
    fn retained_rows_preserve_parent_backgrounds_and_partial_clips() {
        use super::{Canvas, CanvasTextStyle};
        let mut source = Canvas::new(12, 3);
        let mut view = source.subview_mut(0, 0, 0, 0, 12, 3);
        view.set_text(0, 0, "cached", CanvasTextStyle::default());
        let rows = view.capture_rows().unwrap();
        let mut parent = Canvas::new(12, 3);
        parent.subview_mut(0, 0, 0, 0, 12, 3).set_background_color(
            0,
            0,
            12,
            3,
            crate::Color::Green,
        );
        let before = parent.clone();
        assert!(!parent.subview_mut(0, 0, 0, 0, 12, 3).restore_rows(&rows));
        assert!(
            parent == before,
            "retained text cannot replace a new parent fill"
        );
        for (x, y, clip_x, clip_y, width, height) in [
            (1, 0, 0, 0, 12, 3),
            (0, 0, 1, 0, 11, 3),
            (0, 0, 0, 0, 8, 3),
            (0, -1, 0, 0, 12, 3),
            (0, 0, 0, 1, 12, 2),
        ] {
            let mut clipped = Canvas::new(12, 3);
            assert!(!clipped
                .subview_mut(x, y, clip_x, clip_y, width, height)
                .restore_rows(&rows));
            assert!(clipped.get_text(0, 0, 12, 3).trim().is_empty());
        }
    }

    #[test]
    fn changed_cells_match_a_fresh_paint_without_touching_the_suffix() {
        for (old, new) in [
            ("❯ draft", "❯ drafts"),
            ("❯ drafts", "❯ draft"),
            ("❯ 你🙂e\u{301} tail", "❯ x🙂e\u{301} tail"),
            ("❯ x🙂e\u{301} tail", "❯ 你🙂e\u{301} tail"),
            ("❯ 你 wide", "❯ "),
            ("❯ good", ""),
        ] {
            let previous = prompt_canvas(old, 80);
            let next = prompt_canvas(new, 80);
            let mut initial = Vec::new();
            previous
                .write_ansi_without_final_newline(&mut initial)
                .unwrap();
            let mut diff = Vec::new();
            next.write_ansi_row_diff(&previous, 0, &mut diff).unwrap();
            assert!(!String::from_utf8_lossy(&diff).contains("FOOTER"));
            let mut observed = avt::Vt::new(80, 5);
            observed.feed_str(&String::from_utf8(initial).unwrap());
            observed.feed_str("\x1b[1;1H");
            observed.feed_str(&String::from_utf8(diff).unwrap());
            let mut full = Vec::new();
            next.write_ansi_without_final_newline(&mut full).unwrap();
            let mut expected = avt::Vt::new(80, 5);
            expected.feed_str(&String::from_utf8(full).unwrap());
            for row in 0..3 {
                assert_eq!(
                    observed.line(row).text(),
                    expected.line(row).text(),
                    "{old:?} -> {new:?}"
                );
                for column in 0..80 {
                    let actual = &observed.line(row)[column];
                    let reference = &expected.line(row)[column];
                    assert_eq!(
                        actual.width(),
                        reference.width(),
                        "glyph boundary at {column}"
                    );
                    assert_eq!(
                        actual.pen().background(),
                        reference.pen().background(),
                        "background at {column}"
                    );
                    if next.cell(column, row).unwrap().text().is_some() {
                        assert_eq!(actual.pen(), reference.pen(), "text style at {column}");
                    } else {
                        // Empty canvas cells specify background, not the
                        // invisible foreground inherited by a printed space.
                        assert_eq!(actual.pen().is_underline(), reference.pen().is_underline());
                        assert_eq!(actual.pen().is_inverse(), reference.pen().is_inverse());
                    }
                }
            }
        }
    }

    #[test]
    fn a_shaded_prompt_edit_does_not_replay_its_unchanged_padding() {
        let previous = prompt_canvas("❯ draft", 200);
        let next = prompt_canvas("❯ drafts", 200);
        let mut diff = Vec::new();
        next.write_ansi_row_diff(&previous, 0, &mut diff).unwrap();
        assert!(
            diff.len() < 64,
            "one edit must not replay 200 colored cells: {diff:?}"
        );
        let mut same = Vec::new();
        next.write_ansi_row_diff(&next, 0, &mut same).unwrap();
        assert!(same.is_empty());
    }

    #[test]
    fn shrinking_plain_text_clears_only_the_default_tail() {
        let mut previous = super::Canvas::new(40, 2);
        previous.subview_mut(0, 0, 0, 0, 40, 2).set_text(
            0,
            0,
            "prefix and an old tail",
            super::CanvasTextStyle::default(),
        );
        let mut next = super::Canvas::new(40, 2);
        next.subview_mut(0, 0, 0, 0, 40, 2).set_text(
            0,
            0,
            "prefix",
            super::CanvasTextStyle::default(),
        );
        let mut initial = Vec::new();
        previous
            .write_ansi_without_final_newline(&mut initial)
            .unwrap();
        let mut diff = Vec::new();
        next.write_ansi_row_diff(&previous, 0, &mut diff).unwrap();
        assert!(diff.len() < 20);
        let mut vt = avt::Vt::new(40, 4);
        vt.feed_str(&String::from_utf8(initial).unwrap());
        vt.feed_str("\x1b[1;1H");
        vt.feed_str(&String::from_utf8(diff).unwrap());
        assert_eq!(vt.line(0).text().trim_end(), "prefix");
    }

    #[test]
    fn partial_link_updates_close_their_own_hyperlink_scope() {
        let previous = prompt_canvas("prefix linked suffix", 80);
        let mut next = prompt_canvas("prefix linked suffix", 80);
        next.subview_mut(0, 0, 0, 0, 80, 3).set_hyperlink(
            7,
            0,
            6,
            1,
            Some(std::sync::Arc::from("https://example.com/new;target")),
        );
        let mut diff = Vec::new();
        next.write_ansi_row_diff(&previous, 0, &mut diff).unwrap();
        let wire = String::from_utf8(diff).unwrap();
        assert!(wire.contains("\x1b]8;;https://example.com/new;target\x1b\\linked"));
        assert!(wire.contains("\x1b]8;;\x1b\\"));
        assert!(!wire.contains("suffix"));
    }

    #[test]
    fn reused_canvas_drops_old_text_background_and_links_on_resize() {
        let mut canvas = super::Canvas::new(8, 2);
        {
            let mut view = canvas.subview_mut(0, 0, 0, 0, 8, 2);
            view.set_text(0, 0, "old text", super::CanvasTextStyle::default());
            view.set_background_color(0, 0, 8, 2, crate::Color::Blue);
            view.set_hyperlink(
                0,
                0,
                8,
                2,
                Some(std::sync::Arc::from("https://example.com")),
            );
        }
        for (width, height) in [(4, 1), (8, 2)] {
            canvas.clear_and_resize(width, height);
            assert_eq!((canvas.width(), canvas.height()), (width, height));
            for y in 0..height {
                for x in 0..width {
                    let cell = canvas.cell(x, y).unwrap();
                    assert!(cell.is_empty());
                    assert!(cell.hyperlink.is_none());
                }
            }
        }
    }

    #[test]
    fn shaded_tail_at_the_terminal_edge_is_erased() {
        let shaded = |at_terminal_edge: bool| {
            let mut canvas = Canvas::new(12, 1);
            canvas.set_at_terminal_edge(at_terminal_edge);
            let mut view = canvas.subview_mut(0, 0, 0, 0, 12, 1);
            view.set_background_color(0, 0, 12, 1, Color::Red);
            view.set_text(0, 0, "ab", CanvasTextStyle::default());
            let mut row = Vec::new();
            canvas.write_ansi_row_without_newline(0, &mut row).unwrap();
            String::from_utf8(row).unwrap()
        };
        let red = format!(csi!("{}m"), SgrColor::Background(Color::Red));
        let erased = shaded(true);
        assert!(erased.contains("ab"), "{erased:?}");
        assert!(
            erased.contains(&format!("{red}{}", csi!("K"))),
            "the tail is erased in its colour: {erased:?}"
        );
        assert!(!erased.contains("  "), "no padding spaces: {erased:?}");
        assert!(
            erased.ends_with(&format!(
                "{}{}",
                format_args!(csi!("{}m"), SgrColor::Background(Color::Reset)),
                csi!("0m")
            )),
            "the background is reset before the row ends: {erased:?}"
        );
        // Elsewhere the spaces stay, and the background is reset before any
        // EL so it cannot spread past the canvas (#142).
        let padded = shaded(false);
        assert!(padded.contains("ab   "), "spaces remain: {padded:?}");
        assert!(
            padded.contains(&format!(
                "{}{}",
                format_args!(csi!("{}m"), SgrColor::Background(Color::Reset)),
                csi!("K")
            )),
            "EL runs without the background: {padded:?}"
        );
    }

    /// Resize recovery predicts each row's reflowed height from the cells the
    /// terminal holds as text, so an erased tail does not count.
    #[test]
    fn reflow_prediction_skips_an_erased_tail() {
        let height = |at_terminal_edge: bool| {
            let mut canvas = Canvas::new(12, 2);
            canvas.set_at_terminal_edge(at_terminal_edge);
            let mut view = canvas.subview_mut(0, 0, 0, 0, 12, 2);
            view.set_background_color(0, 0, 12, 2, Color::Red);
            view.set_text(0, 0, "abcdef", CanvasTextStyle::default());
            canvas.reflowed_height(4)
        };
        // "abcdef" needs 2 rows at 4 columns and the blank shaded row 1.
        assert_eq!(height(true), 3);
        // Written spaces wrap: 12 cells are 3 rows each.
        assert_eq!(height(false), 6);
    }

    #[test]
    fn a_zwj_cluster_is_placed_as_wide_as_the_terminal_draws_it() {
        use crate::width::{with_grapheme_width, GraphemeWidth};
        for (mode, x) in [
            (GraphemeWidth::Clustered, 4),
            (GraphemeWidth::PerCodePoint, 8),
        ] {
            with_grapheme_width(mode, || {
                let mut canvas = Canvas::new(12, 1);
                canvas.subview_mut(0, 0, 0, 0, 12, 1).set_text(
                    0,
                    0,
                    "ab\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}XY",
                    CanvasTextStyle::default(),
                );
                assert_eq!(canvas.get_text(x, 0, 2, 1), "XY", "{mode:?}");
                assert_eq!(
                    canvas.to_string(),
                    "ab\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}XY\n",
                    "{mode:?}: the cluster stays one glyph"
                );
            });
        }
    }

    #[test]
    fn test_cloned_canvas_keeps_unicode_and_independent_run_styles() {
        let mut canvas = Canvas::new(12, 1);
        let first = CanvasTextStyle {
            color: Some(Color::Blue),
            weight: Weight::Bold,
            ..Default::default()
        };
        let second = CanvasTextStyle {
            color: Some(Color::Green),
            dim: true,
            ..Default::default()
        };
        let text = "Ae\u{301}界";
        {
            let mut view = canvas.subview_mut(0, 0, 0, 0, 12, 1);
            view.set_text(0, 0, text, first);
            view.set_text(6, 0, text, second);
        }
        let saved = canvas.clone();
        canvas
            .subview_mut(0, 0, 0, 0, 12, 1)
            .set_text(0, 0, text, second);

        for (offset, glyph) in [(0, "A"), (1, "e\u{301}"), (2, "界")] {
            let original = saved.cell(offset, 0).unwrap();
            let other_run = saved.cell(offset + 6, 0).unwrap();
            let updated = canvas.cell(offset, 0).unwrap();
            assert_eq!(original.text(), Some(glyph));
            assert_eq!(other_run.text(), Some(glyph));
            assert_eq!(updated.text(), Some(glyph));
            assert_eq!(original.text_style(), Some(&first));
            assert_eq!(other_run.text_style(), Some(&second));
            assert_eq!(updated.text_style(), Some(&second));
        }
    }
}

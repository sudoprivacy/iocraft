use crate::{
    canvas::CanvasRows,
    components::text::{Text, TextAlign, TextDecoration, TextDrawer, TextWrap},
    segmented_string::SegmentedString,
    strip_ansi::strip_ansi,
    CanvasTextStyle, Color, Component, ComponentDrawer, ComponentUpdater, Hooks, Props, Weight,
};
use std::ops::Range;

/// A section of text in a [`MixedText`] component.
#[non_exhaustive]
#[derive(Default, Clone, PartialEq)]
pub struct MixedTextContent {
    /// The text to display.
    pub text: String,

    /// The color to make the text.
    pub color: Option<Color>,

    /// The background color behind this section's terminal cells.
    pub background_color: Option<Color>,

    /// The weight of the text.
    pub weight: Weight,

    /// Whether to dim the text, independently of its weight.
    pub dim: bool,

    /// Whether to draw a strikethrough through the text.
    pub strikethrough: bool,

    /// The text decoration.
    pub decoration: TextDecoration,

    /// Whether to italicize the text.
    pub italic: bool,

    /// Whether to invert the text's foreground and background colors.
    pub invert: bool,

    /// The OSC 8 hyperlink target, if the text is a link.
    pub hyperlink: Option<String>,
}

impl MixedTextContent {
    /// Creates a new [`MixedTextContent`] with the given text.
    pub fn new<S: ToString>(text: S) -> Self {
        Self {
            text: text.to_string(),
            ..Default::default()
        }
    }

    /// Returns a new [`MixedTextContent`] with the given color.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Returns a new [`MixedTextContent`] with the given weight.
    pub fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }

    /// Returns a new [`MixedTextContent`] with dim text, preserving its weight.
    pub fn dim(mut self) -> Self {
        self.dim = true;
        self
    }

    /// Returns a new [`MixedTextContent`] with strikethrough text.
    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// Returns a new [`MixedTextContent`] with the given text decoration.
    pub fn decoration(mut self, decoration: TextDecoration) -> Self {
        self.decoration = decoration;
        self
    }

    /// Returns a new [`MixedTextContent`] with italic text.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Returns a new [`MixedTextContent`] with inverted foreground and background colors.
    pub fn invert(mut self) -> Self {
        self.invert = true;
        self
    }

    /// Returns a new [`MixedTextContent`] wrapped in the given OSC 8 hyperlink.
    pub fn hyperlink(mut self, url: impl ToString) -> Self {
        self.hyperlink = Some(url.to_string());
        self
    }
}

/// The props which can be passed to the [`MixedText`] component.
#[non_exhaustive]
#[derive(Default, Props)]
pub struct MixedTextProps {
    /// The contents of the text.
    pub contents: Vec<MixedTextContent>,

    /// The text wrapping behavior.
    pub wrap: TextWrap,

    /// The text alignment.
    pub align: TextAlign,
}

/// `MixedText` is a component that renders a text string containing a mix of styles.
///
/// If you want to render a text string with a single style, use the [`Text`] component instead.
///
/// # Example
///
/// ```
/// # use iocraft::prelude::*;
/// # fn my_element() -> impl Into<AnyElement<'static>> {
/// element! {
///     View(
///         border_style: BorderStyle::Round,
///         border_color: Color::Blue,
///         width: 30,
///     ) {
///         MixedText(align: TextAlign::Center, contents: vec![
///             MixedTextContent::new("Hello, world!").color(Color::Red).weight(Weight::Bold),
///             MixedTextContent::new(" Lorem ipsum odor amet, consectetuer adipiscing elit.").color(Color::Green),
///         ])
///     }
/// }
/// # }
/// ```
#[derive(Default)]
pub struct MixedText {
    initialized: bool,
    contents: Vec<MixedTextContent>,
    wrap: TextWrap,
    align: TextAlign,
    layout: Option<TextLayout>,
    painted: Option<PaintedRows>,
}

struct PaintedRows {
    width: usize,
    rows: CanvasRows,
}

struct TextSegment {
    index: usize,
    text: SpanText,
}

/// A span's text: a range of its content's text, or (rarely) its own copy
/// when a grapheme cluster continues across contents and is drawn whole with
/// the content it starts in.
enum SpanText {
    Bytes(Range<usize>),
    Owned(Box<str>),
}

impl SpanText {
    fn new(content: &str, span: &str) -> Self {
        let offset = (span.as_ptr() as usize).wrapping_sub(content.as_ptr() as usize);
        if offset <= content.len() && span.len() <= content.len() - offset {
            Self::Bytes(offset..offset + span.len())
        } else {
            Self::Owned(span.into())
        }
    }

    fn get<'a>(&'a self, content: &'a str) -> &'a str {
        match self {
            Self::Bytes(bytes) => &content[bytes.clone()],
            Self::Owned(text) => text,
        }
    }
}

struct TextLine {
    segments: Vec<TextSegment>,
    padding: isize,
}

/// One width-specific layout, holding offsets into the existing text. Large
/// documents still draw normally without retaining another unbounded index.
struct TextLayout {
    width: usize,
    x_offset: isize,
    lines: Vec<TextLine>,
}

impl TextLayout {
    fn new(contents: &[MixedTextContent], wrap: TextWrap, align: TextAlign, width: usize) -> Self {
        let text: SegmentedString = contents.iter().map(|part| part.text.as_str()).collect();
        let lines = text.wrap(match wrap {
            TextWrap::Wrap => width,
            TextWrap::NoWrap => usize::MAX,
        });
        let mut x_offset = isize::MAX;
        let mut buffer = String::new();
        let lines = lines
            .into_iter()
            .map(|mut line| {
                // A span's own background is painted to its last cell, so its
                // trailing spaces stay; otherwise they are trimmed when wrapping.
                let painted_tail = line
                    .segments
                    .iter()
                    .rfind(|segment| !segment.text.is_empty())
                    .is_some_and(|segment| contents[segment.index].background_color.is_some());
                if wrap == TextWrap::Wrap && !painted_tail {
                    line.trim_end(&mut buffer);
                }
                // Align what remains after trimming.
                let padding = Text::alignment_padding(line.width, align, width);
                x_offset = x_offset.min(padding);
                let mut segments = Vec::new();
                if line.segments.iter().any(|segment| !segment.text.is_empty()) {
                    line.for_each_grapheme_span(&mut buffer, |text, index| {
                        segments.push(TextSegment {
                            index,
                            text: SpanText::new(&contents[index].text, text),
                        });
                    });
                }
                TextLine { padding, segments }
            })
            .collect();
        Self {
            width,
            x_offset: if x_offset == isize::MAX { 0 } else { x_offset },
            lines,
        }
    }

    fn retainable(&self) -> bool {
        self.lines.len() <= 512
            && self
                .lines
                .iter()
                .map(|line| line.segments.len())
                .sum::<usize>()
                <= 2048
    }
}

impl Component for MixedText {
    type Props<'a> = MixedTextProps;

    fn new(_props: &Self::Props<'_>) -> Self {
        Self::default()
    }

    fn update(
        &mut self,
        props: &mut Self::Props<'_>,
        _hooks: Hooks,
        updater: &mut ComponentUpdater,
    ) {
        for content in props.contents.iter_mut() {
            if let std::borrow::Cow::Owned(text) = strip_ansi(&content.text) {
                content.text = text;
            }
        }
        if self.initialized
            && self.contents == props.contents
            && self.wrap == props.wrap
            && self.align == props.align
        {
            return;
        }
        self.initialized = true;
        self.layout = None;
        self.painted = None;
        let plaintext = props
            .contents
            .iter()
            .map(|content| content.text.as_str())
            .collect::<Vec<_>>()
            .join("");
        self.contents = props.contents.clone();
        self.wrap = props.wrap;
        self.align = props.align;
        updater.set_measure_func(Text::measure_func(plaintext, props.wrap));
    }

    fn draw(&mut self, drawer: &mut ComponentDrawer<'_>) {
        let width = drawer.layout().size.width as usize;
        if let Some(painted) = &self.painted {
            if painted.width == width && drawer.canvas().restore_rows(&painted.rows) {
                return;
            }
        }
        let cacheable = drawer.canvas().has_pristine_rows();
        let mut uncached = None;
        if self
            .layout
            .as_ref()
            .is_none_or(|layout| layout.width != width)
        {
            let layout = TextLayout::new(&self.contents, self.wrap, self.align, width);
            if layout.retainable() {
                self.layout = Some(layout);
            } else {
                self.layout = None;
                uncached = Some(layout);
            }
        }
        let layout = self
            .layout
            .as_ref()
            .or(uncached.as_ref())
            .expect("prepared text layout");
        let mut painter = TextDrawer::new(drawer, layout.x_offset, self.align != TextAlign::Left);
        for line in &layout.lines {
            // Trimming can remove every span of a blank/whitespace-only row.
            // It still occupies a measured row: advancing only inside the
            // span loop shifts every later paragraph and scroll coordinate.
            if line.segments.is_empty() {
                painter.append_lines(["", ""], CanvasTextStyle::default(), None);
                continue;
            }

            let additional_padding = line.padding - layout.x_offset;
            if additional_padding > 0 {
                painter.append_lines(
                    [format!("{:width$}", "", width = additional_padding as usize).as_str()],
                    CanvasTextStyle::default(),
                    None,
                );
            }
            let mut segments = line.segments.iter().peekable();
            while let Some(segment) = segments.next() {
                let content = &self.contents[segment.index];
                let text = segment.text.get(&content.text);
                let style = CanvasTextStyle {
                    color: content.color,
                    weight: content.weight,
                    dim: content.dim,
                    strikethrough: content.strikethrough,
                    underline: content.decoration == TextDecoration::Underline,
                    italic: content.italic,
                    invert: content.invert,
                };
                if segments.peek().is_some() {
                    painter.append_lines_with_background(
                        [text],
                        style,
                        content.hyperlink.as_deref(),
                        content.background_color,
                    );
                } else {
                    painter.append_lines_with_background(
                        [text, ""],
                        style,
                        content.hyperlink.as_deref(),
                        content.background_color,
                    );
                }
            }
        }
        if cacheable {
            self.painted = drawer
                .canvas()
                .capture_rows()
                .map(|rows| PaintedRows { width, rows });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;

    #[test]
    fn nowrap_alignment_clips_long_rows_without_losing_short_rows() {
        for align in [TextAlign::Center, TextAlign::Right] {
            let text = "abcdefghijk\nx";
            let plain = element! {
                View(width: 4) { Text(content: text, wrap: TextWrap::NoWrap, align) }
            }
            .render(None);
            let mixed = element! {
                View(width: 4) {
                    MixedText(contents: vec![MixedTextContent::new(text)], wrap: TextWrap::NoWrap, align)
                }
            }.render(None);
            assert_eq!(mixed.get_text(0, 0, 4, 2), plain.get_text(0, 0, 4, 2));
        }
    }

    #[test]
    fn mixed_text_keeps_blank_rows_in_the_measured_coordinate_space() {
        for text in ["first\n\nlast", "\nfirst\n  \n\nlast", "first\n \nlast\n\n"] {
            for width in [4, 20] {
                let plain = element! { Text(content: text) }.render(Some(width));
                let mixed = element! { MixedText(contents: vec![MixedTextContent::new(text)]) }
                    .render(Some(width));
                assert_eq!(mixed.height(), plain.height());
                for row in 0..plain.height() {
                    assert_eq!(
                        mixed.get_text(0, row, width, 1).trim_end(),
                        plain.get_text(0, row, width, 1).trim_end(),
                        "{text:?}, width {width}, row {row}"
                    );
                }
            }
        }
        let styled = element! { MixedText(contents: vec![
            MixedTextContent::new("first\n").color(Color::Blue),
            MixedTextContent::new("\n \n").weight(Weight::Bold),
            MixedTextContent::new("last").color(Color::Green),
        ]) }
        .render(Some(20));
        assert_eq!(styled.get_text(0, 3, 20, 1).trim_end(), "last");
        assert_eq!(
            styled.cell(0, 3).unwrap().text_style().unwrap().color,
            Some(Color::Green)
        );
    }

    #[test]
    fn mixed_backgrounds_survive_wrap_without_coloring_following_text() {
        let mut added = MixedTextContent::new("abcd");
        added.background_color = Some(Color::Rgb {
            r: 33,
            g: 58,
            b: 43,
        });
        let mut removed = MixedTextContent::new("efgh");
        removed.background_color = Some(Color::Rgb {
            r: 74,
            g: 34,
            b: 29,
        });
        let canvas = element! {
            View(width: 4) {
                MixedText(contents: vec![added, MixedTextContent::new(" "), removed, MixedTextContent::new(" tail")])
            }
        }.render(None);
        assert_eq!(
            canvas.cell(0, 0).unwrap().background_color,
            Some(Color::Rgb {
                r: 33,
                g: 58,
                b: 43
            })
        );
        assert_eq!(
            canvas.cell(0, 1).unwrap().background_color,
            Some(Color::Rgb {
                r: 74,
                g: 34,
                b: 29
            })
        );
        assert_eq!(canvas.cell(0, 2).unwrap().background_color, None);
        assert_eq!(canvas.get_text(0, 2, 4, 1), "tail");
        let mut padded = MixedTextContent::new("ab  ");
        padded.background_color = Some(Color::DarkGreen);
        let canvas = element! {
            View(width: 4) { MixedText(contents: vec![padded, MixedTextContent::new("\ntail")]) }
        }
        .render(None);
        assert_eq!(
            canvas.cell(3, 0).unwrap().background_color,
            Some(Color::DarkGreen)
        );
    }

    #[test]
    fn test_mixed_text() {
        assert_eq!(element!(MixedText).to_string(), "\n");

        assert_eq!(
            element! {
                View(width: 14) {
                    MixedText(contents: vec![
                        MixedTextContent::new("this is ").color(Color::Red).weight(Weight::Bold).italic(),
                        MixedTextContent::new("a wrapping test").decoration(TextDecoration::Underline),
                    ])
                }
            }
            .to_string(),
            "this is a\nwrapping test\n"
        );
    }

    #[test]
    fn test_mixed_text_hyperlink() {
        let mut out = Vec::new();
        element! {
            View(width: 30) {
                MixedText(contents: vec![
                    MixedTextContent::new("click "),
                    MixedTextContent::new("here").hyperlink("http://example.org"),
                ])
            }
        }
        .render(None)
        .write_ansi(&mut out)
        .unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(
            s.contains("\x1b]8;;http://example.org\x1b\\here\x1b]8;;\x1b\\"),
            "must wrap text in OSC 8: {s:?}"
        );
        assert!(s.contains("click"), "non-link text kept: {s:?}");
    }

    #[test]
    fn test_mixed_text_invert() {
        let canvas = element! {
            MixedText(contents: vec![
                MixedTextContent::new("foo").invert(),
            ])
        }
        .render(None);
        assert!(canvas.cell(0, 0).unwrap().text_style().unwrap().invert);
    }

    #[test]
    fn test_mixed_text_independent_attributes_and_transitions() {
        let canvas = element! {
            View(width: 20) {
                MixedText(contents: vec![
                    MixedTextContent::new("A").weight(Weight::Bold).dim().strikethrough(),
                    MixedTextContent::new("B").weight(Weight::Bold),
                    MixedTextContent::new("C").weight(Weight::Light),
                    MixedTextContent::new("D").weight(Weight::Bold),
                    MixedTextContent::new("E").weight(Weight::Bold).dim(),
                    MixedTextContent::new("F").dim(),
                    MixedTextContent::new("G"),
                ])
            }
        }
        .render(None);
        let style = canvas.cell(0, 0).unwrap().text_style().unwrap();
        assert_eq!(style.weight, Weight::Bold);
        assert!(style.dim && style.strikethrough);
        let mut ansi = Vec::new();
        canvas.write_ansi(&mut ansi).unwrap();
        let ansi = String::from_utf8(ansi).unwrap();
        assert!(
            ansi.contains(concat!(
                "\x1b[1m\x1b[2m\x1b[9mA", // combined attributes
                "\x1b[0m\x1b[1mB",        // dim + strike removed
                "\x1b[0m\x1b[2mC",        // legacy Light is dim-only
                "\x1b[0m\x1b[1mD",        // legacy Light -> Bold clears dim
                "\x1b[2mE",               // add dim while keeping bold
                "\x1b[0m\x1b[2mF",        // remove bold while keeping dim
                "\x1b[0mG",               // no attributes leak
            )),
            "{ansi:?}"
        );
    }

    #[test]
    fn test_strikethrough_does_not_cover_empty_padding() {
        let mut node = element! {
            View(width: 8) {
                MixedText(contents: vec![MixedTextContent::new("done").strikethrough()])
            }
        };
        let mut canvas = node.render(None);
        canvas
            .subview_mut(0, 0, 0, 0, 8, 1)
            .set_text(6, 0, "X", CanvasTextStyle::default());
        let mut bytes = Vec::new();
        canvas.write_ansi(&mut bytes).unwrap();
        let ansi = String::from_utf8(bytes).unwrap();
        assert!(ansi.contains("\x1b[9mdone\x1b[0m"), "{ansi:?}");
    }

    #[test]
    fn test_trimmed_blank_rows_render_in_place() {
        for content in ["a\n\nb", "a\n \nb"] {
            let canvas = element! {
                View(width: 4) {
                    MixedText(contents: vec![MixedTextContent::new(content)])
                }
            }
            .render(None);
            assert_eq!(canvas.to_string(), "a\n\nb\n", "{content:?}");
        }
    }

    #[test]
    fn aligns_wrapped_text_after_trimming_trailing_spaces() {
        let actual = element! {
            View(width: 6, flex_direction: FlexDirection::Column) {
                MixedText(align: TextAlign::Right, contents: vec![
                    MixedTextContent::new("a"),
                    MixedTextContent::new("  \nb").weight(Weight::Bold),
                ])
            }
        }
        .to_string();
        assert_eq!(actual, "     a\n     b\n");
    }

    #[test]
    fn test_wrapping_preserves_styled_graphemes_and_following_text() {
        for (width, expected, final_row) in [(1, "a\n \u{301}\nb\n", 2), (2, "a \u{301}\nb\n", 1)] {
            let canvas = element! {
                View(width: width) {
                    MixedText(contents: vec![
                        MixedTextContent::new("a ").color(Color::Red),
                        MixedTextContent::new("\u{301}b").color(Color::Blue),
                    ])
                }
            }
            .render(None);
            assert_eq!(canvas.to_string(), expected, "width {width}");
            assert_eq!(
                canvas.cell(0, 0).unwrap().text_style().unwrap().color,
                Some(Color::Red),
            );
            assert_eq!(
                canvas
                    .cell(0, final_row)
                    .unwrap()
                    .text_style()
                    .unwrap()
                    .color,
                Some(Color::Blue),
            );
        }
    }

    #[test]
    fn test_aligned_wrapping_keeps_leading_space_graphemes_whole() {
        for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
            let canvas = element! {
                View(width: 1) {
                    MixedText(align: align, contents: vec![
                        MixedTextContent::new("a "),
                        MixedTextContent::new("\u{301}b"),
                    ])
                }
            }
            .render(None);
            assert_eq!(canvas.to_string(), "a\n \u{301}\nb\n", "{align:?}");
        }
    }

    #[test]
    fn test_split_zwj_preserves_following_text_and_styles() {
        for wrap in [TextWrap::Wrap, TextWrap::NoWrap] {
            let canvas = element! {
                View(width: 3) {
                    MixedText(wrap: wrap, contents: vec![
                        MixedTextContent::new("👩").color(Color::Red),
                        MixedTextContent::new("\u{200d}💻b").color(Color::Blue),
                    ])
                }
            }
            .render(None);
            assert_eq!(canvas.to_string(), "👩‍💻b\n");
            assert_eq!(canvas.cell(0, 0).unwrap().text(), Some("👩‍💻"));
            assert_eq!(
                canvas.cell(0, 0).unwrap().text_style().unwrap().color,
                Some(Color::Red),
            );
            assert_eq!(canvas.cell(2, 0).unwrap().text(), Some("b"));
            assert_eq!(
                canvas.cell(2, 0).unwrap().text_style().unwrap().color,
                Some(Color::Blue),
            );
        }
    }

    #[test]
    fn test_mixed_text_strips_ansi() {
        assert_eq!(
            element! {
                View(width: 14) {
                    MixedText(contents: vec![
                        MixedTextContent::new("\x1b[31mthis is \x1b[0m"),
                        MixedTextContent::new("\x1b[1ma wrapping test\x1b[0m"),
                    ])
                }
            }
            .to_string(),
            "this is a\nwrapping test\n"
        );
    }
}

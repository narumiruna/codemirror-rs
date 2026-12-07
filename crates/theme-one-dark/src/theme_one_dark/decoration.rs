use super::{
    Color, HighlightStyle, TextDecoration, TextDecorationColor, TextDecorationStyle,
    TextDecorationThickness,
};

/// One decoration established by an inline box. Its color belongs to the
/// box that established the line, not to the glyph it crosses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextStroke {
    pub line: TextDecoration,
    pub color: Color,
    pub style: TextDecorationStyle,
    pub thickness: TextDecorationThickness,
}

/// Foreground and propagated lines for inline text in nested marks.
/// Start at the editor or nearest independent inline formatting context.
/// Descend through the actual decorating boxes, from outermost to innermost,
/// including the syntax span. Clone at a branch; never apply a sibling's
/// paint to the next span. An inline widget starts its own context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineTextPaint {
    pub foreground: Color,
    /// Outer to inner, including multiple lines of the same kind. Paint
    /// underlines below glyphs and line-throughs above them. The host owns
    /// font metrics, skip-ink, and the geometry of the originating boxes.
    pub strokes: Vec<TextStroke>,
}

impl InlineTextPaint {
    #[must_use]
    pub fn new(foreground: Color) -> Self {
        Self {
            foreground,
            strokes: Vec::new(),
        }
    }

    /// Apply the resolved properties of one box. A box with no decoration
    /// can change its own text without canceling a line from an ancestor.
    /// Use the syntax resolver first for competing rules on the *same* box.
    pub fn descend(&mut self, style: HighlightStyle) {
        if let Some(foreground) = style.foreground {
            self.foreground = foreground;
        }
        if let Some(line) = style.text_decoration {
            self.strokes.push(TextStroke {
                line,
                color: match style.text_decoration_color {
                    Some(TextDecorationColor::Explicit(color)) => color,
                    Some(TextDecorationColor::CurrentColor) | None => self.foreground,
                },
                style: style
                    .text_decoration_style
                    .unwrap_or(TextDecorationStyle::Solid),
                thickness: style
                    .text_decoration_thickness
                    .unwrap_or(TextDecorationThickness::Auto),
            });
        }
    }
}

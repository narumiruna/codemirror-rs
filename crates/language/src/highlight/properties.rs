/// An sRGB color with an 8-bit alpha channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Color(u32);

impl Color {
    /// Create a color from `0xRRGGBBAA`. An alpha of `0xff` is opaque.
    pub const fn from_rgba32(rgba: u32) -> Self {
        Self(rgba)
    }

    /// Return `0xRRGGBBAA`. An alpha of `0xff` is opaque.
    pub const fn rgba32(self) -> u32 {
        self.0
    }
}

/// The decoration line on a syntax span.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextDecoration {
    LineThrough,
    Underline,
}

/// The stroke pattern of the decoration line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextDecorationStyle {
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// The decoration color, independent of the span's foreground.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextDecorationColor {
    /// Use the final foreground of the span, including the host's base color.
    CurrentColor,
    Explicit(Color),
}

/// The thickness of the decoration line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextDecorationThickness {
    /// Let the renderer choose the thickness.
    Auto,
    /// A whole number of CSS pixels, to be converted to host layout units.
    Pixels(u16),
}

/// Text properties on a syntax span. `None` and `false` are unset.
/// Decoration properties cascade independently, even if no line is set.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HighlightProperties {
    pub foreground: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    /// Set the line only. Use [`Self::with_text_decoration_shorthand`] to also set its defaults.
    pub text_decoration: Option<TextDecoration>,
    pub text_decoration_style: Option<TextDecorationStyle>,
    pub text_decoration_color: Option<TextDecorationColor>,
    pub text_decoration_thickness: Option<TextDecorationThickness>,
}

impl HighlightProperties {
    pub const EMPTY: Self = Self {
        foreground: None,
        bold: false,
        italic: false,
        text_decoration: None,
        text_decoration_style: None,
        text_decoration_color: None,
        text_decoration_thickness: None,
    };

    pub const fn color(foreground: Color) -> Self {
        Self {
            foreground: Some(foreground),
            ..Self::EMPTY
        }
    }

    /// Set a line as a `text-decoration` shorthand with no other components.
    /// This also declares solid style, current color, and automatic thickness.
    #[must_use]
    pub const fn with_text_decoration_shorthand(mut self, line: TextDecoration) -> Self {
        self.text_decoration = Some(line);
        self.text_decoration_style = Some(TextDecorationStyle::Solid);
        self.text_decoration_color = Some(TextDecorationColor::CurrentColor);
        self.text_decoration_thickness = Some(TextDecorationThickness::Auto);
        self
    }

    /// Apply the set properties of a higher-precedence style.
    pub fn apply(&mut self, higher: Self) {
        self.foreground = higher.foreground.or(self.foreground);
        self.bold |= higher.bold;
        self.italic |= higher.italic;
        self.text_decoration = higher.text_decoration.or(self.text_decoration);
        self.text_decoration_style = higher.text_decoration_style.or(self.text_decoration_style);
        self.text_decoration_color = higher.text_decoration_color.or(self.text_decoration_color);
        self.text_decoration_thickness = higher
            .text_decoration_thickness
            .or(self.text_decoration_thickness);
    }
}

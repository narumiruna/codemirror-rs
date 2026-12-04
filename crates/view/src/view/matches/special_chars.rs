use std::{
    borrow::Cow,
    fmt::Write,
    sync::{Arc, LazyLock, OnceLock},
};

use regex::Regex;

use crate::{
    Assoc, ConfigurationError, EditError, EditorState, Extension, Facet, Range, Text, count_column,
    find_cluster_break,
    line_projection::{configured_editor_lines, logical_editor_line_view},
};

use super::{DEFAULT_CONTEXT, Viewport, for_line_fragment, make_set, match_ranges};
use crate::view::decorations::{Decoration, DecorationSet, ReplaceSpec};

/// The text to draw in place of a special character. The host supplies
/// rendering and accessibility for the `cm-specialChar` class.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpecialChar {
    pub character: char,
}

impl SpecialChar {
    pub fn placeholder(self) -> char {
        match self.character {
            '\n' => '\u{2424}',
            ch if ch < ' ' => char::from_u32(0x2400 + u32::from(ch)).unwrap(),
            _ => '\u{2022}',
        }
    }

    /// The default English description. The host may localize this text.
    pub fn description(self) -> String {
        self.describe(CONTROL_CHARACTER)
    }

    fn describe(self, phrase: &str) -> String {
        format!("{phrase} {}", self.description_suffix())
    }

    pub(in crate::view) fn description_suffix(self) -> Cow<'static, str> {
        let name = match self.character {
            '\0' => "null",
            '\u{0007}' => "bell",
            '\u{0008}' => "backspace",
            '\n' => "newline",
            '\u{000b}' => "vertical tab",
            '\r' => "carriage return",
            '\u{001b}' => "escape",
            '\u{200b}' => "zero width space",
            '\u{200c}' => "zero width non-joiner",
            '\u{200d}' => "zero width joiner",
            '\u{200e}' => "left-to-right mark",
            '\u{200f}' => "right-to-left mark",
            '\u{2028}' => "line separator",
            '\u{2029}' => "paragraph separator",
            '\u{202d}' => "left-to-right override",
            '\u{202e}' => "right-to-left override",
            '\u{2066}' => "left-to-right isolate",
            '\u{2067}' => "right-to-left isolate",
            '\u{2069}' => "pop directional isolate",
            '\u{feff}' => "zero width no-break space",
            '\u{fffc}' => "object replacement",
            ch => return format!("0x{:x}", u32::from(ch)).into(),
        };
        name.into()
    }
}

pub(in crate::view) const CONTROL_CHARACTER: &str = "Control character";

// Inclusive ranges from View 6.44.0's Specials class, in unit order. There
// are no surrogate or supplementary matches. Tabs are a separate policy.
const STOCK_RANGES: &[(u16, u16)] = &[
    (0x00, 0x08),
    (0x0a, 0x1f),
    (0x7f, 0x9f),
    (0xad, 0xad),
    (0x061c, 0x061c),
    (0x200b, 0x200b),
    (0x200e, 0x200f),
    (0x2028, 0x2029),
    (0x202d, 0x202e),
    (0x2066, 0x2067),
    (0x2069, 0x2069),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffc),
];

pub(in crate::view) fn stock_special_char(unit: u16) -> Option<SpecialChar> {
    let (from, _) = STOCK_RANGES.get(STOCK_RANGES.partition_point(|&(_, to)| to < unit))?;
    (*from <= unit).then(|| SpecialChar {
        character: char::from_u32(unit.into()).expect("stock range contains only scalars"),
    })
}

static SPECIALS: LazyLock<Regex> = LazyLock::new(|| {
    let mut pattern = String::from("[");
    for &(from, to) in STOCK_RANGES {
        write!(pattern, r"\x{{{from:x}}}").unwrap();
        if to != from {
            write!(pattern, r"-\x{{{to:x}}}").unwrap();
        }
    }
    pattern.push(']');
    Regex::new(&pattern).expect("valid stock special-character pattern")
});

/// Replace stock special characters in the visible ranges and their context.
/// Logical line endings are not matched. Tabs stay under the host's normal
/// layout policy; the browser's tab-width fallback is not part of this API.
pub fn highlight_special_chars(
    text: &Text,
    viewport: &Viewport,
) -> Result<DecorationSet<SpecialChar>, EditError> {
    project(text, viewport, &SPECIALS, ordinary_widget)
}

fn ordinary_widget(character: char, _: usize) -> Option<SpecialChar> {
    (character != '\t').then_some(SpecialChar { character })
}

fn project<W: PartialEq>(
    text: &Text,
    viewport: &Viewport,
    pattern: &Regex,
    mut widget: impl FnMut(char, usize) -> Option<W>,
) -> Result<DecorationSet<W>, EditError> {
    let mut ranges = Vec::new();
    for range in match_ranges(text, viewport, DEFAULT_CONTEXT)? {
        for_line_fragment(text, range, |start, fragment| {
            ranges.extend(pattern.find_iter(fragment).filter_map(|found| {
                let character = found.as_str().chars().next()?;
                let widget = widget(character, start + found.start())?;
                Some(Range::new(
                    start + found.start(),
                    start + found.end(),
                    Decoration::replace(Some(widget), ReplaceSpec::default()),
                ))
            }));
            Ok(())
        })?;
    }
    make_set(text, ranges, false)
}

/// Return custom display text, or `None` to keep the stock glyph. The
/// arguments are the first matched scalar, its localized description, and
/// the stock glyph. The host owns widget layout and accessibility.
pub type SpecialCharRender = Arc<dyn Fn(char, &str, char) -> Option<String> + Send + Sync>;

#[derive(Clone, Default)]
pub struct SpecialCharConfig {
    /// Replace the stock matcher with this Rust regular expression.
    pub special_chars: Option<Arc<Regex>>,
    /// Add another branch after the stock or replacement pattern. As upstream
    /// does, combine the pattern sources, not flags supplied to a builder.
    pub add_special_chars: Option<Arc<Regex>>,
    pub render: Option<SpecialCharRender>,
}

#[derive(Clone)]
struct Configured {
    pattern: Regex,
    tab_pattern: Arc<OnceLock<Result<Regex, ConfigurationError>>>,
    render: Option<SpecialCharRender>,
}

static OPTIONS: LazyLock<Facet<SpecialCharConfig, Vec<SpecialCharConfig>>> =
    LazyLock::new(Facet::collect);
static CONFIG: LazyLock<Facet<Configured, Option<Configured>>> = LazyLock::new(|| {
    Facet::new(|values: &[&Configured]| values.first().map(|&value| value.clone()))
});
static RESOLVE_CONFIG: LazyLock<Extension> = LazyLock::new(|| {
    CONFIG.compute_with_dependencies(
        |deps| deps.facet(&OPTIONS),
        |state| {
            let configs = state.facet(&OPTIONS)?;
            let mut pattern = None;
            let mut additional = None;
            let mut render = None;
            for config in configs.iter() {
                merge(&mut pattern, &config.special_chars)?;
                merge(&mut additional, &config.add_special_chars)?;
                merge(&mut render, &config.render)?;
            }
            let pattern = pattern.as_deref().unwrap_or(&SPECIALS);
            let pattern = if let Some(additional) = additional {
                Regex::new(&format!(
                    "(?:{})|(?:{})",
                    pattern.as_str(),
                    additional.as_str()
                ))
                .map_err(|_| ConfigurationError::InvalidFieldData)?
            } else {
                pattern.clone()
            };
            Ok(Configured {
                pattern,
                tab_pattern: Arc::default(),
                render,
            })
        },
    )
});

fn merge<T: ?Sized>(
    slot: &mut Option<Arc<T>>,
    input: &Option<Arc<T>>,
) -> Result<(), ConfigurationError> {
    if let Some(value) = input {
        if slot
            .as_ref()
            .is_some_and(|previous| !Arc::ptr_eq(previous, value))
        {
            return Err(ConfigurationError::InvalidFieldData);
        }
        *slot = Some(value.clone());
    }
    Ok(())
}

/// Enable configurable special-character marks. Distinct values for one
/// option conflict. Reuse the same shared regex or callback for duplicates.
pub fn special_char_extension(config: SpecialCharConfig) -> Extension {
    Extension::group([OPTIONS.of(config), RESOLVE_CONFIG.clone()])
}

/// Project the enabled special-character marks from the current snapshot.
/// A replacement covers the full nonempty match; the widget represents its
/// first Unicode scalar. Tabs remain under the host's layout policy.
pub fn special_char_decorations(
    state: &EditorState,
    viewport: &Viewport,
) -> Result<DecorationSet<SpecialChar>, EditError> {
    let context = state.context();
    let options = context.facet(&CONFIG)?;
    let Some(config) = options.as_ref() else {
        return Ok(DecorationSet::empty());
    };
    let projected = configured_editor_lines(&context)?;
    let lines = projected.as_ref().as_ref().unwrap_or(context.text());
    project(lines, viewport, &config.pattern, ordinary_widget)
}

/// A replacement for a special character or a tab that the host cannot lay out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpecialCharWidget {
    Character(SpecialChar),
    /// Draw this many default character widths. Divide by the horizontal view
    /// scale if the supplied character width is in scaled coordinates.
    Tab {
        columns: usize,
    },
}

/// Project special-character replacements with an explicit tab fallback.
/// If the special-character extension is not installed, return an empty set.
/// A tab branch precedes the configured pattern, as in CodeMirror when CSS
/// tab stops are unavailable. Earlier matches can still include a tab. Widths
/// use the line's text columns: a tab joined to the preceding cluster by a
/// zero-width joiner does not reset the column for later tabs. Show a tab
/// replacement as blank space, not a control glyph or an interactive widget.
/// This function does not measure, draw, or add an accessibility node.
pub fn special_char_fallback_decorations(
    state: &EditorState,
    viewport: &Viewport,
) -> Result<DecorationSet<SpecialCharWidget>, EditError> {
    let context = state.context();
    let options = context.facet(&CONFIG)?;
    let Some(config) = options.as_ref() else {
        return Ok(DecorationSet::empty());
    };
    let pattern = config.tab_pattern.get_or_init(|| {
        Regex::new(&format!("\\t|(?:{})", config.pattern.as_str()))
            .map_err(|_| ConfigurationError::InvalidFieldData)
    });
    let pattern = pattern.as_ref().map_err(Clone::clone)?;
    let projected = logical_editor_line_view(&context)?;
    let lines = projected.as_ref().unwrap_or(context.text());
    let size = state.tab_size();
    let mut line: Option<crate::Line<'_>> = None;
    let mut from = 0;
    let mut column = 0;
    project(lines, viewport, pattern, |character, at| {
        if character != '\t' {
            return Some(SpecialCharWidget::Character(SpecialChar { character }));
        }
        if !line.as_ref().is_some_and(|line| line.range.contains(&at)) {
            line = Some(lines.line_at(at)?);
            from = 0;
            column = 0;
        }
        let line = line.as_ref()?;
        let at = at - line.range.start;
        while from < at {
            let end = line.text[from..at].find('\t').map_or(at, |i| from + i);
            if end == from {
                // A tab at a column boundary advances to a tab stop.
                column = 0;
                from += 1;
            } else {
                let prefix = &line.text[from..end];
                column += count_column(prefix, size, prefix.len())?;
                from = if prefix.ends_with('\u{200d}') {
                    // This tab is already counted as part of the cluster. The
                    // scan may pass later matches within the same cluster.
                    find_cluster_break(line.text, end, Assoc::After, true)?
                } else {
                    end
                };
            }
        }
        Some(SpecialCharWidget::Tab {
            columns: size.get() - column % size,
        })
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpecialCharAppearance {
    pub glyph: String,
    pub description: String,
}

/// Resolve appearance when painting a widget. Use the current snapshot for
/// phrase localization and the configured text renderer.
pub fn special_char_appearance(
    state: &EditorState,
    special: SpecialChar,
) -> Result<SpecialCharAppearance, ConfigurationError> {
    let config = state.context().facet(&CONFIG)?;
    let placeholder = special.placeholder();
    let description = special.describe(&state.phrase(CONTROL_CHARACTER, &[]));
    let glyph = config
        .as_ref()
        .as_ref()
        .and_then(|config| config.render.as_ref())
        .and_then(|render| render(special.character, &description, placeholder))
        .unwrap_or_else(|| placeholder.to_string());
    Ok(SpecialCharAppearance { glyph, description })
}

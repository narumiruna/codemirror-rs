use super::{Color, ONE_DARK_THEME, Stroke};

/// Select a match mark. For focus-specific bracket marks, use a `Focused`
/// role only while the editor has focus.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchPaintRole {
    /// `.cm-searchMatch`, including the current Find match.
    SearchMatch,
    /// `.cm-searchMatch.cm-searchMatch-selected`.
    SelectedSearchMatch,
    /// `.cm-selectionMatch`. The host still handles overlap with Find marks.
    SelectionMatch,
    /// `.cm-matchingBracket`, with or without focus.
    MatchingBracket,
    /// `.cm-nonmatchingBracket`, with or without focus.
    NonmatchingBracket,
    /// `&.cm-focused .cm-matchingBracket`.
    FocusedMatchingBracket,
    /// `&.cm-focused .cm-nonmatchingBracket`.
    FocusedNonmatchingBracket,
}

/// An outline drawn outside a match without changing its text geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchOutline {
    /// Suppress an outline, including one from a less specific rule.
    Hidden,
    Solid(Stroke),
}

/// Paint properties of a match mark. `None` leaves the property unset;
/// `Some(MatchOutline::Hidden)` explicitly removes an outline.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MatchPaint {
    pub background: Option<Color>,
    pub outline: Option<MatchOutline>,
}

impl MatchPaint {
    fn or(self, lower: Self) -> Self {
        Self {
            background: self.background.or(lower.background),
            outline: self.outline.or(lower.outline),
        }
    }
}

#[derive(Default)]
pub(super) struct MatchStyles([MatchPaint; MatchPaintRole::FocusedNonmatchingBracket as usize + 1]);

impl MatchStyles {
    pub(super) fn add(&mut self, role: MatchPaintRole, paint: MatchPaint) {
        let slot = &mut self.0[role as usize];
        *slot = slot.or(paint);
    }

    pub(super) fn add_one_dark(&mut self) {
        use MatchPaintRole::*;

        let theme = ONE_DARK_THEME;
        self.add(
            SearchMatch,
            MatchPaint {
                background: Some(theme.search_match.background),
                outline: Some(MatchOutline::Solid(theme.search_match.outline)),
            },
        );
        // The selected rule sets only the background. The outline must
        // still come from the winning general rule unless overridden.
        for (role, background) in [
            (SelectedSearchMatch, theme.selected_search_match.background),
            (SelectionMatch, theme.selection_match),
            (FocusedMatchingBracket, theme.matching_bracket),
            (FocusedNonmatchingBracket, theme.nonmatching_bracket),
        ] {
            self.add(
                role,
                MatchPaint {
                    background: Some(background),
                    outline: None,
                },
            );
        }
    }

    pub(super) fn resolve(&self, role: MatchPaintRole) -> MatchPaint {
        self.resolve_with_fallback(role, MatchPaint::default())
    }

    pub(super) fn resolve_bracket(&self, matched: bool, focused: bool) -> MatchPaint {
        use MatchPaintRole::*;

        let (role, background) = match (matched, focused) {
            (true, false) => (MatchingBracket, None),
            (false, false) => (NonmatchingBracket, None),
            (true, true) => (
                FocusedMatchingBracket,
                Some(Color::from_rgba32(0x328c_8252)),
            ),
            (false, true) => (
                FocusedNonmatchingBracket,
                Some(Color::from_rgba32(0xbb55_5544)),
            ),
        };
        self.resolve_with_fallback(
            role,
            MatchPaint {
                background,
                outline: None,
            },
        )
    }

    fn resolve_with_fallback(&self, role: MatchPaintRole, fallback: MatchPaint) -> MatchPaint {
        use MatchPaintRole::*;

        let paint = self.0[role as usize].or(fallback);
        // A more specific rule wins for each property before precedence
        // decides between declarations for the same rule.
        let base = match role {
            SelectedSearchMatch => SearchMatch,
            FocusedMatchingBracket => MatchingBracket,
            FocusedNonmatchingBracket => NonmatchingBracket,
            _ => return paint,
        };
        paint.or(self.0[base as usize])
    }
}

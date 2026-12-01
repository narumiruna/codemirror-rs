use super::{Color, ONE_DARK_THEME};

/// A native view role that can receive a One Dark color. For focus-specific
/// or placed roles, query that role only when the host draws the matching UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewColorRole {
    Editor,
    Content,
    Cursor,
    DropCursor,
    Selection,
    FocusedSelection,
    NativeSelection,
    Panel,
    TopPanel,
    BottomPanel,
    ActiveLine,
    Gutter,
    ActiveLineGutter,
    FoldPlaceholder,
    Tooltip,
    TooltipArrowBefore,
    TooltipArrowAfter,
    SelectedCompletion,
}

/// One color declaration on a view role. Border colors do not create or
/// resize a border. Use the stock theme's stroke or the host's border width.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewColorProperty {
    Foreground,
    Background,
    Caret,
    BorderLeft,
    BorderTop,
    BorderBottom,
    BorderRight,
}

const PROPERTIES: usize = ViewColorProperty::BorderRight as usize + 1;
const ROLES: usize = ViewColorRole::SelectedCompletion as usize + 1;

#[derive(Default)]
pub(super) struct ViewColors([[Option<Color>; PROPERTIES]; ROLES]);

impl ViewColors {
    pub(super) fn add(&mut self, role: ViewColorRole, property: ViewColorProperty, color: Color) {
        self.0[role as usize][property as usize].get_or_insert(color);
    }

    pub(super) fn exact(&self, role: ViewColorRole, property: ViewColorProperty) -> Option<Color> {
        self.0[role as usize][property as usize]
    }

    pub(super) fn resolve(
        &self,
        role: ViewColorRole,
        property: ViewColorProperty,
    ) -> Option<Color> {
        use ViewColorRole::*;
        let base = match role {
            FocusedSelection => Some(Selection),
            TopPanel | BottomPanel => Some(Panel),
            _ => None,
        };
        self.exact(role, property)
            .or_else(|| self.exact(base?, property))
    }

    pub(super) fn add_one_dark(&mut self) {
        use ViewColorProperty::*;
        use ViewColorRole::*;
        let theme = ONE_DARK_THEME;
        for (role, property, color) in [
            (Editor, Foreground, theme.editor.foreground),
            (Editor, Background, theme.editor.background),
            (Content, Caret, theme.caret),
            (Cursor, BorderLeft, theme.cursor),
            (DropCursor, BorderLeft, theme.drop_cursor),
            (Selection, Background, theme.selection),
            (FocusedSelection, Background, theme.selection),
            (NativeSelection, Background, theme.selection),
            (Panel, Background, theme.panels.background),
            (Panel, Foreground, theme.panels.foreground),
            (TopPanel, BorderBottom, theme.panels.top_border.color),
            (BottomPanel, BorderTop, theme.panels.bottom_border.color),
            (ActiveLine, Background, theme.active_line),
            (Gutter, Background, theme.gutters.background),
            (Gutter, Foreground, theme.gutters.foreground),
            (ActiveLineGutter, Background, theme.active_line_gutter),
            (
                FoldPlaceholder,
                Background,
                theme.fold_placeholder.background,
            ),
            (
                FoldPlaceholder,
                Foreground,
                theme.fold_placeholder.foreground,
            ),
            (Tooltip, Background, theme.tooltip.background),
            (
                TooltipArrowBefore,
                BorderTop,
                theme.tooltip.arrow_before.top,
            ),
            (
                TooltipArrowBefore,
                BorderBottom,
                theme.tooltip.arrow_before.bottom,
            ),
            (TooltipArrowAfter, BorderTop, theme.tooltip.arrow_after.top),
            (
                TooltipArrowAfter,
                BorderBottom,
                theme.tooltip.arrow_after.bottom,
            ),
            (
                SelectedCompletion,
                Background,
                theme.selected_completion.background,
            ),
            (
                SelectedCompletion,
                Foreground,
                theme.selected_completion.foreground,
            ),
        ] {
            self.add(role, property, color);
        }
    }
}

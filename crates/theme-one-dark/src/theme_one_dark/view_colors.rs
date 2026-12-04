use super::Color;

/// Optional foreground and background for the editor surface. An absent
/// color leaves that property to a lower-priority layer or the host.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EditorSurfaceColors {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
}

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

#[derive(Clone, Copy)]
pub(super) struct ViewColorLayer(pub ViewColorRole, pub ViewColorProperty, pub Color);

// Host-only role/property pairs that have no typed paint module.
#[derive(Default)]
pub(super) struct ViewColors([[Option<Color>; PROPERTIES]; ROLES]);

impl ViewColors {
    pub(super) fn add_layer(&mut self, ViewColorLayer(role, property, color): ViewColorLayer) {
        self.0[role as usize][property as usize].get_or_insert(color);
    }

    pub(super) fn exact(&self, role: ViewColorRole, property: ViewColorProperty) -> Option<Color> {
        self.0[role as usize][property as usize]
    }
}

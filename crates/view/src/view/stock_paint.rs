//! Ordered declarations shared by stock features and the native theme queries.

use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{Extension, Facet, Precedence};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BasePaint {
    Fold,
    Find,
    SelectionMatch,
    Tooltip,
    Completion,
    Brackets,
}

impl BasePaint {
    const ALL: [Self; 6] = [
        Self::Fold,
        Self::Find,
        Self::SelectionMatch,
        Self::Tooltip,
        Self::Completion,
        Self::Brackets,
    ];

    /// Register the feature's base stylesheet at its upstream rank. Reuse the
    /// same extension when several features enable the same stylesheet.
    pub fn extension(self) -> Extension {
        static BASES: LazyLock<[Extension; 6]> = LazyLock::new(|| {
            BasePaint::ALL.map(|base| {
                PAINT_LAYERS
                    .of(PaintLayer::View(ViewPaint::Base(base)))
                    .with_precedence(Precedence::Lowest)
            })
        });
        BASES[self as usize].clone()
    }

    /// Register the same base stylesheet in a lossless editor.
    pub fn extension_utf16(self) -> codemirror_state::utf16::Extension {
        use codemirror_state::utf16::Extension;
        static BASES: LazyLock<[Extension; 6]> = LazyLock::new(|| {
            BasePaint::ALL.map(|base| {
                utf16::PAINT_LAYERS
                    .of(PaintLayer::View(ViewPaint::Base(base)))
                    .with_precedence(Precedence::Lowest)
            })
        });
        BASES[self as usize].clone()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaintProperty {
    EditorFill,
    EditorText,
    ContentCaret,
    CursorLeft,
    DropCursorLeft,
    SelectionFill,
    FocusedSelectionFill,
    NativeSelectionFill,
    PanelFill,
    PanelText,
    TopPanelFill,
    TopPanelText,
    TopPanelBottom,
    BottomPanelFill,
    BottomPanelText,
    BottomPanelTop,
    ActiveLineFill,
    FoldFill,
    FoldText,
    FoldTop,
    FoldRight,
    FoldBottom,
    FoldLeft,
    FindFill,
    SelectedFindFill,
    SelectionMatchFill,
    TooltipFill,
    TooltipText,
    TooltipTop,
    TooltipRight,
    TooltipBottom,
    TooltipLeft,
    ArrowBeforeTop,
    ArrowBeforeBottom,
    ArrowAfterTop,
    ArrowAfterBottom,
    CompletionFill,
    CompletionText,
    MatchingBracketFill,
    NonmatchingBracketFill,
    FocusedMatchingBracketFill,
    FocusedNonmatchingBracketFill,
    ActiveLineGutterFill,
    ActiveLineGutterText,
    GutterFill,
    GutterText,
    GutterLeft,
    GutterRight,
}

/// A typed view module. Base paint is shared by the root. Other modules
/// only apply to editors that install them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewPaint {
    Base(BasePaint),
    OneDark,
    Color(ViewPaintColor),
    FindOutline(FindOutlineDeclaration),
    SelectionMatchOutline(SelectionMatchOutlineDeclaration),
    BracketOutline(BracketOutlineDeclaration),
    FocusOutline(FocusOutlineDeclaration),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewPaintColor {
    id: usize,
    pub property: PaintProperty,
    pub rgba: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FindOutlineDeclaration {
    id: usize,
    pub selected: bool,
    /// A solid stroke (width in pixels and RGBA), or an explicitly hidden outline.
    pub stroke: Option<(u8, u32)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectionMatchOutlineDeclaration {
    id: usize,
    /// A solid stroke (width in pixels and RGBA), or an explicitly hidden outline.
    pub stroke: Option<(u8, u32)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BracketOutlineDeclaration {
    id: usize,
    pub matched: bool,
    pub focused: bool,
    pub stroke: Option<(u8, u32)>,
}

/// Paint for a focused editor root. Width is in pixels and color is RGBA.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusOutlineStroke {
    Hidden,
    Dotted(u8, u32),
    Solid(u8, u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusOutlineDeclaration {
    id: usize,
    pub stroke: FocusOutlineStroke,
}

impl ViewPaint {
    /// Define a new editor-scoped declaration, even if its color equals an
    /// existing declaration. Cloning the extension preserves this identity.
    pub fn color(property: PaintProperty, rgba: u32) -> Self {
        Self::Color(ViewPaintColor {
            id: declaration_id(),
            property,
            rgba,
        })
    }

    /// Define an editor-scoped outline for a general or selected Find match.
    pub fn find_outline(selected: bool, stroke: Option<(u8, u32)>) -> Self {
        Self::FindOutline(FindOutlineDeclaration {
            id: declaration_id(),
            selected,
            stroke,
        })
    }

    /// Define an editor-scoped outline for `.cm-selectionMatch`.
    pub fn selection_match_outline(stroke: Option<(u8, u32)>) -> Self {
        Self::SelectionMatchOutline(SelectionMatchOutlineDeclaration {
            id: declaration_id(),
            stroke,
        })
    }

    pub fn bracket_outline(matched: bool, focused: bool, stroke: Option<(u8, u32)>) -> Self {
        Self::BracketOutline(BracketOutlineDeclaration {
            id: declaration_id(),
            matched,
            focused,
            stroke,
        })
    }

    /// Define an editor-scoped outline for `&.cm-focused`.
    pub fn focus_outline(stroke: FocusOutlineStroke) -> Self {
        Self::FocusOutline(FocusOutlineDeclaration {
            id: declaration_id(),
            stroke,
        })
    }
}

fn declaration_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("view paint identities exhausted")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaintLayer {
    View(ViewPaint),
    /// Position of the next input in the syntax layer facet. The syntax
    /// definition remains in that facet because View does not depend on Language.
    Syntax,
}

pub static PAINT_LAYERS: LazyLock<Facet<PaintLayer, Vec<PaintLayer>>> =
    LazyLock::new(Facet::collect);

pub mod utf16 {
    use super::{LazyLock, PaintLayer};
    use codemirror_state::utf16::Facet;

    pub static PAINT_LAYERS: LazyLock<Facet<PaintLayer, Vec<PaintLayer>>> =
        LazyLock::new(Facet::collect);
}

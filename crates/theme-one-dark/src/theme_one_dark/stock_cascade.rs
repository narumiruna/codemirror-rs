use std::sync::Arc;

use codemirror_view::view::stock_paint::{
    BasePaint, PAINT_LAYERS, PaintLayer, PaintProperty, ViewPaint,
};

use crate::{
    EditorState, Extension,
    language::{
        HighlightLayer, HighlightPaintRoot, PaintModule,
        language::brackets::FocusedBracketBackgrounds,
    },
};

use super::{
    Color, EditorSurfaceColors, FramedSurfaceStyle, MatchOutline, MatchPaint, MatchPaintRole,
    ONE_DARK_THEME, Stroke, ViewColorProperty, ViewColorRole, install::tooltip_base, rgb,
    view_colors::ViewColors,
};

const FOLD_BORDER_COLOR: Color = rgb(0xdddddd);

const FOLD_STOCK: FramedSurfaceStyle = FramedSurfaceStyle {
    foreground: rgb(0x888888),
    background: rgb(0xeeeeee),
    border: Some(Stroke {
        width_px: 1,
        color: FOLD_BORDER_COLOR,
    }),
};
pub(super) const SELECTION_MATCH_BACKGROUND: Color = Color::from_rgba32(0x99ff_7780);

pub(super) fn find_background(dark: bool, selected: bool) -> Color {
    Color::from_rgba32(match (dark, selected) {
        (false, false) => 0xffff_0054,
        (false, true) => 0xff6a_0054,
        (true, false) => 0x00ff_ff8a,
        (true, true) => 0xff00_ff8a,
    })
}

pub(super) fn completion_background(dark: bool, disabled: bool) -> Color {
    rgb(match (dark, disabled) {
        (false, false) => 0x1177cc,
        (false, true) => 0x777777,
        (true, false) => 0x334477,
        (true, true) => 0x444444,
    })
}

pub(super) fn declaration(property: PaintProperty, color: Color) -> Extension {
    PAINT_LAYERS.of(color_layer(property, color))
}

pub(super) fn color_layer(property: PaintProperty, color: Color) -> PaintLayer {
    PaintLayer::View(ViewPaint::color(property, color.rgba32()))
}

pub(super) fn surface_layers(colors: EditorSurfaceColors) -> impl Iterator<Item = PaintLayer> {
    [
        (PaintProperty::EditorFill, colors.background),
        (PaintProperty::EditorText, colors.foreground),
    ]
    .into_iter()
    .filter_map(|(property, color)| Some(color_layer(property, color?)))
}

pub(super) fn layers(state: &EditorState) -> Arc<Vec<PaintLayer>> {
    state
        .context()
        .facet(&PAINT_LAYERS)
        .expect("static paint facet")
}

pub(super) struct PaintConfiguration {
    pub paint: Arc<Vec<PaintLayer>>,
    pub syntax: Arc<Vec<HighlightLayer<'static>>>,
}

impl PaintConfiguration {
    pub fn mount(&self, root: &mut HighlightPaintRoot<'static>) {
        root.mount_modules(&self.modules());
    }

    pub fn update(&self, root: &mut HighlightPaintRoot<'static>, previous: &Self) {
        if !Arc::ptr_eq(&self.paint, &previous.paint)
            || !Arc::ptr_eq(&self.syntax, &previous.syntax)
        {
            root.update_modules(&previous.modules(), &self.modules());
        }
    }

    fn modules(&self) -> Vec<PaintModule<'static>> {
        let mut syntax = self.syntax.iter().copied();
        // Each syntax registration contributes one marker at the same rank as
        // its layer. Consume it even when the layer itself has no mounted module.
        let modules = self
            .paint
            .iter()
            .filter_map(|layer| match *layer {
                PaintLayer::View(view) => Some(PaintModule::View(view)),
                PaintLayer::Syntax => {
                    PaintModule::syntax(syntax.next().expect("syntax layer for marker"))
                }
            })
            .collect();
        debug_assert!(syntax.next().is_none());
        modules
    }
}

pub(super) fn local_view(paint: &[PaintLayer]) -> impl Iterator<Item = ViewPaint> + Clone + '_ {
    paint.iter().filter_map(|layer| match *layer {
        PaintLayer::View(view) => Some(view),
        PaintLayer::Syntax => None,
    })
}

pub(super) fn shared_view<'a>(
    root: &'a HighlightPaintRoot<'_>,
    paint: &'a [PaintLayer],
) -> impl Iterator<Item = ViewPaint> + Clone + 'a {
    root.view_modules().filter(|&view| {
        matches!(view, ViewPaint::Base(_)) || paint.contains(&PaintLayer::View(view))
    })
}

// Fall back to local declarations when the editor's modules are not mounted.
pub(super) fn mounted_view<'a>(
    root: &'a HighlightPaintRoot<'_>,
    paint: &'a [PaintLayer],
) -> impl Iterator<Item = ViewPaint> + Clone + 'a {
    shared_view(root, paint).chain(local_view(paint))
}

pub(super) fn editor_surface(
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> EditorSurfaceColors {
    EditorSurfaceColors {
        background: color_from(paint.clone(), PaintProperty::EditorFill, None),
        foreground: color_from(paint, PaintProperty::EditorText, None),
    }
}

fn one_dark_color(property: PaintProperty) -> Option<Color> {
    use PaintProperty::*;
    let theme = ONE_DARK_THEME;
    Some(match property {
        EditorFill => theme.editor.background,
        EditorText => theme.editor.foreground,
        ContentCaret => theme.caret,
        CursorLeft => theme.cursor,
        DropCursorLeft => theme.drop_cursor,
        SelectionFill | FocusedSelectionFill | NativeSelectionFill => theme.selection,
        PanelFill => theme.panels.background,
        PanelText => theme.panels.foreground,
        TopPanelBottom => theme.panels.top_border.color,
        BottomPanelTop => theme.panels.bottom_border.color,
        ActiveLineFill => theme.active_line,
        FoldFill => theme.fold_placeholder.background,
        FoldText => theme.fold_placeholder.foreground,
        FindFill => theme.search_match.background,
        SelectedFindFill => theme.selected_search_match.background,
        SelectionMatchFill => theme.selection_match,
        FocusedMatchingBracketFill => theme.matching_bracket,
        FocusedNonmatchingBracketFill => theme.nonmatching_bracket,
        TooltipFill => theme.tooltip.background,
        ArrowBeforeTop => theme.tooltip.arrow_before.top,
        ArrowBeforeBottom => theme.tooltip.arrow_before.bottom,
        ArrowAfterTop => theme.tooltip.arrow_after.top,
        ArrowAfterBottom => theme.tooltip.arrow_after.bottom,
        CompletionFill => theme.selected_completion.background,
        CompletionText => theme.selected_completion.foreground,
        ActiveLineGutterFill => theme.active_line_gutter,
        GutterFill => theme.gutters.background,
        GutterText => theme.gutters.foreground,
        _ => return None,
    })
}

pub(super) fn view_property(
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<PaintProperty> {
    use PaintProperty::*;
    use ViewColorProperty::*;
    use ViewColorRole::*;
    Some(match (role, property) {
        (Editor, Background) => EditorFill,
        (Editor, Foreground) => EditorText,
        (Content, Caret) => ContentCaret,
        (Cursor, BorderLeft) => CursorLeft,
        (DropCursor, BorderLeft) => DropCursorLeft,
        (Selection, Background) => SelectionFill,
        (FocusedSelection, Background) => FocusedSelectionFill,
        (NativeSelection, Background) => NativeSelectionFill,
        (Panel, Background) => PanelFill,
        (Panel, Foreground) => PanelText,
        (TopPanel, Foreground) => TopPanelText,
        (TopPanel, Background) => TopPanelFill,
        (TopPanel, BorderBottom) => TopPanelBottom,
        (BottomPanel, Foreground) => BottomPanelText,
        (BottomPanel, Background) => BottomPanelFill,
        (BottomPanel, BorderTop) => BottomPanelTop,
        (ActiveLine, Background) => ActiveLineFill,
        (FoldPlaceholder, Background) => FoldFill,
        (FoldPlaceholder, Foreground) => FoldText,
        (FoldPlaceholder, BorderTop) => FoldTop,
        (FoldPlaceholder, BorderRight) => FoldRight,
        (FoldPlaceholder, BorderBottom) => FoldBottom,
        (FoldPlaceholder, BorderLeft) => FoldLeft,
        (Tooltip, Background) => TooltipFill,
        (Tooltip, Foreground) => TooltipText,
        (Tooltip, BorderTop) => TooltipTop,
        (Tooltip, BorderRight) => TooltipRight,
        (Tooltip, BorderBottom) => TooltipBottom,
        (Tooltip, BorderLeft) => TooltipLeft,
        (TooltipArrowBefore, BorderTop) => ArrowBeforeTop,
        (TooltipArrowBefore, BorderBottom) => ArrowBeforeBottom,
        (TooltipArrowAfter, BorderTop) => ArrowAfterTop,
        (TooltipArrowAfter, BorderBottom) => ArrowAfterBottom,
        (SelectedCompletion, Background) => CompletionFill,
        (SelectedCompletion, Foreground) => CompletionText,
        (ActiveLineGutter, Background) => ActiveLineGutterFill,
        (ActiveLineGutter, Foreground) => ActiveLineGutterText,
        (Gutter, Background) => GutterFill,
        (Gutter, Foreground) => GutterText,
        (Gutter, BorderLeft) => GutterLeft,
        (Gutter, BorderRight) => GutterRight,
        _ => return None,
    })
}

pub(super) fn declared_color(
    local: &ViewColors,
    paint: impl Iterator<Item = ViewPaint> + Clone,
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<Color> {
    use ViewColorRole::*;
    let exact = |role| match view_property(role, property) {
        Some(key) => color_from(paint.clone(), key, None),
        None => local.exact(role, property),
    };
    let base = match role {
        FocusedSelection => Some(Selection),
        TopPanel | BottomPanel => Some(Panel),
        _ => None,
    };
    exact(role).or_else(|| exact(base?))
}

pub(super) fn view_color(
    paint: impl Iterator<Item = ViewPaint>,
    dark: bool,
    property: PaintProperty,
    disabled: bool,
) -> Option<Color> {
    use PaintProperty::*;
    let (base, stock) = match property {
        FoldFill | FoldText | FoldTop | FoldRight | FoldBottom | FoldLeft => {
            return Some(fold_color(paint, property));
        }
        TooltipFill => (BasePaint::Tooltip, Some(tooltip_base(dark).background)),
        TooltipText => (BasePaint::Tooltip, dark.then_some(rgb(0xffffff))),
        TooltipTop | TooltipRight | TooltipBottom | TooltipLeft => (
            BasePaint::Tooltip,
            tooltip_base(dark).border.map(|stroke| stroke.color),
        ),
        ArrowBeforeTop => (
            BasePaint::Tooltip,
            Some(tooltip_base(dark).arrow_before.top),
        ),
        ArrowBeforeBottom => (
            BasePaint::Tooltip,
            Some(tooltip_base(dark).arrow_before.bottom),
        ),
        ArrowAfterTop => (BasePaint::Tooltip, Some(tooltip_base(dark).arrow_after.top)),
        ArrowAfterBottom => (
            BasePaint::Tooltip,
            Some(tooltip_base(dark).arrow_after.bottom),
        ),
        CompletionFill => (
            BasePaint::Completion,
            Some(completion_background(dark, disabled)),
        ),
        CompletionText => (BasePaint::Completion, Some(rgb(0xffffff))),
        _ => return color_from(paint, property, None),
    };
    color_from(paint, property, stock.map(|value| (base, value)))
}

pub(super) fn color_from(
    mut paint: impl Iterator<Item = ViewPaint>,
    property: PaintProperty,
    stock: Option<(BasePaint, Color)>,
) -> Option<Color> {
    paint.find_map(|module| match module {
        ViewPaint::OneDark => one_dark_color(property),
        ViewPaint::Color(color) if color.property == property => {
            Some(Color::from_rgba32(color.rgba))
        }
        ViewPaint::Base(role) => stock
            .filter(|&(base, _)| role == base)
            .map(|(_, color)| color),
        _ => None,
    })
}

pub(super) fn bracket_role(role: MatchPaintRole) -> Option<(bool, bool)> {
    use MatchPaintRole::*;
    Some(match role {
        MatchingBracket => (true, false),
        NonmatchingBracket => (false, false),
        FocusedMatchingBracket => (true, true),
        FocusedNonmatchingBracket => (false, true),
        _ => return None,
    })
}

pub(super) fn match_layers(
    role: MatchPaintRole,
    paint: MatchPaint,
) -> impl Iterator<Item = PaintLayer> {
    use MatchPaintRole::*;
    let property = match role {
        SearchMatch => PaintProperty::FindFill,
        SelectedSearchMatch => PaintProperty::SelectedFindFill,
        SelectionMatch => PaintProperty::SelectionMatchFill,
        _ => {
            let (matched, focused) = bracket_role(role).unwrap();
            bracket_fill_property(matched, focused)
        }
    };
    let fill = paint.background.map(|color| color_layer(property, color));
    let outline = paint.outline.map(|outline| {
        let stroke = match outline {
            MatchOutline::Hidden => None,
            MatchOutline::Solid(stroke) => Some((stroke.width_px, stroke.color.rgba32())),
        };
        PaintLayer::View(match role {
            SearchMatch | SelectedSearchMatch => {
                ViewPaint::find_outline(role == SelectedSearchMatch, stroke)
            }
            SelectionMatch => ViewPaint::selection_match_outline(stroke),
            _ => {
                let (matched, focused) = bracket_role(role).unwrap();
                ViewPaint::bracket_outline(matched, focused, stroke)
            }
        })
    });
    fill.into_iter().chain(outline)
}

fn bracket_fill_property(matched: bool, focused: bool) -> PaintProperty {
    match (matched, focused) {
        (true, false) => PaintProperty::MatchingBracketFill,
        (false, false) => PaintProperty::NonmatchingBracketFill,
        (true, true) => PaintProperty::FocusedMatchingBracketFill,
        (false, true) => PaintProperty::FocusedNonmatchingBracketFill,
    }
}

pub(super) fn find_paint(
    modules: impl Iterator<Item = ViewPaint> + Clone,
    selected: bool,
    base: Option<Color>,
) -> MatchPaint {
    // The selected compound selector is more specific than either base rule.
    let specific = if selected {
        color_from(modules.clone(), PaintProperty::SelectedFindFill, None)
    } else {
        None
    };
    MatchPaint {
        outline: find_outline(modules.clone(), selected),
        background: specific.or_else(|| {
            color_from(
                modules,
                PaintProperty::FindFill,
                base.map(|c| (BasePaint::Find, c)),
            )
        }),
    }
}

pub(super) fn selection_paint(
    modules: impl Iterator<Item = ViewPaint> + Clone,
    base: Option<Color>,
) -> MatchPaint {
    MatchPaint {
        outline: selection_match_outline(modules.clone()),
        background: color_from(
            modules,
            PaintProperty::SelectionMatchFill,
            base.map(|c| (BasePaint::SelectionMatch, c)),
        ),
    }
}

pub(super) fn bracket_background(
    modules: impl Iterator<Item = ViewPaint> + Clone,
    matched: bool,
    focused: bool,
    local_focused: Option<Color>,
) -> Option<Color> {
    let general = || color_from(modules.clone(), bracket_fill_property(matched, false), None);
    if !focused {
        return general();
    }
    let stock = FocusedBracketBackgrounds::STOCK.get(matched);
    color_from(
        modules.clone(),
        bracket_fill_property(matched, true),
        stock.map(|c| (BasePaint::Brackets, c)),
    )
    .or(local_focused)
    .or_else(general)
}

fn find_outline(
    paint: impl Iterator<Item = ViewPaint> + Clone,
    selected: bool,
) -> Option<MatchOutline> {
    if selected && let Some(outline) = find_outline_at(paint.clone(), true) {
        return Some(outline);
    }
    find_outline_at(paint, false)
}

fn find_outline_at(
    mut paint: impl Iterator<Item = ViewPaint>,
    selected: bool,
) -> Option<MatchOutline> {
    paint.find_map(|module| match module {
        ViewPaint::FindOutline(rule) if rule.selected == selected => Some(outline(rule.stroke)),
        ViewPaint::OneDark if !selected => {
            Some(MatchOutline::Solid(ONE_DARK_THEME.search_match.outline))
        }
        _ => None,
    })
}

fn selection_match_outline(mut paint: impl Iterator<Item = ViewPaint>) -> Option<MatchOutline> {
    paint.find_map(|module| match module {
        ViewPaint::SelectionMatchOutline(rule) => Some(outline(rule.stroke)),
        _ => None,
    })
}

pub(super) fn bracket_outline(
    paint: impl Iterator<Item = ViewPaint> + Clone,
    matched: bool,
    focused: bool,
) -> Option<MatchOutline> {
    let at_focus = |focus| {
        paint.clone().find_map(|module| match module {
            ViewPaint::BracketOutline(rule) if rule.matched == matched && rule.focused == focus => {
                Some(outline(rule.stroke))
            }
            _ => None,
        })
    };
    if focused && let Some(outline) = at_focus(true) {
        return Some(outline);
    }
    at_focus(false)
}

fn outline(stroke: Option<(u8, u32)>) -> MatchOutline {
    stroke.map_or(MatchOutline::Hidden, |(width_px, rgba)| {
        MatchOutline::Solid(Stroke {
            width_px,
            color: Color::from_rgba32(rgba),
        })
    })
}

pub(super) fn fold_color(paint: impl Iterator<Item = ViewPaint>, property: PaintProperty) -> Color {
    use PaintProperty::*;
    let fallback = match property {
        FoldFill => FOLD_STOCK.background,
        FoldText => FOLD_STOCK.foreground,
        FoldTop | FoldRight | FoldBottom | FoldLeft => FOLD_BORDER_COLOR,
        _ => unreachable!("not a fold property"),
    };
    color_from(paint, property, Some((BasePaint::Fold, fallback))).unwrap_or(fallback)
}

pub(super) fn fold_style(paint: impl Iterator<Item = ViewPaint> + Clone) -> FramedSurfaceStyle {
    let border = paint
        .clone()
        .find_map(|module| match module {
            ViewPaint::Base(BasePaint::Fold) => Some(FOLD_STOCK.border),
            ViewPaint::OneDark => Some(None),
            _ => None,
        })
        .unwrap_or(FOLD_STOCK.border);
    FramedSurfaceStyle {
        foreground: fold_color(paint.clone(), PaintProperty::FoldText),
        background: fold_color(paint, PaintProperty::FoldFill),
        border,
    }
}

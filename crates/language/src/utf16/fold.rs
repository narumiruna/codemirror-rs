use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::utf16::{EditorState, Extension, Facet};

mod commands;
mod gutter;
mod state;

pub use commands::{
    FoldCommand, fold_all, fold_code, fold_keymap, toggle_fold, unfold_all, unfold_code,
};
pub use gutter::{
    FOLD_GUTTER_CLASS, FoldGutterConfig, FoldGutterMarker, FoldGutterProjection, FoldGutterRow,
    FoldGutterState, FoldMarkerFormatter, fold_gutter, fold_gutter_projection,
    fold_gutter_projection_for_blocks, plan_fold_gutter_click,
};
pub use state::{
    Fold, code_folding, fold_effect, fold_json, fold_state, folded_ranges, unfold_effect,
};

type Service = Arc<dyn Fn(&EditorState, Range<usize>) -> Option<Range<usize>> + Send + Sync>;
static SERVICES: LazyLock<Facet<Service, Vec<Service>>> = LazyLock::new(Facet::collect);

type SyntaxProvider = Arc<dyn Fn(&EditorState) -> Option<Arc<dyn FoldSyntax>> + Send + Sync>;
static SYNTAX: LazyLock<Facet<SyntaxProvider, Vec<SyntaxProvider>>> = LazyLock::new(Facet::collect);

/// Folding rules on a current lossless syntax snapshot.
pub trait FoldSyntax: Send + Sync {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>>;
}

/// Run a fold service before syntax rules. `None` defers to the next source.
pub fn fold_service(
    service: impl Fn(&EditorState, Range<usize>) -> Option<Range<usize>> + Send + Sync + 'static,
) -> Extension {
    SERVICES.of(Arc::new(service))
}

/// Supply current syntax for fold queries. Use the first available snapshot.
pub fn fold_syntax_provider(
    provider: impl Fn(&EditorState) -> Option<Arc<dyn FoldSyntax>> + Send + Sync + 'static,
) -> Extension {
    SYNTAX.of(Arc::new(provider))
}

/// Ask configured services, then the installed syntax, for a fold range.
/// Positions count exact UTF-16 units. Reject invalid input and output bounds.
pub fn foldable(state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
    let valid = |range: &Range<usize>| range.start <= range.end && range.end <= state.text().len();
    if !valid(&line) {
        return None;
    }
    state
        .facet(&SERVICES)
        .expect("typed unit fold services")
        .iter()
        .find_map(|service| service(state, line.clone()))
        .or_else(|| {
            state
                .facet(&SYNTAX)
                .expect("typed unit fold syntax providers")
                .iter()
                .find_map(|provider| provider(state))?
                .foldable(state, line)
        })
        .filter(|range| range.start < range.end && valid(range))
}

// Stock findFold includes folds that start before the block or touch an
// endpoint. For ties at the earliest start, keep the first layer visited.
fn find_fold(state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
    let mut found: Option<Range<usize>> = None;
    folded_ranges(state).between(line.start, line.end, |fold| {
        if found
            .as_ref()
            .is_none_or(|earliest| fold.from < earliest.start)
        {
            found = Some(fold.from..fold.to);
        }
        true
    });
    found
}

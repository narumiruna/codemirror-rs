//! Bracket feedback from `@codemirror/language` 6.13.1.
//! See `docs/licenses/codemirror-language.txt`.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    ConfigurationError, EditError, RangeValue,
    utf16::{EditorState, Extension, Facet, StateField, UnitRange},
};
use codemirror_view::view::utf16::{
    EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
    decorations::{Decoration, DecorationSet, MarkDecoration},
};

use super::{BracketConfig, BracketMatch, bracket_near};

/// Return marks for one match in the current state. Ranges count UTF-16 units.
pub type BracketMatchRender =
    Arc<dyn Fn(&BracketMatch, &EditorState) -> Vec<UnitRange<MarkDecoration>> + Send + Sync>;

/// Optional inputs to [`bracket_matching`]. Explicit values for the same
/// option must agree. Render callbacks agree only if they share an `Arc`.
#[derive(Clone, Default)]
pub struct BracketMatchingOptions {
    pub after_cursor: Option<bool>,
    pub brackets: Option<Arc<[u16]>>,
    pub max_scan_distance: Option<usize>,
    pub render_match: Option<BracketMatchRender>,
}

fn combine<T: Clone>(
    target: &mut Option<T>,
    input: &Option<T>,
    equal: impl FnOnce(&T, &T) -> bool,
) -> Result<(), ConfigurationError> {
    if let Some(input) = input {
        if target.as_ref().is_some_and(|old| !equal(old, input)) {
            return Err(ConfigurationError::InvalidFieldData);
        }
        *target = Some(input.clone());
    }
    Ok(())
}

type CombinedOptions = Result<BracketMatchingOptions, ConfigurationError>;
static OPTIONS: LazyLock<Facet<BracketMatchingOptions, CombinedOptions>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&BracketMatchingOptions]| {
        let mut options = BracketMatchingOptions::default();
        for input in inputs {
            combine(
                &mut options.after_cursor,
                &input.after_cursor,
                PartialEq::eq,
            )?;
            combine(&mut options.brackets, &input.brackets, PartialEq::eq)?;
            combine(
                &mut options.max_scan_distance,
                &input.max_scan_distance,
                PartialEq::eq,
            )?;
            combine(&mut options.render_match, &input.render_match, Arc::ptr_eq)?;
        }
        Ok(options)
    })
});
static INSTALLED: LazyLock<StateField<BracketMatchingOptions>> = LazyLock::new(|| {
    StateField::new(
        |state| state.facet(&OPTIONS)?.as_ref().clone(),
        |_, update| update.state().facet(&OPTIONS)?.as_ref().clone(),
    )
});

struct BracketMarks(DecorationSet);

static PLUGIN: LazyLock<ViewPluginType<(), BracketMarks>> =
    LazyLock::new(|| ViewPluginType::define(|context, _| marks(context.state).map(BracketMarks)));
static PLUGIN_EXTENSION: LazyLock<Extension> = LazyLock::new(|| PLUGIN.of(()));

impl ViewPlugin for BracketMarks {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        if update.doc_changed() || update.selection_set() {
            self.0 = marks(update.state())?;
        }
        Ok(())
    }
}

/// Install bracket feedback. One plugin serves all compatible registrations.
/// It reads the active syntax provider, or scans plain text if there is none.
/// It recomputes on document changes and explicit selection updates, not on
/// layout or config-only updates. The host paints and handles composition.
pub fn bracket_matching(options: BracketMatchingOptions) -> Extension {
    Extension::group([
        OPTIONS.of(options),
        (&*INSTALLED).into(),
        PLUGIN_EXTENSION.clone(),
        codemirror_view::view::stock_paint::BasePaint::Brackets.extension_utf16(),
    ])
}

/// Read the installed view plugin's marks, in document order. Absent or
/// disabled plugins return `None`. This query does not run a new match.
pub fn bracket_decorations(view: &EditorView) -> Option<&DecorationSet> {
    view.plugin(&PLUGIN).map(|plugin| &plugin.0)
}

fn marks(state: &EditorState) -> Result<DecorationSet, ViewException> {
    compute_marks(state).map_err(|error| ViewException::new(format!("bracket matching: {error:?}")))
}

fn compute_marks(state: &EditorState) -> Result<DecorationSet, EditError> {
    let Some(options) = state.field(&INSTALLED)? else {
        return Ok(DecorationSet::empty());
    };
    let config = BracketConfig {
        after_cursor: options.after_cursor.unwrap_or(true),
        brackets: options.brackets.as_deref().unwrap_or_default(),
        max_scan_distance: options.max_scan_distance.unwrap_or(0),
    };
    let mut result = Vec::new();
    for range in state
        .selection()
        .ranges()
        .iter()
        .filter(|range| range.is_empty())
    {
        let Some(found) = bracket_near(state, range.head(), config)? else {
            continue;
        };
        if let Some(render) = &options.render_match {
            result.extend(
                render(&found, state)
                    .into_iter()
                    .map(|mark| Decoration::mark(mark.value).range(mark.from, mark.to)),
            );
        } else {
            let class = if found.matched {
                "cm-matchingBracket"
            } else {
                "cm-nonmatchingBracket"
            };
            let mark = Decoration::mark(MarkDecoration::new(class));
            result.extend(
                std::iter::once(found.start)
                    .chain(found.end)
                    .map(|span| mark.clone().range(span.start, span.end)),
            );
        }
    }
    DecorationSet::new(state.text(), result, true).map_err(|_| EditError::InvalidRange)
}

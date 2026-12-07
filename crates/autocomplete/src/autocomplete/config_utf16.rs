use super::utf16::{Completion, CompletionSourceConfig, MatchMode};
use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Extension, Facet},
};
use std::{
    cmp::Ordering,
    sync::{Arc, LazyLock},
    time::Duration,
};

/// Optional fields for installing or reconfiguring query behavior. Missing
/// fields keep the driver's defaults. Distinct explicit values conflict,
/// except that `filter_strict` combines with logical OR.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompletionBehavior {
    pub activate_on_typing: Option<bool>,
    pub activate_on_typing_delay: Option<Duration>,
    pub select_on_open: Option<bool>,
    pub filter_strict: Option<bool>,
}
impl CompletionBehavior {
    pub fn extension(self) -> Extension {
        BEHAVIOR.of(self)
    }
}
fn one<T: Copy + Eq>(mut values: impl Iterator<Item = T>) -> Result<Option<T>, ConfigurationError> {
    let first = values.next();
    if values.all(|v| Some(v) == first) {
        Ok(first)
    } else {
        Err(ConfigurationError::InvalidFieldData)
    }
}
static BEHAVIOR: LazyLock<
    Facet<CompletionBehavior, Result<CompletionBehavior, ConfigurationError>>,
> = LazyLock::new(|| {
    Facet::define(
        |inputs: &[&CompletionBehavior]| {
            Ok(CompletionBehavior {
                activate_on_typing: one(inputs.iter().filter_map(|c| c.activate_on_typing))?,
                activate_on_typing_delay: one(inputs
                    .iter()
                    .filter_map(|c| c.activate_on_typing_delay))?,
                select_on_open: one(inputs.iter().filter_map(|c| c.select_on_open))?,
                filter_strict: inputs
                    .iter()
                    .filter_map(|c| c.filter_strict)
                    .reduce(|a, b| a || b),
            })
        },
        |o| {
            o.compare(PartialEq::eq);
        },
    )
});

pub(super) fn apply(
    state: &EditorState,
    mut source: CompletionSourceConfig,
) -> Result<CompletionSourceConfig, ConfigurationError> {
    let c = (*state.facet(&BEHAVIOR)?)?;
    if let Some(v) = c.activate_on_typing {
        source.activate_on_typing = v;
    }
    if let Some(v) = c.activate_on_typing_delay {
        source.typing_delay = v;
    }
    if let Some(v) = c.select_on_open {
        source.select_on_open = v;
    }
    if let Some(v) = c.filter_strict {
        source.match_mode = if v {
            MatchMode::Strict
        } else {
            MatchMode::Fuzzy
        };
    }
    Ok(source)
}

type Compare = Arc<dyn Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync>;
static COMPARISON: LazyLock<Facet<Compare, Vec<Compare>>> = LazyLock::new(Facet::collect);
/// Use a state-installed tie comparator. Reuse the same extension when
/// configuring multiple compartments with the same comparator.
pub fn compare_completion_ties(
    compare: impl Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync + 'static,
) -> Extension {
    COMPARISON.of(Arc::new(compare))
}
pub(super) fn comparator(state: &EditorState) -> Result<Option<Compare>, ConfigurationError> {
    let list = state.facet(&COMPARISON)?;
    let Some(first) = list.first() else {
        return Ok(None);
    };
    if list.iter().all(|c| Arc::ptr_eq(c, first)) {
        Ok(Some(first.clone()))
    } else {
        Err(ConfigurationError::InvalidFieldData)
    }
}

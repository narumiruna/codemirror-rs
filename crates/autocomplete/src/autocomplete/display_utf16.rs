use std::{num::NonZeroUsize, sync::LazyLock};

use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Extension, Facet},
};

/// Settings shared by the installed source session and its native tooltip.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompletionDisplay {
    pub max_rendered_options: Option<NonZeroUsize>,
    pub above_cursor: Option<bool>,
    pub icons: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DisplaySettings {
    pub max_rendered_options: NonZeroUsize,
    pub above_cursor: bool,
    pub icons: bool,
}

static DISPLAY: LazyLock<Facet<CompletionDisplay, Result<DisplaySettings, ConfigurationError>>> =
    LazyLock::new(|| {
        Facet::define(
            |inputs: &[&CompletionDisplay]| {
                fn one<T: Copy + Eq>(
                    mut values: impl Iterator<Item = T>,
                    default: T,
                ) -> Result<T, ConfigurationError> {
                    let first = values.next().unwrap_or(default);
                    values
                        .all(|v| v == first)
                        .then_some(first)
                        .ok_or(ConfigurationError::InvalidFieldData)
                }
                Ok(DisplaySettings {
                    max_rendered_options: one(
                        inputs.iter().filter_map(|c| c.max_rendered_options),
                        NonZeroUsize::new(100).unwrap(),
                    )?,
                    above_cursor: one(inputs.iter().filter_map(|c| c.above_cursor), false)?,
                    icons: inputs.iter().all(|c| c.icons != Some(false)),
                })
            },
            |o| {
                o.compare(PartialEq::eq);
            },
        )
    });

impl CompletionDisplay {
    pub fn extension(self) -> Extension {
        DISPLAY.of(self)
    }
}

pub fn display_settings(state: &EditorState) -> Result<DisplaySettings, ConfigurationError> {
    *state.facet(&DISPLAY)?
}

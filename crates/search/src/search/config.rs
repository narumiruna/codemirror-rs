use super::SearchOptions;
use codemirror_state::ConfigurationError;

/// Search defaults. Only explicit values participate in configuration merging.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SearchConfig {
    pub case_sensitive: Option<bool>,
    pub whole_word: Option<bool>,
    pub regexp: Option<bool>,
    pub literal: Option<bool>,
}

impl From<SearchOptions> for SearchConfig {
    fn from(options: SearchOptions) -> Self {
        Self {
            case_sensitive: Some(options.case_sensitive),
            whole_word: Some(options.whole_word),
            regexp: Some(options.regexp),
            literal: Some(options.literal),
        }
    }
}

pub(super) fn merge<T: Copy + Default + PartialEq>(
    mut values: impl Iterator<Item = T>,
) -> Result<T, ConfigurationError> {
    let first = values.next().unwrap_or_default();
    if values.all(|value| value == first) {
        Ok(first)
    } else {
        Err(ConfigurationError::InvalidFieldData)
    }
}

pub(super) fn options(inputs: &[&SearchConfig]) -> Result<SearchOptions, ConfigurationError> {
    Ok(SearchOptions {
        case_sensitive: merge(inputs.iter().filter_map(|v| v.case_sensitive))?,
        whole_word: merge(inputs.iter().filter_map(|v| v.whole_word))?,
        regexp: merge(inputs.iter().filter_map(|v| v.regexp))?,
        literal: merge(inputs.iter().filter_map(|v| v.literal))?,
    })
}

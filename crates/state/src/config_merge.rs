use std::collections::BTreeMap;

/// Combine ordered configuration entries, then fill missing values from defaults.
/// `None` is undefined. Equal values do not call the combiner. For two different
/// defined values, the combiner returns `Some(value)` to set the result, or
/// `None` if the field does not permit a merge. `Some(None)` resets the field.
///
/// The result uses native key order and value equality. It has no inherited
/// properties. On a conflict, return the first conflicting field name.
pub fn combine_config<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a str, Option<T>)]],
    defaults: &[(&'a str, Option<T>)],
    combine: impl FnMut(&str, &T, &T) -> Option<Option<T>>,
) -> Result<BTreeMap<&'a str, Option<T>>, &'a str> {
    merge(configs, defaults, combine)
}

/// Like [`combine_config`], with field names in exact UTF-16 units. Keys can
/// contain isolated surrogates. Neither object inheritance nor JavaScript
/// property enumeration order is applied to the input lists or output map.
pub fn combine_config_units<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a [u16], Option<T>)]],
    defaults: &[(&'a [u16], Option<T>)],
    combine: impl FnMut(&[u16], &T, &T) -> Option<Option<T>>,
) -> Result<BTreeMap<&'a [u16], Option<T>>, &'a [u16]> {
    merge(configs, defaults, combine)
}

fn merge<'a, K: Ord + ?Sized, T: Clone + PartialEq>(
    configs: &[&[(&'a K, Option<T>)]],
    defaults: &[(&'a K, Option<T>)],
    mut combine: impl FnMut(&K, &T, &T) -> Option<Option<T>>,
) -> Result<BTreeMap<&'a K, Option<T>>, &'a K> {
    let mut result: BTreeMap<&K, Option<T>> = BTreeMap::new();
    for (key, value) in configs.iter().flat_map(|entries| entries.iter()) {
        let current = result.entry(key).or_default();
        match (&*current, value) {
            (None, _) => *current = value.clone(),
            (Some(first), Some(next)) if first != next => {
                *current = combine(key, first, next).ok_or(*key)?;
            }
            _ => {}
        }
    }
    for (key, value) in defaults {
        let current = result.entry(key).or_default();
        if current.is_none() {
            *current = value.clone();
        }
    }
    Ok(result)
}

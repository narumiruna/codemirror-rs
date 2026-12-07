use std::collections::BTreeMap;

mod host;
mod object;
pub use host::{
    ConfigIterableHost, ConfigMergeHost, combine_config_iter_with_host, combine_config_with_host,
};
pub use object::{
    ConfigMergeError, ConfigObject, ConfigReadHost, ConfigSymbol, ConfigValue, LiveConfigObject,
    OrdinaryConfigHost, combine_config_objects, combine_config_try_values, combine_config_values,
};

// The string properties of an unmodified Object.prototype are not enumerable.
const PROTOTYPE_NAMES: &[&str] = &[
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

fn prototype_name(key: &[u16]) -> Option<&'static str> {
    PROTOTYPE_NAMES
        .iter()
        .copied()
        .find(|name| name.len() == key.len() && name.encode_utf16().eq(key.iter().copied()))
}

type Entries<K, T> = Vec<(K, Option<T>)>;

/// Combine configuration fields, then fill undefined fields from defaults.
/// `None` is undefined. Equal values do not call the combiner. For two different
/// defined values, the combiner returns `Some(value)` to set the result, or
/// `None` if the field does not permit a merge. `Some(None)` resets the field.
///
/// Inputs describe own properties. As with `Object.fromEntries`, a repeated
/// field in one input keeps its first position and last value. Array-index keys
/// are visited first, in numeric order. Values use Rust equality. Defaults and
/// undefined inputs do not shadow Object.prototype. A defined input under one
/// of its names returns a conflict: `T` cannot supply the inherited object to
/// the combiner. Use [`combine_config_objects`] for those callbacks, identity
/// comparisons, prototype changes, or inherited defaults. This map contains
/// only own properties, in native key order.
pub fn combine_config<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a str, Option<T>)]],
    defaults: &[(&'a str, Option<T>)],
    combine: impl FnMut(&str, &T, &T) -> Option<Option<T>>,
) -> Result<BTreeMap<&'a str, Option<T>>, &'a str> {
    Ok(combine_config_entries(configs, defaults, combine)?
        .into_iter()
        .collect())
}

/// Like [`combine_config`], returning entries in ECMAScript own-key order.
pub fn combine_config_entries<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a str, Option<T>)]],
    defaults: &[(&'a str, Option<T>)],
    combine: impl FnMut(&str, &T, &T) -> Option<Option<T>>,
) -> Result<Entries<&'a str, T>, &'a str> {
    merge(
        configs,
        defaults,
        combine,
        |key| array_index(key.bytes()),
        |key| PROTOTYPE_NAMES.contains(&key),
    )
}

/// Like [`combine_config`], with field names in exact UTF-16 units.
pub fn combine_config_units<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a [u16], Option<T>)]],
    defaults: &[(&'a [u16], Option<T>)],
    combine: impl FnMut(&[u16], &T, &T) -> Option<Option<T>>,
) -> Result<BTreeMap<&'a [u16], Option<T>>, &'a [u16]> {
    Ok(combine_config_unit_entries(configs, defaults, combine)?
        .into_iter()
        .collect())
}

/// Like [`combine_config_entries`], with field names in exact UTF-16 units.
pub fn combine_config_unit_entries<'a, T: Clone + PartialEq>(
    configs: &[&[(&'a [u16], Option<T>)]],
    defaults: &[(&'a [u16], Option<T>)],
    combine: impl FnMut(&[u16], &T, &T) -> Option<Option<T>>,
) -> Result<Entries<&'a [u16], T>, &'a [u16]> {
    merge(
        configs,
        defaults,
        combine,
        |key| array_index(key.iter().copied()),
        |key| prototype_name(key).is_some(),
    )
}

// 2^32 - 1 is not an array index. Use it to order other names after indices.
fn array_index<U: Into<u32>>(mut units: impl Iterator<Item = U>) -> u32 {
    let Some(first) = units.next() else {
        return u32::MAX;
    };
    let digit = |unit: U| unit.into().checked_sub(u32::from(b'0')).filter(|&n| n < 10);
    let Some(first) = digit(first) else {
        return u32::MAX;
    };
    if first == 0 {
        return if units.next().is_none() { 0 } else { u32::MAX };
    }
    units
        .try_fold(first, |n, unit| {
            n.checked_mul(10)?.checked_add(digit(unit)?)
        })
        .unwrap_or(u32::MAX)
}

// The sequence number preserves insertion order even when a field is reset.
struct Fields<'a, K: ?Sized, T>(BTreeMap<&'a K, (usize, T)>);

impl<'a, K: Ord + ?Sized, T> Fields<'a, K, T> {
    fn value(&mut self, key: &'a K, initial: impl FnOnce() -> T) -> &mut T {
        let next = self.0.len();
        &mut self.0.entry(key).or_insert_with(|| (next, initial())).1
    }

    fn ordered(self, index: impl Fn(&K) -> u32) -> impl Iterator<Item = (&'a K, T)> {
        let mut entries: Vec<_> = self.0.into_iter().collect();
        entries.sort_by_cached_key(|(key, (sequence, _))| (index(key), *sequence));
        entries.into_iter().map(|(key, (_, value))| (key, value))
    }
}

fn own_entries<'a, 'b, K: Ord + ?Sized, T>(
    entries: &'b [(&'a K, T)],
    index: impl Fn(&K) -> u32,
) -> impl Iterator<Item = (&'a K, &'b T)> {
    let mut fields = Fields(BTreeMap::new());
    for (key, value) in entries {
        *fields.value(*key, || value) = value;
    }
    fields.ordered(index)
}

fn merge<'a, K: Ord + ?Sized, T: Clone + PartialEq>(
    configs: &[&[(&'a K, Option<T>)]],
    defaults: &[(&'a K, Option<T>)],
    mut combine: impl FnMut(&K, &T, &T) -> Option<Option<T>>,
    index: impl Fn(&K) -> u32,
    inherited: impl Fn(&K) -> bool,
) -> Result<Entries<&'a K, T>, &'a K> {
    let mut result = Fields(BTreeMap::new());
    for config in configs {
        for (key, value) in own_entries(config, &index) {
            if inherited(key) {
                if value.is_some() {
                    return Err(key);
                }
                continue;
            }
            let current = result.value(key, || None);
            match (&*current, value) {
                (None, _) => *current = value.clone(),
                (Some(first), Some(next)) if first != next => {
                    *current = combine(key, first, next).ok_or(key)?;
                }
                _ => {}
            }
        }
    }
    for (key, value) in own_entries(defaults, &index) {
        if inherited(key) {
            continue;
        }
        let current = result.value(key, || None);
        if current.is_none() {
            *current = value.clone();
        }
    }
    Ok(result.ordered(index).collect())
}

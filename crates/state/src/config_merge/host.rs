use super::ConfigMergeError;

/// Property operations observed by `combineConfig`. Use this adapter when
/// a configuration comes from live properties rather than immutable data.
/// Object handles must retain identity. Defined values must compare by JS
/// strict equality; `None` is undefined, not null. Keys are UTF-16 strings.
///
/// The host owns the property descriptors, receivers, and callback errors.
/// The merge owns the order of reads, calls, writes, and conflict detection.
pub trait ConfigMergeHost {
    type Object;
    type Value: PartialEq;
    type Error: From<ConfigMergeError>;

    /// Create the ordinary result object with its stock prototype.
    fn new_result(&mut self) -> Self::Object;
    /// Return own string keys in observation order. Exclude symbols.
    fn own_keys(&mut self, object: &Self::Object) -> Result<Vec<Vec<u16>>, Self::Error>;
    /// Return the enumerable flag of an own descriptor, or None if absent.
    fn own_enumerable(
        &mut self,
        object: &Self::Object,
        key: &[u16],
    ) -> Result<Option<bool>, Self::Error>;
    fn get(
        &mut self,
        object: &Self::Object,
        key: &[u16],
    ) -> Result<Option<Self::Value>, Self::Error>;
    fn set(
        &mut self,
        object: &mut Self::Object,
        key: &[u16],
        value: Option<Self::Value>,
    ) -> Result<(), Self::Error>;
    /// Call an own rule as a method, or return an error if it is not callable.
    fn call(
        &mut self,
        function: Option<Self::Value>,
        receiver: &Self::Object,
        key: &[u16],
        current: Self::Value,
        next: Self::Value,
    ) -> Result<Option<Self::Value>, Self::Error>;
    /// Visit a `for ... in` enumeration. Do not read the property value to
    /// enumerate a key. Propagate the first error before visiting another key.
    fn for_in(
        &mut self,
        object: &Self::Object,
        visit: impl FnMut(&mut Self, &[u16]) -> Result<(), Self::Error>,
    ) -> Result<(), Self::Error>;
}

/// Combine live properties with State 6.7.6 observation order. `Object.keys`
/// snapshots enumerable own keys before the first value read. Defaults use
/// `for ... in` and read a value only when the result needs it.
pub fn combine_config_with_host<H: ConfigMergeHost>(
    host: &mut H,
    configs: &[H::Object],
    defaults: &H::Object,
    combiners: &H::Object,
) -> Result<H::Object, H::Error> {
    let mut result = host.new_result();
    for config in configs {
        merge_input(host, &mut result, config, Some(combiners))?;
    }
    fill_defaults(host, &mut result, defaults)?;
    Ok(result)
}

/// Additional host operation for a live `configs` iterable. Advance once per
/// visit. On a visitor error, perform IteratorClose and propagate the error.
pub trait ConfigIterableHost: ConfigMergeHost {
    fn for_of(
        &mut self,
        iterable: &Self::Object,
        visit: impl FnMut(&mut Self, &Self::Object) -> Result<(), Self::Error>,
    ) -> Result<(), Self::Error>;
}

/// Combine a live iterable without collecting its entries before property reads.
pub fn combine_config_iter_with_host<H: ConfigIterableHost>(
    host: &mut H,
    configs: &H::Object,
    defaults: &H::Object,
    combiners: &H::Object,
) -> Result<H::Object, H::Error> {
    let mut result = host.new_result();
    host.for_of(configs, |host, input| {
        merge_input(host, &mut result, input, Some(combiners))
    })?;
    fill_defaults(host, &mut result, defaults)?;
    Ok(result)
}

pub(super) fn merge_input<H: ConfigMergeHost>(
    host: &mut H,
    result: &mut H::Object,
    config: &H::Object,
    combiners: Option<&H::Object>,
) -> Result<(), H::Error> {
    let mut enumerable = Vec::new();
    for key in host.own_keys(config)? {
        if host.own_enumerable(config, &key)? == Some(true) {
            enumerable.push(key);
        }
    }
    for key in enumerable {
        let next = host.get(config, &key)?;
        let current = host.get(result, &key)?;
        let value = match (current, next) {
            (None, next) => next,
            (Some(_), None) => continue,
            (Some(current), Some(next)) if current == next => continue,
            (Some(current), Some(next)) => {
                let combiners =
                    combiners.ok_or_else(|| ConfigMergeError::TypeError(key.clone()))?;
                if host.own_enumerable(combiners, &key)?.is_none() {
                    return Err(ConfigMergeError::Conflict(key).into());
                }
                let rule = host.get(combiners, &key)?;
                host.call(rule, combiners, &key, current, next)?
            }
        };
        host.set(result, &key, value)?;
    }
    Ok(())
}

pub(super) fn fill_defaults<H: ConfigMergeHost>(
    host: &mut H,
    result: &mut H::Object,
    defaults: &H::Object,
) -> Result<(), H::Error> {
    host.for_in(defaults, |host, key| {
        if host.get(result, key)?.is_none() {
            let value = host.get(defaults, key)?;
            host.set(result, key, value)?;
        }
        Ok(())
    })
}

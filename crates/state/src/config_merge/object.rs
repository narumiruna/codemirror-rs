//! Ordinary configuration objects. No JavaScript execution is required.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, LazyLock},
};

use super::{
    ConfigMergeHost, PROTOTYPE_NAMES, array_index, combine_config_with_host, prototype_name,
};

mod intl;
mod json;
mod live;
pub use live::LiveConfigObject;
mod method;
mod number;
mod primitive;
mod read_host;
pub use read_host::ConfigReadHost;
mod replacement;
mod string;
mod symbol;
pub use primitive::{combine_config_try_values, combine_config_values};
pub use symbol::ConfigSymbol;

/// A configuration value. Strings keep exact UTF-16 units. Equality uses
/// JavaScript strict equality, including object identity and `NaN != NaN`.
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigValue {
    Undefined,
    Null,
    Bool(bool),
    BigInt(num_bigint::BigInt),
    Symbol(ConfigSymbol),
    Number(f64),
    String(Vec<u16>),
    Object(ConfigObject),
}

impl From<&str> for ConfigValue {
    fn from(value: &str) -> Self {
        Self::String(value.encode_utf16().collect())
    }
}

/// An immutable property table. Getters run on each read with the original
/// receiver. Cloning a handle keeps its identity. Use [`combine_config_with_host`]
/// for mutable descriptors, setters, Proxy traps, or throwing callbacks.
pub struct ConfigObject(Arc<Data>, bool);

impl Clone for ConfigObject {
    fn clone(&self) -> Self {
        Self(self.latest().0.clone(), false)
    }
}

type NativeCall = dyn Fn(Option<&ConfigObject>, &[&ConfigValue]) -> Result<ConfigValue, ConfigMergeError>
    + Send
    + Sync;
type Combine = dyn Fn(&ConfigObject, &ConfigValue, &ConfigValue) -> ConfigValue + Send + Sync;

#[derive(Clone, Default)]
struct Data {
    // Only the merge writer can publish a successor. Borrowed descriptors and
    // prototype references remain valid if a callback retains an older handle.
    successor: std::sync::OnceLock<ConfigObject>,
    prototype: Option<ConfigObject>,
    // Preserve the first definition's position across overwrites.
    fields: BTreeMap<Vec<u16>, Field>,
    next_sequence: usize,
    callable: Option<Arc<Combine>>,
    native_call: Option<Arc<NativeCall>>,
    regexp: Option<Arc<replacement::Pattern>>,
    // An internal slot, not an own property. Never inherit it by lookup.
    slot: Option<Primitive>,
}

#[derive(Clone, Debug)]
enum Primitive {
    BigInt(num_bigint::BigInt),
    Symbol(ConfigSymbol),
    Number(f64),
    Boolean(bool),
    String(Arc<[u16]>),
}

#[derive(Clone, Debug)]
struct Field {
    sequence: usize,
    enumerable: bool,
    writable: bool,
    content: Content,
}

#[derive(Clone, Debug)]
enum Content {
    Data(ConfigValue),
    Getter(ConfigObject),
}

impl Field {
    fn read(&self, receiver: &ConfigObject) -> ConfigValue {
        match &self.content {
            Content::Data(v) => v.clone(),
            Content::Getter(f) => (f.0.callable.as_ref().expect("getter callback"))(
                receiver,
                &ConfigValue::Undefined,
                &ConfigValue::Undefined,
            ),
        }
    }
}

impl std::fmt::Debug for ConfigObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigObject")
            .field("field_count", &self.latest().0.fields.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for ConfigObject {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.latest().0, &other.latest().0)
    }
}
impl Eq for ConfigObject {}

static OBJECT_PROTOTYPE: LazyLock<ConfigObject> =
    LazyLock::new(|| ConfigObject(Arc::default(), false));
static METHODS: LazyLock<BTreeMap<&'static str, ConfigObject>> = LazyLock::new(|| {
    PROTOTYPE_NAMES
        .iter()
        .copied()
        .filter(|&name| name != "__proto__")
        .map(|name| (name, ConfigObject::default()))
        .collect()
});

impl Default for ConfigObject {
    fn default() -> Self {
        Self(
            Arc::new(Data {
                prototype: Some(OBJECT_PROTOTYPE.clone()),
                ..Data::default()
            }),
            false,
        )
    }
}

fn native_function(name: &str, length: u8) -> ConfigObject {
    let mut f = ConfigObject::default();
    readonly(&mut f, "length", ConfigValue::Number(length.into()));
    readonly(&mut f, "name", ConfigValue::from(name));
    f
}
fn hidden(o: &mut ConfigObject, key: &str, value: ConfigValue) {
    o.define(&key.encode_utf16().collect::<Vec<_>>(), value, false);
}
fn readonly(o: &mut ConfigObject, key: &str, value: ConfigValue) {
    o.define_property(
        &key.encode_utf16().collect::<Vec<_>>(),
        Content::Data(value),
        false,
        false,
    );
}

impl ConfigObject {
    fn latest(&self) -> &Self {
        let mut current = self;
        while let Some(next) = current.0.successor.get() {
            current = next;
        }
        current
    }
    fn merge_result() -> Self {
        Self(Self::default().0, true)
    }
    /// Create an ordinary object from enumerable own fields with scalar names.
    pub fn from_entries<K: AsRef<str>>(
        entries: impl IntoIterator<Item = (K, ConfigValue)>,
    ) -> Self {
        Self::from_unit_entries(
            entries
                .into_iter()
                .map(|(key, value)| (key.as_ref().encode_utf16().collect::<Vec<_>>(), value)),
        )
    }

    /// Like `Object.fromEntries`: `__proto__` defines a data field, not a setter call.
    pub fn from_unit_entries<K: AsRef<[u16]>>(
        entries: impl IntoIterator<Item = (K, ConfigValue)>,
    ) -> Self {
        let mut obj = Self::default();
        for (key, value) in entries {
            obj.define(key.as_ref(), value, true);
        }
        obj
    }

    /// Define a non-enumerable own data field on a copy of this object.
    pub fn with_hidden_field(mut self, key: &[u16], value: ConfigValue) -> Self {
        self.define(key, value, false);
        self
    }

    /// Define a getter without a setter. Enumeration checks its descriptor
    /// without reading it. An inherited getter receives the child as `this`.
    pub fn with_getter(
        mut self,
        key: &[u16],
        enumerable: bool,
        get: impl Fn(&ConfigObject) -> ConfigValue + Send + Sync + 'static,
    ) -> Self {
        let f = Self::callback(Arc::new(move |receiver, _, _| get(receiver)));
        self.define_property(key, Content::Getter(f), enumerable, false);
        self
    }

    /// A merge function. The arguments are the combiner object (`this`),
    /// the current value, and the next input value.
    pub fn combiner(
        f: impl Fn(&ConfigObject, &ConfigValue, &ConfigValue) -> ConfigValue + Send + Sync + 'static,
    ) -> ConfigValue {
        ConfigValue::Object(Self::callback(Arc::new(f)))
    }

    /// A fallible native function. A method receives its receiver. A String
    /// replacement callback receives `None` and all match arguments, including
    /// the UTF-16 offset, original String, and any named captures.
    pub fn function(
        f: impl Fn(Option<&Self>, &[&ConfigValue]) -> Result<ConfigValue, ConfigMergeError>
        + Send
        + Sync
        + 'static,
    ) -> ConfigValue {
        let mut obj = Self::default();
        Arc::make_mut(&mut obj.0).native_call = Some(Arc::new(f));
        ConfigValue::Object(obj)
    }

    fn callback(f: Arc<Combine>) -> Self {
        Self(
            Arc::new(Data {
                callable: Some(f),
                prototype: Some(OBJECT_PROTOTYPE.clone()),
                ..Default::default()
            }),
            false,
        )
    }

    /// Create a new ordinary object with the same own fields and
    /// this prototype. `None` gives a null prototype.
    pub fn with_prototype(&self, prototype: Option<Self>) -> Self {
        Self(
            Arc::new(Data {
                prototype,
                ..(*self.latest().0).clone()
            }),
            false,
        )
    }

    pub fn prototype(&self) -> Option<&Self> {
        self.latest().0.prototype.as_ref()
    }

    /// Yield owned values in Object.keys order, including undefined. An
    /// enumerable getter runs when the iterator reads its entry.
    pub fn entries(&self) -> impl Iterator<Item = (&[u16], ConfigValue)> {
        self.ordered_fields()
            .filter(|(_, f)| f.enumerable)
            .map(|(key, f)| (key, f.read(self)))
    }

    fn ordered_fields(&self) -> impl Iterator<Item = (&[u16], &Field)> {
        let mut fields: Vec<_> = self.latest().0.fields.iter().collect();
        fields.sort_by_cached_key(|(key, f)| (array_index(key.iter().copied()), f.sequence));
        fields.into_iter().map(|(key, f)| (key.as_slice(), f))
    }

    /// Test ownership, including non-enumerable and undefined fields.
    pub fn has_own(&self, key: &str) -> bool {
        self.has_own_units(&key.encode_utf16().collect::<Vec<_>>())
    }

    /// Like [`Self::has_own`], with an exact UTF-16 name.
    pub fn has_own_units(&self, key: &[u16]) -> bool {
        !matches!(self.own_property(key), Property::Missing)
    }

    pub fn get(&self, key: &str) -> ConfigValue {
        self.get_units(&key.encode_utf16().collect::<Vec<_>>())
    }

    /// Read an own or inherited field, or return undefined if it is absent.
    pub fn get_units(&self, key: &[u16]) -> ConfigValue {
        match self.lookup(key) {
            Property::Field(field) => field.read(self),
            Property::Prototype => self
                .prototype()
                .cloned()
                .map_or(ConfigValue::Null, ConfigValue::Object),
            Property::IntrinsicPrototype(p) => ConfigValue::Object(p.clone()),
            Property::Method(name) => ConfigValue::Object(METHODS[name].clone()),
            Property::Missing => ConfigValue::Undefined,
        }
    }

    fn lookup(&self, key: &[u16]) -> Property<'_> {
        for object in std::iter::successors(Some(self), |object| object.prototype()) {
            match object.own_property(key) {
                Property::Missing => continue,
                property => return property,
            }
        }
        Property::Missing
    }

    fn own_property(&self, key: &[u16]) -> Property<'_> {
        if let Some(f) = self.latest().0.fields.get(key) {
            Property::Field(f)
        } else if key.iter().copied().eq("prototype".encode_utf16())
            && let Some(p) = self.intrinsic_prototype()
        {
            Property::IntrinsicPrototype(p)
        } else if self == &*OBJECT_PROTOTYPE {
            match prototype_name(key) {
                Some("__proto__") => Property::Prototype,
                Some(name) => Property::Method(name),
                None => Property::Missing,
            }
        } else {
            Property::Missing
        }
    }

    fn define(&mut self, key: &[u16], value: ConfigValue, enumerable: bool) {
        self.define_property(key, Content::Data(value), enumerable, true);
    }

    fn intrinsic_prototype(&self) -> Option<&'static ConfigObject> {
        if number::is_constructor(self) {
            Some(&number::PROTOTYPE)
        } else {
            primitive::constructor_prototype(self)
        }
    }

    fn define_property(&mut self, key: &[u16], content: Content, enumerable: bool, writable: bool) {
        if self.0.successor.get().is_some() {
            self.0 = self.latest().0.clone();
        }
        let data = Arc::make_mut(&mut self.0);
        let sequence = data.fields.get(key).map_or_else(
            || {
                let n = data.next_sequence;
                data.next_sequence += 1;
                n
            },
            |f| f.sequence,
        );
        data.fields.insert(
            key.to_vec(),
            Field {
                sequence,
                enumerable,
                writable,
                content,
            },
        );
    }

    fn assign(&mut self, key: &[u16], value: ConfigValue) -> Result<(), ConfigMergeError> {
        // Copy only if a callback saved a handle to the current result. Publish
        // after a successful assignment, never after a rejected prototype write.
        let publish = (self.1 && Arc::strong_count(&self.0) > 1).then(|| self.0.clone());
        let property = self.lookup(key);
        if matches!(
            property,
            Property::IntrinsicPrototype(_)
                | Property::Field(Field {
                    writable: false,
                    ..
                })
        ) {
            return Err(ConfigMergeError::TypeError(key.into()));
        }
        if matches!(property, Property::Prototype) {
            let prototype = match value {
                ConfigValue::Null => None,
                ConfigValue::Object(object) => {
                    // A getter may have returned the result itself. Check the
                    // proposed chain before copy-on-write can detach it.
                    if std::iter::successors(Some(&object), |o| o.prototype()).any(|p| p == self) {
                        return Err(ConfigMergeError::TypeError(key.into()));
                    }
                    Some(object)
                }
                _ => return Ok(()),
            };
            Arc::make_mut(&mut self.0).prototype = prototype;
        } else {
            self.define(key, value, true);
        }
        if let Some(old) = publish {
            old.successor.set(self.clone()).expect("one merge writer");
        }
        Ok(())
    }
}

enum Property<'a> {
    Missing,
    Prototype,
    Method(&'static str),
    IntrinsicPrototype(&'static ConfigObject),
    Field(&'a Field),
}

/// The first key for which the merge could not produce a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigMergeError {
    Conflict(Vec<u16>),
    NotCallable(Vec<u16>),
    /// A stock method received an out-of-range argument.
    RangeError(Vec<u16>),
    /// A call, primitive conversion, or assignment raised a TypeError.
    TypeError(Vec<u16>),
    /// The ordinary adapter cannot execute this stock rule or object operation.
    UnsupportedMethod(Vec<u16>),
}

/// Combine ordinary objects as in State 6.7.6. Read only enumerable own input
/// fields, but include enumerable inherited defaults. For different defined
/// values, call the key's own [`ConfigObject::combiner`], even if it is not
/// enumerable. Returning [`ConfigValue::Undefined`] resets a field. Pass an
/// empty object for no rules. Errors keep the first field's exact UTF-16 name.
///
/// ```
/// use codemirror_state::utf16::{combine_config_objects, ConfigObject, ConfigValue};
///
/// let input = ConfigObject::from_entries([("toString", ConfigValue::from("label"))]);
/// let defaults = ConfigObject::default();
/// let inherited = defaults.get("toString");
/// let rules = ConfigObject::from_entries([("toString", ConfigObject::combiner(
///     move |_, current, next| {
///         assert_eq!(current, &inherited);
///         next.clone()
///     },
/// ))]);
/// let result = combine_config_objects(&[input], &defaults, &rules).unwrap();
/// assert_eq!(result.get("toString"), ConfigValue::from("label"));
/// ```
pub fn combine_config_objects(
    configs: &[ConfigObject],
    defaults: &ConfigObject,
    combiners: &ConfigObject,
) -> Result<ConfigObject, ConfigMergeError> {
    combine_config_with_host(&mut OrdinaryConfigHost, configs, defaults, combiners)
}

/// Default operations for immutable [`ConfigObject`] handles. A live host can
/// delegate ordinary reads, writes, and calls to this implementation.
pub struct OrdinaryConfigHost;

fn defined(value: ConfigValue) -> Option<ConfigValue> {
    (!matches!(value, ConfigValue::Undefined)).then_some(value)
}

impl ConfigMergeHost for OrdinaryConfigHost {
    type Object = ConfigObject;
    type Value = ConfigValue;
    type Error = ConfigMergeError;

    fn new_result(&mut self) -> ConfigObject {
        ConfigObject::merge_result()
    }

    fn own_keys(&mut self, object: &ConfigObject) -> Result<Vec<Vec<u16>>, Self::Error> {
        if object == &*OBJECT_PROTOTYPE {
            return Ok(PROTOTYPE_NAMES
                .iter()
                .map(|k| k.encode_utf16().collect())
                .collect());
        }
        let mut keys: Vec<_> = object
            .ordered_fields()
            .map(|(key, _)| key.to_vec())
            .collect();
        if object.intrinsic_prototype().is_some() {
            keys.insert(2, "prototype".encode_utf16().collect());
        }
        Ok(keys)
    }

    fn own_enumerable(
        &mut self,
        object: &ConfigObject,
        key: &[u16],
    ) -> Result<Option<bool>, Self::Error> {
        Ok(object
            .latest()
            .0
            .fields
            .get(key)
            .map(|f| f.enumerable)
            .or_else(|| object.has_own_units(key).then_some(false)))
    }

    fn get(
        &mut self,
        object: &ConfigObject,
        key: &[u16],
    ) -> Result<Option<ConfigValue>, Self::Error> {
        Ok(defined(object.get_units(key)))
    }

    fn set(
        &mut self,
        object: &mut ConfigObject,
        key: &[u16],
        value: Option<ConfigValue>,
    ) -> Result<(), Self::Error> {
        object.assign(key, value.unwrap_or(ConfigValue::Undefined))
    }

    fn call(
        &mut self,
        function: Option<ConfigValue>,
        receiver: &ConfigObject,
        key: &[u16],
        current: ConfigValue,
        next: ConfigValue,
    ) -> Result<Option<ConfigValue>, Self::Error> {
        method::call(function.as_ref(), receiver, key, &[&current, &next]).map(defined)
    }

    fn for_in(
        &mut self,
        object: &ConfigObject,
        mut visit: impl FnMut(&mut Self, &[u16]) -> Result<(), Self::Error>,
    ) -> Result<(), Self::Error> {
        for_in(self, object, &mut visit)
    }
}

fn for_in<H: ConfigMergeHost<Object = ConfigObject>>(
    host: &mut H,
    object: &ConfigObject,
    visit: &mut impl FnMut(&mut H, &[u16]) -> Result<(), H::Error>,
) -> Result<(), H::Error> {
    let mut seen = BTreeSet::new();
    for level in std::iter::successors(Some(object), |o| o.prototype()) {
        for key in host.own_keys(level)? {
            if let Some(enumerable) = host.own_enumerable(level, &key)?
                && seen.insert(key.clone())
                && enumerable
            {
                visit(host, &key)?;
            }
        }
    }
    Ok(())
}

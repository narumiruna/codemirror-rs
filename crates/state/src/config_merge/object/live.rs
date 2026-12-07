use super::{ConfigObject, ConfigValue, Data};
use std::sync::{Arc, Mutex};

/// Owns a fresh ordinary property table. Readers retain an object handle,
/// not the lock. A native accessor can delete a later key while a merge is
/// reading an input or enumerating defaults. Existing objects are immutable.
#[derive(Clone)]
pub struct LiveConfigObject(Arc<Mutex<ConfigObject>>);
impl LiveConfigObject {
    pub fn new(prototype: Option<ConfigObject>) -> Self {
        Self(Arc::new(Mutex::new(ConfigObject(
            Arc::new(Data {
                prototype,
                ..Default::default()
            }),
            false,
        ))))
    }
    /// Return the current identity. Subsequent reads observe later writes.
    pub fn object(&self) -> ConfigObject {
        self.0.lock().unwrap().clone()
    }
    fn update(&self, change: impl FnOnce(&mut ConfigObject)) {
        let mut writer = self.0.lock().unwrap();
        let old = writer.clone();
        change(&mut writer);
        if !Arc::ptr_eq(&old.0, &writer.0) {
            old.0
                .successor
                .set(writer.clone())
                .expect("single live writer");
        }
    }
    pub fn define(&self, key: &[u16], value: ConfigValue, enumerable: bool) {
        self.update(|o| o.define(key, value, enumerable));
    }
    pub fn define_getter(
        &self,
        key: &[u16],
        enumerable: bool,
        get: impl Fn(&ConfigObject) -> ConfigValue + Send + Sync + 'static,
    ) {
        self.update(|o| *o = o.clone().with_getter(key, enumerable, get));
    }
    pub fn delete(&self, key: &[u16]) {
        self.update(|o| {
            Arc::make_mut(&mut o.0).fields.remove(key);
        });
    }
}
impl Default for LiveConfigObject {
    fn default() -> Self {
        Self::new(Some(super::OBJECT_PROTOTYPE.clone()))
    }
}

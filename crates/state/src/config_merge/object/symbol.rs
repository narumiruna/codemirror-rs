use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex},
};

/// A Symbol value. Equal descriptions alone do not imply equal symbols.
#[derive(Debug, Clone)]
pub struct ConfigSymbol(Arc<Option<Vec<u16>>>);
impl PartialEq for ConfigSymbol {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConfigSymbol {}
impl ConfigSymbol {
    pub fn new(description: Option<Vec<u16>>) -> Self {
        Self(Arc::new(description))
    }
    /// The process-wide native equivalent of `Symbol.for`.
    pub fn registered(key: &[u16]) -> Self {
        static REGISTRY: LazyLock<Mutex<BTreeMap<Vec<u16>, ConfigSymbol>>> =
            LazyLock::new(Mutex::default);
        REGISTRY
            .lock()
            .unwrap()
            .entry(key.into())
            .or_insert_with(|| Self::new(Some(key.into())))
            .clone()
    }
    pub fn description(&self) -> Option<&[u16]> {
        self.0.as_deref()
    }
    pub(super) fn spelling(&self) -> Vec<u16> {
        "Symbol("
            .encode_utf16()
            .chain(self.description().unwrap_or_default().iter().copied())
            .chain([41])
            .collect()
    }
}

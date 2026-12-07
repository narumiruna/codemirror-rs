use super::{ConfigMergeError, ConfigMergeHost, ConfigObject, ConfigValue, OrdinaryConfigHost};

/// Ordinary property operations with a native interceptor for merge reads.
/// The interceptor runs before lookup, can change live descriptors, and can
/// return an error. This is not a proxy for calls inside a stock method.
pub struct ConfigReadHost<F>(pub F);
impl<F, E> ConfigMergeHost for ConfigReadHost<F>
where
    F: FnMut(&ConfigObject, &[u16]) -> Result<(), E>,
    E: From<ConfigMergeError>,
{
    type Object = ConfigObject;
    type Value = ConfigValue;
    type Error = E;
    fn new_result(&mut self) -> ConfigObject {
        OrdinaryConfigHost.new_result()
    }
    fn own_keys(&mut self, o: &ConfigObject) -> Result<Vec<Vec<u16>>, E> {
        Ok(OrdinaryConfigHost.own_keys(o)?)
    }
    fn own_enumerable(&mut self, o: &ConfigObject, k: &[u16]) -> Result<Option<bool>, E> {
        Ok(OrdinaryConfigHost.own_enumerable(o, k)?)
    }
    fn get(&mut self, o: &ConfigObject, k: &[u16]) -> Result<Option<ConfigValue>, E> {
        (self.0)(o, k)?;
        Ok(OrdinaryConfigHost.get(o, k)?)
    }
    fn set(&mut self, o: &mut ConfigObject, k: &[u16], v: Option<ConfigValue>) -> Result<(), E> {
        Ok(OrdinaryConfigHost.set(o, k, v)?)
    }
    fn call(
        &mut self,
        f: Option<ConfigValue>,
        o: &ConfigObject,
        k: &[u16],
        a: ConfigValue,
        b: ConfigValue,
    ) -> Result<Option<ConfigValue>, E> {
        Ok(OrdinaryConfigHost.call(f, o, k, a, b)?)
    }
    fn for_in(
        &mut self,
        o: &ConfigObject,
        mut visit: impl FnMut(&mut Self, &[u16]) -> Result<(), E>,
    ) -> Result<(), E> {
        super::for_in(self, o, &mut visit)
    }
}

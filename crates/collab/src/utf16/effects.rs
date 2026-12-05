use codemirror_state::utf16::{
    ChangeDesc, ChangeSet, EffectMap, EffectMapping, StateEffect, StateEffectType,
};

use super::EchoMatching;

// Checked operations can save the selected mapping and run its mappers only
// after validation. Pinned operations can run the same mapping immediately.
pub(super) struct CollabEffectMapping<'a>(EffectMapping<'a>);

impl CollabEffectMapping<'_> {
    pub(super) fn snapshot(self) -> MappingChanges {
        match self.0 {
            EffectMapping::Full(changes) => MappingChanges::Full(changes.clone()),
            EffectMapping::Description(desc) => MappingChanges::Description(desc.clone()),
        }
    }

    pub(super) fn map_effects(self, effects: &[StateEffect]) -> Vec<StateEffect> {
        self.0.map_effects(effects)
    }
}

impl EchoMatching {
    pub(super) fn effect_mapping(self, mapping: EffectMapping<'_>) -> CollabEffectMapping<'_> {
        CollabEffectMapping(if self.exact() {
            EffectMapping::Description(mapping.desc())
        } else {
            mapping
        })
    }
}

pub(super) enum MappingChanges {
    Full(ChangeSet),
    Description(ChangeDesc),
}

impl MappingChanges {
    pub(super) fn as_mapping(&self) -> EffectMapping<'_> {
        match self {
            Self::Full(changes) => EffectMapping::Full(changes),
            Self::Description(desc) => EffectMapping::Description(desc),
        }
    }
}

/// A typed state effect that can inspect inserted text when the map retains it.
/// Use it in transactions and shared updates like other state effects. Read
/// its value with [`Self::get`].
///
/// Pinned receipt maps use full sets. Pinned rebase maps can use descriptions
/// even for full history: composing two nonempty history entries keeps only
/// their geometry. Checked collab maps use descriptions.
pub struct SharedEffectType<T>(StateEffectType<T>);

impl<T: Send + Sync + 'static> SharedEffectType<T> {
    /// Define a mapper. Return a new value or `None` to drop the effect.
    pub fn with_mapping(
        map: impl Fn(&T, EffectMapping<'_>) -> Option<T> + Send + Sync + 'static,
    ) -> Self {
        Self(StateEffectType::with_effect_mapping(map))
    }

    /// Define a mapper that can keep the original effect allocation on either
    /// a full or a described change map.
    pub fn with_mapping_result(
        map: impl Fn(&T, EffectMapping<'_>) -> EffectMap<T> + Send + Sync + 'static,
    ) -> Self {
        Self(StateEffectType::with_effect_mapping_result(map))
    }

    /// Create a state effect with this key and value.
    pub fn of(&self, value: T) -> StateEffect {
        self.0.of(value)
    }

    /// Read the value if the effect has this key.
    pub fn get<'a>(&self, effect: &'a StateEffect) -> Option<&'a T> {
        effect.get(&self.0)
    }
}

impl<T> Clone for SharedEffectType<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

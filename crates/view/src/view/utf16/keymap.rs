//! Keymap extensions and host dispatch for lossless UTF-16 states.
//!
//! The host owns the key events, clock, and command execution. Register
//! bindings with [`keymap_input`] and keep one [`KeyDispatcher`] per view.
//! This module does not install a key event listener or any default bindings.

use std::{
    error::Error,
    fmt,
    sync::{Arc, LazyLock},
    time::Duration,
};

use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Extension, Facet, FacetDependencies, StateContext},
};

pub use crate::view::keymap::{
    KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, KeyResult, KeymapError, KeymapInputs,
};
use crate::view::keymap::{KeySequence, Keymap, KeymapInput};

/// A host command in the same precedence order as typed editor commands.
#[derive(Clone)]
pub struct NativeCommand(Arc<dyn Fn(&mut super::EditorView) -> bool + Send + Sync>);
impl NativeCommand {
    pub fn new(f: impl Fn(&mut super::EditorView) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
    pub fn run(&self, view: &mut super::EditorView) -> bool {
        (self.0)(view)
    }
}
impl PartialEq for NativeCommand {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for NativeCommand {}

static KEYMAP_INPUTS: LazyLock<Facet<KeymapInput, Vec<KeymapInput>>> =
    LazyLock::new(Facet::collect);

/// Register one group of typed bindings. Groups follow extension precedence
/// order, and bindings within a group keep their order.
pub fn keymap_input<C: Send + Sync + 'static>(bindings: Vec<KeyBinding<C>>) -> Extension {
    KEYMAP_INPUTS.of(Arc::new(bindings))
}

/// Register a binding group computed from declared state dependencies.
/// Reuse the binding allocation when the group does not change.
pub fn compute_keymap_input<C: Send + Sync + 'static>(
    declare: impl FnOnce(&mut FacetDependencies),
    bindings: impl Fn(&StateContext<'_>) -> Result<Arc<Vec<KeyBinding<C>>>, ConfigurationError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    KEYMAP_INPUTS.compute(declare, move |state| {
        let group: KeymapInput = bindings(state)?;
        Ok(group)
    })
}

/// Contribute no group while a computed keymap is disabled. Like a
/// `keymap.computeN` provider, this does not insert an empty group.
pub fn compute_optional_keymap_input<C: Send + Sync + 'static>(
    declare: impl FnOnce(&mut FacetDependencies),
    bindings: impl Fn(&StateContext<'_>) -> Result<Option<Arc<Vec<KeyBinding<C>>>>, ConfigurationError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    KEYMAP_INPUTS.compute_many(declare, move |state| {
        Ok(bindings(state)?
            .into_iter()
            .map(|group| group as KeymapInput)
            .collect())
    })
}

/// Read the ordered groups. Downcast each group to `Vec<KeyBinding<C>>` for
/// its registered command type.
pub fn keymap_inputs(state: &EditorState) -> Result<KeymapInputs, ConfigurationError> {
    state.facet(&KEYMAP_INPUTS)
}

/// A failure to read the state configuration or build its keymap.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KeyDispatchError {
    Configuration(ConfigurationError),
    Binding(KeymapError),
}

impl fmt::Display for KeyDispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "cannot read keymap inputs: {error:?}"),
            Self::Binding(error) => error.fmt(f),
        }
    }
}

impl Error for KeyDispatchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Binding(error) => Some(error),
            Self::Configuration(_) => None,
        }
    }
}

type BindingGroups<C> = fn(&KeymapInputs) -> Vec<KeyBinding<C>>;

/// The keymap cache and pending key sequence for one host view.
///
/// Use the same dispatcher across state updates. By default, it only dispatches
/// groups registered with its exact command type `C`.
pub struct KeyDispatcher<C> {
    platform: KeyPlatform,
    catalog: Option<(KeymapInputs, Keymap<C>)>,
    binding_groups: Option<BindingGroups<C>>,
    sequence: KeySequence,
}

impl<C> KeyDispatcher<C> {
    /// The platform used to resolve modifier and fallback keys.
    pub fn platform(&self) -> KeyPlatform {
        self.platform
    }

    pub fn new(platform: KeyPlatform) -> Self {
        Self {
            platform,
            catalog: None,
            binding_groups: None,
            sequence: KeySequence::default(),
        }
    }

    /// Project the state's ordered binding groups into one command type.
    /// Keep their precedence order. The projection must depend only on the
    /// inputs: it runs again only when the state's keymap inputs change.
    pub fn with_binding_groups(
        platform: KeyPlatform,
        binding_groups: fn(&KeymapInputs) -> Vec<KeyBinding<C>>,
    ) -> Self {
        Self {
            binding_groups: Some(binding_groups),
            ..Self::new(platform)
        }
    }

    /// Cancel a pending sequence, for example when the host view loses focus.
    pub fn clear_sequence(&mut self) {
        self.sequence.clear();
    }
}

impl<C: Clone + Eq + Send + Sync + 'static> KeyDispatcher<C> {
    /// Run the commands for a key-down event in the named scope. Pass
    /// `"editor"` for the default scope. Use times from the same monotonic
    /// clock. A pending prefix expires four seconds after its last matching
    /// stroke.
    ///
    /// Dispatch uses the bindings in `state`. A prefix survives
    /// reconfiguration, so the next stroke matches against the bindings then
    /// in effect. To apply edits or reconfigure from the callback, pass a
    /// clone of the starting snapshot and give the next call the new state.
    ///
    /// Return false from the callback to try the next handler. The host
    /// suppresses the key's default action when [`KeyResult::handled`] is
    /// true, and stops propagation when [`KeyResult::stop_propagation`] is
    /// true. These flags can be set even if no command accepts the event.
    pub fn dispatch(
        &mut self,
        state: &EditorState,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        command: impl FnMut(&C) -> bool,
    ) -> Result<KeyResult, KeyDispatchError> {
        let inputs = keymap_inputs(state).map_err(KeyDispatchError::Configuration)?;
        self.dispatch_inputs(inputs, scope, event, now, command)
    }

    /// Resolve the same installed bindings for a Number-coordinate view.
    pub fn dispatch_number(
        &mut self,
        state: &codemirror_state::utf16::numeric::EditorState,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        command: impl FnMut(&C) -> bool,
    ) -> Result<KeyResult, KeyDispatchError> {
        let inputs = state
            .facet(&KEYMAP_INPUTS)
            .map_err(KeyDispatchError::Configuration)?;
        self.dispatch_inputs(inputs, scope, event, now, command)
    }

    fn dispatch_inputs(
        &mut self,
        inputs: KeymapInputs,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        command: impl FnMut(&C) -> bool,
    ) -> Result<KeyResult, KeyDispatchError> {
        let map = match &mut self.catalog {
            Some((previous, map)) if Arc::ptr_eq(previous, &inputs) => map,
            cached => {
                let map = if let Some(project) = self.binding_groups {
                    Keymap::new(self.platform, project(&inputs))
                } else {
                    let bindings = inputs
                        .iter()
                        .filter_map(|group| group.downcast_ref::<Vec<KeyBinding<C>>>())
                        .flatten()
                        .cloned();
                    Keymap::new(self.platform, bindings)
                }
                .map_err(KeyDispatchError::Binding)?;
                // Keep the prefix, even when the new map has no such binding.
                &cached.insert((inputs, map)).1
            }
        };
        Ok(map.dispatch(scope, event, now, &mut self.sequence, command))
    }
}

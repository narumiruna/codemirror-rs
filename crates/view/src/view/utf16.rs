//! Host services and presentation effects for lossless UTF-16 transactions.

use std::sync::LazyLock;

use codemirror_state::{
    RangeValue,
    utf16::{Facet, RangeSet, StateEffectType},
};

/// A host-provided atomic span in a lossless document. When mapped through
/// changes, insertions at either outer edge stay outside the span.
#[derive(Clone, Copy, Debug)]
pub struct AtomicRange;

impl RangeValue for AtomicRange {
    fn end_side(&self) -> i32 {
        -1
    }
}

/// Atomic span sets in extension precedence order. Directional deletion
/// planners expand endpoints inside these spans. Positions are UTF-16 units.
/// Supply sets for the current document, for example from a computed facet.
/// This does not install input handlers or change cursor movement.
pub static ATOMIC_RANGES: LazyLock<Facet<RangeSet<AtomicRange>, Vec<RangeSet<AtomicRange>>>> =
    LazyLock::new(Facet::collect);

/// Request a plain-text announcement after the host accepts a transaction.
/// The message preserves all UTF-16 units and does not map through edits.
/// The host presents it using its accessibility services.
pub static ANNOUNCE: LazyLock<StateEffectType<Vec<u16>>> = LazyLock::new(StateEffectType::new);

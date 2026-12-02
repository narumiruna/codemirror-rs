//! Presentation effects for lossless UTF-16 transactions.

use std::sync::LazyLock;

use codemirror_state::utf16::StateEffectType;

/// Request a plain-text announcement after the host accepts a transaction.
/// The message preserves all UTF-16 units and does not map through edits.
/// The host presents it using its accessibility services.
pub static ANNOUNCE: LazyLock<StateEffectType<Vec<u16>>> = LazyLock::new(StateEffectType::new);

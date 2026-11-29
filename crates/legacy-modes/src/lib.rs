//! Legacy modes and factories for CodeMirror stream tokenization.

use codemirror_language as language;
use codemirror_state::CommentTokens;
use codemirror_stream_parser::stream_parser;

pub mod legacy_modes;
pub use legacy_modes::LegacyMode;

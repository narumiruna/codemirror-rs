//! Stream cursors and tokenizers for native Rust and UTF-16 input.

pub mod stream_parser;
#[doc(hidden)]
pub mod unicode_case_fold;
pub use stream_parser::*;

use super::{SqlLanguage, dialect::LexConfig, tokenizer};
use codemirror_syntax::{ContextTracker, ExternalOptions, ExternalTokenizer, Parser};
use std::{fmt, sync::Arc};

/// Identity of the dialect's external SQL scanner. The grammar's internal
/// tokenizer is not an external tokenizer and cannot be replaced this way.
#[derive(Clone, Debug)]
pub struct SqlTokenizer(Kind);
#[derive(Clone, Debug)]
enum Kind {
    Stock(Arc<LexConfig>),
    Custom(Arc<ExternalTokenizer>),
}
impl SqlTokenizer {
    pub fn new(scanner: ExternalTokenizer) -> Self {
        Self(Kind::Custom(Arc::new(scanner)))
    }
    pub(super) fn stock(lex: Arc<LexConfig>) -> Self {
        Self(Kind::Stock(lex))
    }
    pub(super) fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Kind::Stock(a), Kind::Stock(b)) => Arc::ptr_eq(a, b),
            (Kind::Custom(a), Kind::Custom(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub(super) fn scanner(&self, cr: bool) -> ExternalTokenizer {
        match &self.0 {
            Kind::Custom(s) => (**s).clone(),
            Kind::Stock(lex) => {
                let lex = lex.clone();
                ExternalTokenizer::new_deterministic(ExternalOptions::default(), move |input, _| {
                    tokenizer::external(input, &lex, cr)
                })
            }
        }
    }
}

/// Create equivalent trackers for direct input and editor input. Each parse
/// receives its own starting context; callbacks use the exact-unit cursor.
#[derive(Clone)]
pub struct SqlContextTracker(Arc<dyn Fn(Parser) -> Parser + Send + Sync>);
impl SqlContextTracker {
    pub fn new<C: Eq + Send + Sync + 'static>(
        make: impl Fn() -> ContextTracker<C> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(move |p| p.with_context_tracker(make())))
    }
    /// Opt pure callbacks into physical parse records. Supply `with_cold_hash`
    /// for strict context checks or `with_non_strict_token_cache` for a
    /// non-strict tracker. Supply a reuse update if retained trees change context.
    /// The deterministic parser hook contract applies to each callback.
    pub fn new_deterministic<C: Eq + Send + Sync + 'static>(
        make: impl Fn() -> ContextTracker<C> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(move |p| {
            p.with_deterministic_context_tracker(make())
        }))
    }
    pub(super) fn apply(&self, p: Parser) -> Parser {
        (self.0)(p)
    }
}
impl fmt::Debug for SqlContextTracker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SqlContextTracker")
    }
}

impl SqlLanguage {
    pub fn external_tokenizer(&self) -> SqlTokenizer {
        self.1
            .as_ref()
            .and_then(|s| s.scanner.clone())
            .unwrap_or_else(|| SqlTokenizer::stock(self.0.config.clone()))
    }
    pub(super) fn custom_hooks(&self) -> bool {
        self.1
            .as_ref()
            .is_some_and(|s| s.scanner.is_some() || s.tracker.is_some())
    }
}

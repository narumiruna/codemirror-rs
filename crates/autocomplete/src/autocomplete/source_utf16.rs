use std::{
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{ChangeDesc, EditorState, Extension, language_data_provider},
};

use super::{
    apply_utf16::PickedCompletion,
    list_prefix::{ListPrefix, PREFIX_WINDOW},
    session_utf16::ReadyCompletionResult,
};

/// A synchronous string completion source for the supplied editor snapshot.
/// Position counts UTF-16 units. Sources can decline a query with `None`.
pub type CompletionSource = Arc<
    dyn Fn(&EditorState, usize, bool) -> Result<Option<CompletionSourceResult>, EditError>
        + Send
        + Sync,
>;

/// A synchronous source that can attach map and update hooks to each result.
/// Register it with [`completion_source_with_hooks`] or in positional
/// `autocomplete` data. Its arguments are the same as [`CompletionSource`].
pub type CompletionSourceWithHooks = Arc<
    dyn Fn(&EditorState, usize, bool) -> Result<Option<Arc<CompletionResultWithHooks>>, EditError>
        + Send
        + Sync,
>;

/// A source that gives requests to the host instead of returning a result.
/// Clones identify the same source in positional `autocomplete` data.
#[derive(Clone)]
pub struct DeferredCompletionSource(pub(super) Arc<DeferredSource>);

pub(super) struct DeferredSource {
    pub(super) start: Box<dyn Fn(CompletionRequest) + Send + Sync>,
    pub(super) abort_on_doc_change: bool,
}

impl DeferredCompletionSource {
    /// `start` hands work to the host and must return without waiting for the
    /// result. If `abort_on_doc_change` is false, typing and backspacing can
    /// keep the request alive for replay. Selection resets, other document
    /// changes, source removal, and dropping the session cancel requests for
    /// either setting. Dismissal keeps the request alive but discards its result.
    pub fn new(
        abort_on_doc_change: bool,
        start: impl Fn(CompletionRequest) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(DeferredSource {
            start: Box::new(start),
            abort_on_doc_change,
        }))
    }
}

/// An owned query snapshot and a receipt for exactly one provider call. Pass a
/// copy back to [`super::utf16::CompletionSourceSession::resolve`] or
/// [`super::utf16::CompletionSourceSession::resolve_with_hooks`] with a reply
/// in this snapshot's UTF-16 coordinates. Clones carry the same request identity.
#[derive(Clone, Debug)]
pub struct CompletionRequest(Arc<Request>);

type AbortListener = Box<dyn FnOnce(&CompletionRequest) + Send>;

struct Request {
    state: EditorState,
    position: usize,
    explicit: bool,
    owner: Arc<()>,
    settled: AtomicBool,
    aborted: AtomicBool,
    abort_on_change: AtomicBool,
    listeners: Mutex<Vec<AbortListener>>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletionRequest")
            .field("position", &self.position)
            .field("explicit", &self.explicit)
            .field("aborted", &self.aborted)
            .finish_non_exhaustive()
    }
}

impl CompletionRequest {
    pub(super) fn new(
        state: &EditorState,
        position: usize,
        explicit: bool,
        owner: Arc<()>,
    ) -> Self {
        Self(Arc::new(Request {
            state: state.clone(),
            position,
            explicit,
            owner,
            settled: AtomicBool::new(false),
            aborted: AtomicBool::new(false),
            abort_on_change: AtomicBool::new(false),
            listeners: Mutex::default(),
        }))
    }

    pub fn state(&self) -> &EditorState {
        &self.0.state
    }

    /// Main caret in the query snapshot, in UTF-16 units.
    pub fn position(&self) -> usize {
        self.0.position
    }

    pub fn explicit(&self) -> bool {
        self.0.explicit
    }

    /// Whether the session canceled this request before settlement. The host
    /// can stop work when this becomes true. Edits can still abort a reply
    /// waiting for shared publication. Published requests do not abort.
    pub fn aborted(&self) -> bool {
        self.0.aborted.load(Ordering::Acquire)
    }

    /// Register an abort listener on this request only. A true flag also
    /// cancels the request on a document edit. During a callback `aborted()`
    /// is still false. Registration after cancellation is inert.
    pub fn on_abort(
        &self,
        on_doc_change: bool,
        f: impl FnOnce(&CompletionRequest) + Send + 'static,
    ) {
        let mut listeners = self.0.listeners.lock().unwrap();
        if !self.aborted() {
            listeners.push(Box::new(f));
            if on_doc_change {
                self.0.abort_on_change.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn abort_on_change(&self) -> bool {
        self.0.abort_on_change.load(Ordering::Acquire)
    }

    pub(super) fn abort(&self) {
        loop {
            let mut listeners = self.0.listeners.lock().unwrap();
            if listeners.is_empty() {
                self.0.aborted.store(true, Ordering::Release);
                return;
            }
            let batch = std::mem::take(&mut *listeners);
            drop(listeners);
            for listener in batch {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(self)))
                    .is_err()
                {
                    codemirror_view::view::utf16::log_exception(
                        self.state(),
                        &codemirror_view::view::ViewException::new(
                            "completion abort listener panicked",
                        ),
                    );
                }
            }
        }
    }

    pub(super) fn claim(&self, owner: &Arc<()>) -> bool {
        Arc::ptr_eq(owner, &self.0.owner) && !self.0.settled.swap(true, Ordering::AcqRel)
    }

    pub(super) fn same_request(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Check use of a previous result on its mapped range in the current state.
/// The first argument is that range rendered with the state's separator.
pub type CompletionValidity = Arc<dyn Fn(&[u16], Range<usize>, &EditorState) -> bool + Send + Sync>;

/// Unranked string completions from one source. The options retain their item
/// identities. Use [`super::utf16::CompletionSourceSession`] to drive registered
/// sources, or hand ready results to the ready session directly.
#[derive(Clone)]
pub struct CompletionSourceResult {
    pub from: usize,
    /// Explicit replacement end. Otherwise use the query position.
    pub to: Option<usize>,
    pub options: Arc<[Arc<PickedCompletion>]>,
    pub filter: bool,
    /// Fallback commit keys in UTF-16. Only single-unit entries can match.
    pub commit_characters: Vec<Vec<u16>>,
    /// Optional test for reuse after typing or backward deletion. If this
    /// test is absent or fails, the driver tries the update hook, if any,
    /// before it queues a new query.
    pub valid_for: Option<CompletionValidity>,
}

impl CompletionSourceResult {
    /// Borrow this result for the ready session. Pass the original query
    /// position. Publish it only for the snapshot that supplied the result.
    pub fn ready(&self, position: usize) -> ReadyCompletionResult<'_> {
        self.ready_for(self.from..self.to.unwrap_or(position))
    }

    pub(super) fn ready_for(&self, range: Range<usize>) -> ReadyCompletionResult<'_> {
        ReadyCompletionResult {
            range,
            options: &self.options,
            filter: self.filter,
            commit_characters: &self.commit_characters,
        }
    }

    /// Check the mapped range when the provider allows reuse.
    pub fn is_valid_for(
        &self,
        state: &EditorState,
        range: Range<usize>,
    ) -> Result<bool, EditError> {
        let Some(valid) = &self.valid_for else {
            return Ok(false);
        };
        Ok(valid(&state.slice_doc(range.clone())?, range, state))
    }
}

/// An opt-in source result with synchronous hooks. Return the same `Arc` to
/// keep its identity, or a new one to replace the options, validity, or hooks.
/// Hooks run on the session owner during updates and deferred replay. Do not
/// block in a hook. Plain [`CompletionSourceResult`] literals do not need to change.
#[derive(Clone)]
pub struct CompletionResultWithHooks {
    pub result: CompletionSourceResult,
    pub map: Option<CompletionResultMap>,
    pub update: Option<CompletionResultUpdate>,
    pub get_match: Option<CompletionGetMatch>,
}

impl From<CompletionSourceResult> for CompletionResultWithHooks {
    fn from(result: CompletionSourceResult) -> Self {
        Self {
            result,
            map: None,
            update: None,
            get_match: None,
        }
    }
}

/// Supply the highlight ranges for a completion's visible label. The second
/// argument is the stock match on the original label for a filtered display
/// label, or `None` for an unfiltered option. Ordinary filtered labels keep
/// their stock highlights. The source session calls this before sorting and
/// deduplication and checks the returned UTF-16 ranges.
pub type CompletionGetMatch =
    Arc<dyn Fn(&PickedCompletion, Option<&[Range<usize>]>) -> Vec<Range<usize>> + Send + Sync>;

/// Map result data through a nonempty change description before the driver
/// checks the caret or validity. Reset transactions discard the result without
/// mapping. Return `None` to discard it from the hook. The driver tracks the
/// replacement range separately:
/// the returned `from` and `to` do not change that range during mapping.
pub type CompletionResultMap = Arc<
    dyn Fn(&Arc<CompletionResultWithHooks>, &ChangeDesc) -> Option<Arc<CompletionResultWithHooks>>
        + Send
        + Sync,
>;

/// The accepted editor snapshot and caret for an update hook, including during
/// replay. The caret counts UTF-16 units. `explicit` is always false here,
/// even when the source was queried explicitly.
pub struct CompletionUpdateContext<'a> {
    pub state: &'a EditorState,
    pub position: usize,
    pub explicit: bool,
}

/// After typing or backward deletion, update an eligible result that the
/// validity check did not keep. Receives the result after mapping and its
/// mapped UTF-16 range. The returned `from` and `to` replace that range, with
/// `None` for `to` defaulting to the context caret. Return `None` to query again.
pub type CompletionResultUpdate = Arc<
    dyn Fn(
            &Arc<CompletionResultWithHooks>,
            Range<usize>,
            CompletionUpdateContext<'_>,
        ) -> Option<Arc<CompletionResultWithHooks>>
        + Send
        + Sync,
>;

/// Provide one synchronous source at every position. Language packages can
/// instead register the same type in their positional `autocomplete` data.
pub fn completion_source(source: CompletionSource) -> Extension {
    source_extension(source)
}

/// Provide one synchronous source with result hooks at every position.
pub fn completion_source_with_hooks(source: CompletionSourceWithHooks) -> Extension {
    source_extension(source)
}

/// Provide one deferred source at every position. Language packages can
/// instead register the same type in their positional `autocomplete` data.
pub fn deferred_completion_source(source: DeferredCompletionSource) -> Extension {
    source_extension(source)
}

fn source_extension(source: impl Send + Sync + 'static) -> Extension {
    let data = Arc::new(LanguageData::default().with("autocomplete", source));
    language_data_provider(move |_, _, _| vec![data.clone()])
}

/// Read sources of type [`CompletionSource`] at an exact position, in
/// language-data precedence order. Use the preceding side of a boundary.
/// This does not call the sources or install a session.
pub fn completion_sources_at(
    state: &EditorState,
    position: usize,
) -> Result<Vec<CompletionSource>, ConfigurationError> {
    state.language_data_at("autocomplete", position, Assoc::Before)
}

/// The pinned `completeFromList` source for exact UTF-16 string completions.
/// This source does not filter the options or track results across edits.
#[derive(Debug)]
pub struct ListSource {
    options: Arc<[Arc<PickedCompletion>]>,
    validity: ListPrefix,
}

impl ListSource {
    pub fn new(options: Vec<Arc<PickedCompletion>>) -> Self {
        let validity = ListPrefix::new(options.iter().map(|option| option.label.iter().copied()));
        Self {
            options: options.into(),
            validity,
        }
    }

    /// Use this list as an owned source without copying options on each query.
    pub fn into_source(self) -> CompletionSource {
        let list = Arc::new(self);
        let valid: CompletionValidity = {
            let list = list.clone();
            Arc::new(move |text, _, _| list.validity.valid(text.iter().copied()))
        };
        Arc::new(move |state, position, explicit| {
            Ok(list
                .complete_at(state, position, explicit)
                .map(|result| CompletionSourceResult {
                    from: result.ready.range.start,
                    to: None,
                    options: list.options.clone(),
                    filter: result.ready.filter,
                    commit_characters: Vec::new(),
                    valid_for: Some(valid.clone()),
                }))
        })
    }

    /// Find the prefix before `position` within the last 250 units of its
    /// logical line, as in the fixed-list use of `CompletionContext.matchBefore`.
    /// Return all options with the matched range, or an empty range at the
    /// caret for an explicit request without a match. Return `None` for an
    /// implicit miss or a position outside the document.
    pub fn complete_at(
        &self,
        state: &EditorState,
        position: usize,
        explicit: bool,
    ) -> Option<ListSourceResult<'_>> {
        let line = state.text().line_at(position)?;
        let start = line.range.start.max(position.saturating_sub(PREFIX_WINDOW));
        let mut prefix: Vec<_> = state.text().iter_units(start..position).ok()?.collect();
        // Find the earliest start of a suffix. Any unit, including a low
        // surrogate cut off from its high surrogate, can start a match.
        let mut offset = None;
        for (at, &unit) in prefix.iter().enumerate().rev() {
            if self.validity.accepts(unit, true) {
                offset = Some(at);
            }
            if !self.validity.accepts(unit, false) {
                break;
            }
        }
        let offset = offset.or_else(|| explicit.then_some(prefix.len()))?;
        prefix.drain(..offset);
        Some(ListSourceResult {
            ready: ReadyCompletionResult {
                range: start + offset..position,
                options: &self.options,
                filter: true,
                commit_characters: &[],
            },
            prefix,
            validity: &self.validity,
        })
    }
}

/// One fixed-list result, borrowing its source's options and validity rule.
#[derive(Debug)]
pub struct ListSourceResult<'a> {
    /// The replacement range and all options in source order. The range ends
    /// at the query position because `completeFromList` does not set `to`.
    pub ready: ReadyCompletionResult<'a>,
    /// Exact matched units. Empty on explicit fallback.
    pub prefix: Vec<u16>,
    validity: &'a ListPrefix,
}

impl ListSourceResult<'_> {
    /// Test the entire caller-supplied range in the current snapshot. Render
    /// stored breaks with the state's separator, and do not clip to the
    /// prefix window. Return an error for an invalid range.
    pub fn valid_for(&self, state: &EditorState, range: Range<usize>) -> Result<bool, EditError> {
        Ok(self.validity.valid(state.slice_doc(range)?.into_iter()))
    }
}

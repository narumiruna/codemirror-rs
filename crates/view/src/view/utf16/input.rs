//! Ordered ordinary text input from `@codemirror/view` 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::{
    cell::OnceCell,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Facet, PreparedTransaction,
        SelectionRange, Text, TextInput, TransactionPlan,
    },
};

use super::{ATOMIC_RANGES, EditorView, TransactionStep, ViewUpdate};

/// A host-routed replacement in UTF-16 units and its starting snapshot.
pub struct InputChange<'a> {
    state: &'a EditorState,
    range: Range<usize>,
    text: &'a Text,
    selection: Option<SelectionRange>,
    default: OnceCell<Result<PreparedTransaction<'a>, EditError>>,
}

impl<'a> InputChange<'a> {
    fn new(
        state: &'a EditorState,
        range: Range<usize>,
        text: &'a Text,
        selection: Option<SelectionRange>,
    ) -> Result<Self, EditError> {
        validate_replacement(state, &range, text, selection)?;
        Ok(Self {
            state,
            range,
            text,
            selection,
            default: OnceCell::new(),
        })
    }

    pub fn state(&self) -> &'a EditorState {
        self.state
    }

    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The exact replacement payload, including stored line breaks and lone surrogates.
    pub fn text(&self) -> &'a Text {
        self.text
    }

    /// Prepare the stock default on first use. Subsequent reads, including
    /// from other handlers, return the same candidate or error. Preparation
    /// runs the state's transaction hooks but does not accept the edit.
    pub fn default_transaction(&self) -> Result<&PreparedTransaction<'a>, EditError> {
        self.default
            .get_or_init(|| self.prepare_default())
            .as_ref()
            .map_err(|error| *error)
    }

    fn prepare_default(&self) -> Result<PreparedTransaction<'a>, EditError> {
        let state = self.state;
        let main = state.selection().main();
        let range = &self.range;
        let end = range.start + self.text.len();
        let atomic = at_atomic_edge(state, range)?;
        let plan = if !atomic
            && range.start >= main.from()
            && range.end <= main.to()
            && range.len() >= (main.to() - main.from()).div_ceil(3)
            && self
                .selection
                .is_none_or(|sel| sel.is_empty() && sel.head() == end)
        {
            // View expands the edit to the main range, then renders and
            // reparses that text with the state separator before repeating it.
            let replacement = state.text().slice(main.from()..main.to())?.replace(
                range.start - main.from()..range.end - main.from(),
                self.text,
            )?;
            let units = replacement.slice_units(0..replacement.len(), state.line_break())?;
            state
                .replace_selection(TextInput::Units(&units))?
                .into_plan()
        } else {
            let changes = ChangeSet::of(
                state.text().len(),
                [Change::new(range.clone(), self.text.clone())],
            )?;
            // The atomic branch supplies a bare cursor to State's spec
            // resolver, which keeps its position but drops its association.
            let selection = if atomic {
                Some(EditorSelection::single(end, end))
            } else {
                self.selection
                    .map(|sel| state.selection().replace_range(sel, None))
                    .transpose()?
            };
            TransactionPlan {
                selection,
                ..TransactionPlan::new(changes)
            }
        };
        let mut spec = plan.as_spec();
        spec.user_event = Some("input.type");
        spec.scroll_into_view = true;
        state.prepare_transaction(&[spec])
    }

    fn into_default(self) -> Result<PreparedTransaction<'a>, EditError> {
        self.default_transaction()?;
        self.default.into_inner().expect("default was prepared")
    }
}

/// A decision for this input. Only `Pass` continues to the next handler.
#[derive(Debug)]
pub enum InputHandling<'a> {
    Pass,
    /// Stop without publishing an update.
    Consume,
    /// Stop and accept the same candidate exposed by [`InputChange::default_transaction`].
    UseDefault,
    /// Stop and accept a prepared edit from the input's exact starting snapshot.
    /// The view adds no metadata and does not resolve transaction hooks again.
    Propose(Box<PreparedTransaction<'a>>),
    /// Stop and prepare a second edit against the cached default result.
    /// The plan's changes and selection use that result's coordinates.
    /// Resolve the second edit's hooks separately, then publish both edits
    /// in one view update. An invalid result before acceptance publishes none.
    CompleteDefault(Box<TransactionPlan>),
}

type Handler =
    Arc<dyn for<'a> Fn(&InputChange<'a>) -> Result<InputHandling<'a>, EditError> + Send + Sync>;
static INPUT_HANDLERS: LazyLock<Facet<Handler, Vec<Handler>>> = LazyLock::new(Facet::collect);

/// Register an ordinary input handler in extension precedence order.
/// A handler can inspect the default, complete it, or prepare an alternative.
/// It must not apply candidates itself. An error stops input without publication.
pub fn input_handler(
    handler: impl for<'a> Fn(&InputChange<'a>) -> Result<InputHandling<'a>, EditError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    INPUT_HANDLERS.of(Arc::new(handler))
}

impl EditorView {
    /// Offer an already-routed ordinary text replacement to input handlers.
    /// The host decides whether input is allowed. Positions count UTF-16 units.
    /// The range is in the starting document. `selection`, when present, is
    /// the primary range after this exact replacement alone. Invalid supplied
    /// coordinates are an error before any handler runs.
    ///
    /// If all handlers pass, accept the stock default. An edit at a skipped
    /// atomic edge sets a single caret after the insert. An edit within the
    /// main range that covers at least one third of it repeats at all ranges
    /// if the supplied selection is absent or is a caret at the insert end.
    /// That rule keeps the main range's untouched text and reparses the
    /// combined payload as State does. Otherwise, replace the exact range
    /// without parsing. If a main selection is supplied, keep the other
    /// ranges at their old coordinates. Otherwise map the old selection.
    /// The default requests scrolling and carries `input.type`.
    ///
    /// Return no update on consumption. Reject a proposal from a different
    /// snapshot before accepting it. This path does not infer DOM edits,
    /// composition, or keyboard events.
    pub fn apply_input(
        &mut self,
        range: Range<usize>,
        text: &Text,
        selection: Option<SelectionRange>,
    ) -> Result<Option<ViewUpdate>, EditError> {
        let start = self.state().clone();
        let input = InputChange::new(&start, range, text, selection)?;
        for handler in start.facet(&INPUT_HANDLERS)?.iter() {
            match handler(&input)? {
                InputHandling::Pass => continue,
                InputHandling::Consume => return Ok(None),
                InputHandling::UseDefault => break,
                InputHandling::Propose(candidate) => {
                    return self.dispatch_prepared(*candidate).map(Some);
                }
                InputHandling::CompleteDefault(plan) => {
                    let first = input.into_default()?;
                    let intermediate = first.state()?.clone();
                    let second = intermediate.prepare_transaction(&[plan.as_spec()])?;
                    second.state()?;
                    return self.update([
                        TransactionStep::apply(first)?,
                        TransactionStep::apply(second)?,
                    ]);
                }
            }
        }
        self.dispatch_prepared(input.into_default()?).map(Some)
    }
}

pub(super) fn validate_replacement(
    state: &EditorState,
    range: &Range<usize>,
    text: &Text,
    selection: Option<SelectionRange>,
) -> Result<(), EditError> {
    let length = state.text().len();
    if range.start > range.end || range.end > length {
        return Err(EditError::InvalidRange);
    }
    let after = (length - range.len())
        .checked_add(text.len())
        .ok_or(EditError::LengthOverflow)?;
    if selection.is_some_and(|range| range.from().max(range.to()) > after) {
        return Err(EditError::InvalidSelection);
    }
    Ok(())
}

pub(super) fn at_atomic_edge(state: &EditorState, range: &Range<usize>) -> Result<bool, EditError> {
    let main = state.selection().main();
    let before = range.start < main.from();
    Ok(((range.is_empty() && before) || range.start > main.to())
        && skip_atoms(state, if before { main.from() } else { main.to() }, before)? == range.start)
}

fn skip_atoms(state: &EditorState, mut pos: usize, backward: bool) -> Result<usize, EditError> {
    let atoms = state.facet(&ATOMIC_RANGES)?;
    if atoms.iter().any(|set| set.end() > state.text().len()) {
        return Err(EditError::InvalidRange);
    }
    loop {
        let previous = pos;
        for set in atoms.iter() {
            set.between(pos.saturating_sub(1), pos.saturating_add(1), |span| {
                if span.from < pos && pos < span.to {
                    pos = if backward { span.from } else { span.to };
                }
                true
            });
        }
        if pos == previous {
            return Ok(pos);
        }
    }
}

use std::sync::LazyLock;

use codemirror_state::{
    Assoc, EditError, TransactionCoordinates,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Extension, PreparedTransaction, StateConfig,
        Text, TransactionPlan,
    },
};

use super::{IndentContext, IndentOptions, get_indentation, whitespace_prefix};

const MAX_PREFIX: usize = 200;

/// Reindent the selected lines after typing or accepting completion if a
/// starting language-data `indentOnInput` predicate matches the new main
/// line prefix. The rule reads indentation from the prepared result state
/// and adds the indentation changes to the same transaction.
/// This extension does not route keys, install a parser, or alter other
/// input events. A viewport attachment can only use its published syntax.
pub fn indent_on_input() -> Extension {
    static INDENT_INPUT: LazyLock<Extension> = LazyLock::new(|| {
        StateConfig::default()
            .with_candidate_filter(reindent)
            .into()
    });
    INDENT_INPUT.clone()
}

fn reindent(candidate: &PreparedTransaction<'_>) -> Result<CandidateFilterResult, EditError> {
    let plan = candidate.plan();
    if !plan.doc_changed()
        || !plan.is_user_event("input.type") && !plan.is_user_event("input.complete")
    {
        return Ok(CandidateFilterResult::Keep);
    }
    let start = candidate.start();
    let rules = start.language_data_at::<fn(&[u16]) -> bool>(
        "indentOnInput",
        start.selection().main().head(),
        Assoc::Before,
    )?;
    if rules.is_empty() {
        return Ok(CandidateFilterResult::Keep);
    }
    let doc = candidate.new_doc()?;
    let head = candidate.new_selection()?.main().head();
    let start = doc
        .line_at(head)
        .ok_or(EditError::InvalidRange)?
        .range
        .start;
    if head - start > MAX_PREFIX {
        return Ok(CandidateFilterResult::Keep);
    }
    let prefix: Vec<_> = doc.iter_units(start..head)?.collect();
    if !rules.into_iter().any(|matches| matches(&prefix)) {
        return Ok(CandidateFilterResult::Keep);
    }

    let state = candidate.state()?;
    let context = IndentContext::new(state, IndentOptions::default())?;
    let mut changes = Vec::new();
    let mut previous = None;
    for selection in state.selection().ranges() {
        let line = state
            .text()
            .line_at(selection.head())
            .ok_or(EditError::InvalidRange)?;
        let start = line.range.start;
        if previous.replace(start) == Some(start) {
            continue;
        }
        let Some(column) = get_indentation(&context, start)? else {
            continue;
        };
        let indent = context.indent_string(column);
        let end = whitespace_prefix(&line.text);
        if !line.text.iter_units(0..end)?.eq(indent.iter().copied()) {
            changes.push(Change::new(
                start..start + end,
                Text::from_lines(&[&indent])?,
            ));
        }
    }
    if changes.is_empty() {
        return Ok(CandidateFilterResult::Keep);
    }
    Ok(CandidateFilterResult::Specs(vec![
        (TransactionCoordinates::Original, plan.clone()),
        (
            TransactionCoordinates::Sequential,
            TransactionPlan::new(ChangeSet::of(doc.len(), changes)?),
        ),
    ]))
}

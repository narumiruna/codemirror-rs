//! Stylesheet adapters for the shared timed parse context.
use crate::{
    ConfigurationError,
    language::lezer::{LrParseOutput, LrUnitParseJob, ParseError, session::PhysicalFragments},
    utf16::{ChangeDesc, Text},
};
use std::sync::Arc;

pub(in crate::language) use crate::language::lezer::timed::{Timed, stock_budget};
pub(in crate::language) trait Style: Clone {
    type Syntax;
    fn grammar(&self) -> crate::language::template_mixed::Grammar;
    fn job(&self, units: Vec<u16>) -> LrUnitParseJob {
        let (parser, rows, kind, strict) = self.grammar();
        LrUnitParseJob::new(units, rows, kind, |u| {
            crate::language::lezer::session::RecoveringSession::new_lr_units(parser, u, strict)
        })
    }
    fn snapshot(&self, text: &Text, output: LrParseOutput) -> Self::Syntax;
}

/// Full installed parse. A direct attachment has no private viewport state.
pub(in crate::language) fn direct<L: Style>(
    language: &L,
    text: &Text,
    previous: Option<(&crate::language::lezer::SyntaxTree, &ChangeDesc)>,
) -> Result<Arc<L::Syntax>, ConfigurationError> {
    let mut job = language.job(text.to_units());
    job.session().track_fragment_objects();
    if let Some((tree, changes)) = previous {
        let mapped = PhysicalFragments::default()
            .add_tree(tree.raw())
            .apply_changes(changes.gaps(), changes.length(), changes.new_length());
        job.session().use_physical_fragments(&mapped);
    }
    let out = job
        .advance(text.len(), usize::MAX)
        .map_err(ConfigurationError::StrictSyntax)?
        .output
        .expect("unlimited stylesheet parse");
    Ok(Arc::new(language.snapshot(text, out)))
}

pub(in crate::language) fn mounted_job(
    grammar: crate::language::template_mixed::Grammar,
    source: &[u16],
    ranges: &[std::ops::Range<usize>],
    fragments: &[crate::language::BodyFragment<'_>],
) -> Result<LrUnitParseJob, ParseError> {
    let (parser, rows, kind, strict) = grammar;
    let origin = ranges[0].start;
    let end = ranges.last().unwrap().end;
    let local: Vec<_> = ranges
        .iter()
        .map(|r| r.start - origin..r.end - origin)
        .collect();
    let mut job = crate::language::lezer::session::RecoveringSession::new_lr_unit_ranges(
        parser,
        source[origin..end].to_vec(),
        &local,
        strict,
    )?;
    job.track_fragment_objects();
    job.use_mounted_fragments(crate::language::body_fragments::physical_gaps(
        fragments, origin,
    ));
    Ok(LrUnitParseJob::with_session(job, end - origin, rows, kind))
}

impl<L: Style> crate::language::lezer::timed::TimedLanguage for L {
    type Syntax = L::Syntax;
    type Job = LrUnitParseJob;
    fn job(&self, units: Vec<u16>) -> LrUnitParseJob {
        Style::job(self, units)
    }
    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        Style::snapshot(self, text, out)
    }
}

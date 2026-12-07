//! Byte stylesheet parsing. Only the LR runtime can validate a saved frontier.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use crate::language::lezer::{
    ParseError, Parser, ReuseStats, SyntaxTree, session::RecoveringSession,
};

use super::input::Input;

pub(in crate::language) enum History {
    Lr(Box<SyntaxTree>),
    Glr {
        // A completed session has no live parser. The token cache in its read-only
        // checkpoint is Send but not Sync. Do not hold the lock while parsing.
        seed: Arc<Mutex<RecoveringSession>>,
        resumed_at: Option<usize>,
    },
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lr(tree) => tree.fmt(f),
            Self::Glr { resumed_at, .. } => f
                .debug_struct("Glr")
                .field("resumed_at", resumed_at)
                .finish_non_exhaustive(),
        }
    }
}

impl History {
    pub(in crate::language) fn reuse_stats(&self) -> ReuseStats {
        match self {
            Self::Lr(tree) => tree.reuse_stats(),
            Self::Glr { .. } => ReuseStats::default(),
        }
    }

    pub(in crate::language) fn recovery_resume(&self) -> Option<usize> {
        match self {
            Self::Glr { resumed_at, .. } => *resumed_at,
            Self::Lr(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::language) enum Boundary {
    Rule,
    Declaration,
    Indented,
}

impl Boundary {
    // These are capture hints, not grammar boundaries. A delimiter in a string
    // cannot justify reuse. The runtime requires a converged stack and checks
    // every observed byte, lookahead, EOF and the work budget on each fork.
    fn cutoffs(self, text: &str) -> impl Iterator<Item = usize> + '_ {
        text.match_indices(match self {
            Self::Rule => '}',
            Self::Declaration => ';',
            Self::Indented => '\n',
        })
        .filter_map(move |(at, _)| {
            let tail = &text[at + 1..];
            (!tail.is_empty()
                && (!matches!(self, Self::Indented) || !tail.starts_with(char::is_whitespace)))
            .then_some(at)
        })
    }
}

pub(in crate::language) fn parse<T>(
    input: &Input<'_>,
    parser: &'static Parser,
    boundary: Boundary,
    previous: Option<(&History, usize)>,
    flatten: impl FnOnce(&SyntaxTree) -> T,
) -> Result<(T, Option<History>), ParseError> {
    let text = input.text.as_ref();
    let fragment = previous.and_then(|(history, end)| match history {
        History::Lr(tree) => Some(input.fragment(tree, end)),
        History::Glr { .. } => None,
    });
    if let Ok(tree) = parser.parse_incremental(text, fragment) {
        return Ok((flatten(&tree), Some(History::Lr(Box::new(tree)))));
    }
    if let Some((History::Glr { seed, .. }, end)) = previous {
        let fork = seed
            .lock()
            .unwrap()
            .fork_completed_prefix(text.to_owned(), input.prefix_end(end));
        if let Some(mut fork) = fork {
            let resumed_at = fork.position();
            if let Ok(tree) = finish(&mut fork, text.len()) {
                return Ok((
                    flatten(&tree),
                    Some(History::Glr {
                        seed: seed.clone(),
                        resumed_at,
                    }),
                ));
            }
        }
    }
    let mut job = if matches!(boundary, Boundary::Indented) {
        RecoveringSession::new_contextual(parser.raw(), text.to_owned(), false, true)
    } else {
        RecoveringSession::new_tracked_lezer(parser.raw(), text.to_owned(), false)
    };
    job.enable_completed_prefix();
    // Try the first two item ends. At the first one error recovery may still
    // have competing stacks. Never require the optional stage to succeed.
    for at in boundary.cutoffs(text).take(2) {
        match job.advance(at, usize::MAX).map(|step| step.output) {
            Ok(Some((tree, true))) => return Ok((flatten(&SyntaxTree::from_raw(tree)), None)),
            Ok(_) => (),
            // A failed staged close leaves the live frontier intact.
            Err(_) if job.position().is_some() => break,
            Err(error) => return Err(error),
        }
    }
    let tree = finish(&mut job, text.len())?;
    let history = job.completed_prefix().map(|_| History::Glr {
        seed: Arc::new(Mutex::new(job)),
        resumed_at: None,
    });
    Ok((flatten(&tree), history))
}

fn finish(job: &mut RecoveringSession, end: usize) -> Result<SyntaxTree, ParseError> {
    let step = job.advance(end, usize::MAX)?;
    let (tree, done) = step.output.expect("unlimited rounds to EOF");
    debug_assert!(done);
    Ok(SyntaxTree::from_raw(tree))
}

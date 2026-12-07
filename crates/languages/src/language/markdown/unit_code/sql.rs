use super::{HashMap, ParseError, Range};
use crate::language::BodyFragment;
use crate::language::sql::{SqlDonorSelection, SqlLanguage, SqlOwnedJob, SqlRangeParseOutput};
use std::sync::Arc;

/// Keep the publication's original document origin even when the whole fence moves.
#[derive(Clone)]
pub(in crate::language::markdown) struct Fence {
    origin: usize,
    partial: bool,
    pub output: Arc<SqlRangeParseOutput>,
}

pub(super) struct Job {
    inner: SqlOwnedJob,
    origin: usize,
    partial: bool,
}

impl Job {
    pub fn start(
        language: &SqlLanguage,
        ranges: &[Range<usize>],
        input: &[u16],
        stop: Option<usize>,
        shared: &mut Option<Arc<[u16]>>,
        seeds: Option<&HashMap<usize, Fence>>,
        fragments: &[BodyFragment<'_>],
    ) -> Result<Self, ParseError> {
        let mut maps = Vec::new();
        let mut selections = Vec::new();
        if let Some(seeds) = seeds {
            for f in fragments {
                let Some(seed) = seeds.values().find(|s| Arc::ptr_eq(&s.output.tree, f.tree))
                else {
                    continue;
                };
                let end = f.old_range.end.min(seed.output.tree.root().range().end);
                if end <= f.old_range.start {
                    continue;
                }
                let before = seed.origin + f.old_range.start..seed.origin + end;
                let after = f.new_range.start..f.new_range.start + before.len();
                maps.push((
                    seed,
                    (before, after),
                    f.open_start,
                    f.open_end || seed.partial,
                ));
            }
            selections.extend(maps.iter().map(|(seed, map, left, right)| {
                SqlDonorSelection::interval(&seed.output, map, *left, *right)
            }));
        }
        let input = shared.get_or_insert_with(|| input.into()).clone();
        let inner = SqlOwnedJob::start(language, input, ranges.to_vec(), false, &selections, stop)?;
        Ok(Self {
            origin: ranges[0].start,
            partial: stop.is_some(),
            inner,
        })
    }

    pub fn advance(&mut self, rounds: usize) -> Result<(usize, Option<Fence>), ParseError> {
        let (used, out) = self.inner.run(rounds)?;
        Ok((
            used,
            out.map(|output| Fence {
                origin: self.origin,
                partial: self.partial,
                output: Arc::new(output),
            }),
        ))
    }
}

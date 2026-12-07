use super::*;

/// Resumable SQL parse over selected UTF-16 ranges. Positions in this API
/// are document offsets; the resulting tree starts at the first range.
pub struct SqlRangeSession<'p, 's> {
    live: Option<Glr<'p, 's>>,
    pub(super) grafts: Grafts,
    pub(super) copies: Option<Vec<SqlRecordCopy>>,
    raw: &'s [u16],
    ranges: Vec<Range<usize>>,
    origin: usize,
    doc_len: usize,
}
impl<'p, 's> SqlRangeSession<'p, 's> {
    pub fn new(
        parser: &'p Parser,
        source: &'s [u16],
        ranges: &[Range<usize>],
        strict: bool,
        cache: &SqlRangeFragments,
        gaps: &[Gap],
    ) -> Result<Self, ParseError> {
        let input = Parser::lr_ranged_source(Cow::Borrowed(source), ranges)?;
        let origin = ranges.first().map_or(0, |r| r.start);
        let raw = &source[origin..origin + input.len()];
        let gaps = if cache.explicit {
            Vec::new()
        } else {
            range_gaps(cache, ranges, gaps, source.len())
        };
        let grafts = cache.fragments.select_mapped(
            parser,
            parser.buffer_length(),
            None,
            &Source::Units(Cow::Borrowed(raw)),
            gaps.iter().map(|(g, l, r)| (g, *l, *r, false)),
        );
        let mut parse = Glr::with_source(parser, input, parser.lr_unit_mode(strict));
        parse.enable_retained_layout();
        Ok(Self {
            live: Some(parse),
            grafts,
            copies: None,
            raw,
            ranges: ranges.into(),
            origin,
            doc_len: source.len(),
        })
    }
    pub fn position(&self) -> usize {
        self.origin + self.live.as_ref().map_or(self.raw.len(), |p| p.cursor.byte)
    }
    pub fn advance(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<Option<(SyntaxTree, bool, usize, SqlRangeFragments)>, ParseError> {
        let origin = self.origin;
        self.step(cutoff, rounds).map_err(|e| match e {
            ParseError::InvalidTokenEnd { offset, end } => ParseError::InvalidTokenEnd {
                offset: origin + offset,
                end: origin.saturating_add(end),
            },
            _ => e.map_offset(|p| p + origin),
        })
    }
    fn step(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<Option<(SyntaxTree, bool, usize, SqlRangeFragments)>, ParseError> {
        let Some(parse) = self.live.as_mut() else {
            return Ok(None);
        };
        for used in 0..=rounds {
            if self.origin + parse.cursor.byte > cutoff {
                let cap = parse.parser.buffer_length();
                let tree = parse.stage_sql()?.0;
                return Ok(Some(self.output(tree, cap, false)));
            }
            if used == rounds {
                break;
            }
            if let Some(roots) = parse.round_with_sql(Some(&mut self.grafts))? {
                let parse = self.live.take().unwrap();
                let cap = parse.parser.buffer_length();
                let tree = parse.finish_with_layout(roots, true)?.0;
                return Ok(Some(self.output(tree, cap, true)));
            }
        }
        Ok(None)
    }

    fn output(
        &mut self,
        tree: SyntaxTree,
        cap: usize,
        complete: bool,
    ) -> (SyntaxTree, bool, usize, SqlRangeFragments) {
        let end = tree.root().range().end;
        let out = finish_publication(
            tree,
            Some(Source::Units(Cow::Borrowed(&self.raw[..end]))),
            &self.grafts,
            cap,
            |i, old, start| {
                if let Some(copies) = &mut self.copies {
                    copies.push((i, old, start));
                }
            },
        );
        let ranges = if complete {
            std::mem::take(&mut self.ranges)
        } else {
            let stop = end + self.origin;
            self.ranges
                .iter()
                .take_while(|r| r.start < stop)
                .map(|r| r.start..r.end.min(stop))
                .collect()
        };
        (
            out.tree,
            complete,
            out.reused,
            SqlRangeFragments {
                fragments: out.fragments,
                ranges,
                doc_len: self.doc_len,
                explicit: !complete || self.copies.is_some(),
            },
        )
    }
}

//! Advance the outer LR parse and both direct mounts in `parseMixed` order.
use super::{FrontmatterMount, YamlUnitFrontmatter, selected_ranges};
use crate::{
    language::{
        lezer::{ParseError, SyntaxTree, timed::TimedJob},
        yaml::YamlUnitParseJob,
    },
    language_data::yaml_language,
};
use codemirror_syntax::session::RecoveringSession;
use std::{collections::VecDeque, ops::Range, sync::Arc};

/// One bounded parser for a direct mount. Positions, cutoffs and errors start
/// at its first selected unit, and retain gaps. A negative cutoff precedes
/// the first unit. Each call advances once.
pub trait FrontmatterChildJob: Send {
    fn position(&self) -> usize;
    fn advance(&mut self, cutoff: Option<isize>) -> Result<Option<SyntaxTree>, ParseError>;
}

impl FrontmatterChildJob for YamlUnitParseJob {
    fn position(&self) -> usize {
        TimedJob::position(self).unwrap_or(0)
    }
    fn advance(&mut self, cutoff: Option<isize>) -> Result<Option<SyntaxTree>, ParseError> {
        if cutoff.is_some_and(|p| p < 0) {
            return self.job.stage_current();
        }
        let stop = cutoff
            .map(|p| p as usize)
            .filter(|&at| FrontmatterChildJob::position(self) > at)
            .unwrap_or(usize::MAX);
        self.advance_viewport(stop, 1)
            .map(|s| s.output.map(|out| out.tree))
    }
}

type StartBody = Box<
    dyn FnMut(&[u16], &[Range<usize>]) -> Result<Box<dyn FrontmatterChildJob>, ParseError> + Send,
>;

struct Mount {
    header: bool,
    range: Range<usize>,
    from: usize,
    origin: usize,
    seek_origin: bool,
    job: Box<dyn FrontmatterChildJob>,
}

/// A lossless `yamlFrontmatter` partial parse. No private child is exposed
/// until the outer parse and all selected children have finished.
pub struct FrontmatterUnitJob {
    input: Vec<u16>,
    ranges: Vec<Range<usize>>,
    origin: usize,
    seek_origin: bool,
    outer: Option<RecoveringSession>,
    start_body: StartBody,
    mounts: VecDeque<Mount>,
    syntax: Option<YamlUnitFrontmatter>,
    pub(super) stop: Option<usize>,
}

impl FrontmatterUnitJob {
    /// Start on ordered, nonoverlapping UTF-16 ranges. The child factory sees
    /// the original input and absolute selected ranges; it returns a local job.
    /// An empty mount receives empty input and a single empty range at zero.
    pub fn new(
        input: Vec<u16>,
        ranges: &[Range<usize>],
        start_body: impl FnMut(
            &[u16],
            &[Range<usize>],
        ) -> Result<Box<dyn FrontmatterChildJob>, ParseError>
        + Send
        + 'static,
    ) -> Result<Self, ParseError> {
        let outer = super::super::tree::wrapper_session(input.clone(), ranges)?;
        Ok(Self {
            input,
            ranges: ranges.to_vec(),
            origin: ranges.first().map_or(0, |r| r.start),
            seek_origin: ranges.first().is_some_and(|r| r.start > 0),
            outer: Some(outer),
            start_body: Box::new(start_body),
            mounts: VecDeque::new(),
            syntax: None,
            stop: None,
        })
    }

    pub(super) fn track_outer(
        &mut self,
        fragments: &codemirror_syntax::session::PhysicalFragments,
    ) {
        if let Some(outer) = &mut self.outer {
            outer.track_fragment_objects();
            outer.use_physical_fragments(fragments);
        }
    }

    /// The outer scan reports zero until it finds mounts. After that, the
    /// earliest unfinished child determines progress, in absolute units.
    pub fn parsed_pos(&self) -> usize {
        if self.outer.is_some() {
            return 0;
        }
        let mut pos = self.input.len();
        for mount in &self.mounts {
            if mount.from < pos {
                pos = pos.min(if mount.seek_origin {
                    0
                } else {
                    mount.origin + mount.job.position()
                });
            }
        }
        pos
    }

    /// Stop at an absolute position. A token may cross it. As in Lezer, a
    /// stop on a running parse can move earlier, never later.
    pub fn stop_at(&mut self, position: usize) {
        assert!(
            self.stop.is_none_or(|at| position <= at),
            "cannot raise front matter stop"
        );
        self.stop = Some(position);
    }

    /// Advance one mixed round. The round which discovers the mounts also
    /// advances the first inner parser. Finishing the last child takes one
    /// more call to return the complete mounted snapshot.
    pub fn advance(&mut self) -> Result<Option<YamlUnitFrontmatter>, ParseError> {
        // LR starts its minimum stack position at zero, even when a range
        // starts later. The first call moves to that range without scanning.
        if std::mem::take(&mut self.seek_origin) {
            return Ok(None);
        }
        if let Some(outer) = &mut self.outer {
            let stop = self
                .stop
                .filter(|&at| self.origin + outer.position().unwrap_or(0) > at)
                .map_or(usize::MAX, |at| at.saturating_sub(self.origin));
            let step = if self.stop.is_some_and(|at| at < self.origin) {
                outer.stage_current()
            } else {
                outer.advance(stop, 1)
            };
            let Some((raw, _)) = step
                .map_err(|e| e.map_offset(|at| self.origin + at))?
                .output
            else {
                return Ok(None);
            };
            self.outer = None;
            let wrapper = super::super::tree::wrapper_tree(raw);
            for (is_header, range) in
                super::holders(&wrapper, self.stop.map(|at| at.saturating_sub(self.origin)))
            {
                let from = self.origin + range.start;
                let selected = selected_ranges(&self.ranges, from..self.origin + range.end);
                let empty = 0..0;
                let (input, ranges) = if selected.is_empty() {
                    (&[][..], std::slice::from_ref(&empty))
                } else {
                    (self.input.as_slice(), selected.as_slice())
                };
                let origin = ranges[0].start;
                let job: Box<dyn FrontmatterChildJob> = if is_header {
                    Box::new(yaml_language().parse_job_utf16_ranges(input.to_vec(), ranges)?)
                } else {
                    (self.start_body)(input, ranges)?
                };
                self.mounts.push_back(Mount {
                    header: is_header,
                    range,
                    from: selected.first().map_or(from, |r| r.start),
                    origin,
                    seek_origin: origin > 0,
                    job,
                });
            }
            self.syntax = Some(YamlUnitFrontmatter::outer(wrapper));
        }
        let Some(mount) = self.mounts.front_mut() else {
            return Ok(self.syntax.take());
        };
        if std::mem::take(&mut mount.seek_origin) {
            return Ok(None);
        }
        let cutoff = self
            .stop
            .map(|at| at.min(isize::MAX as usize) as isize - mount.origin as isize);
        if let Some(tree) = mount
            .job
            .advance(cutoff)
            .map_err(|e| e.map_offset(|at| at + mount.origin))?
        {
            let syntax = self.syntax.as_mut().expect("outer parser finished");
            let mount = self.mounts.pop_front().unwrap();
            syntax.push_mount(
                mount.header,
                FrontmatterMount {
                    range: mount.range,
                    tree: Arc::new(tree),
                },
            );
        }
        Ok(None)
    }
}

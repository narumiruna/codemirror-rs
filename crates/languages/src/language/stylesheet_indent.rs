use crate::Assoc;

use super::{IndentContext, markdown::MarkdownSourceMap};

/// Keep syntax positions local, but measure indentation in the host's text.
#[derive(Clone, Copy)]
pub(super) struct StylesheetIndent<'a> {
    pub context: &'a IndentContext<'a>,
    map: Option<MarkdownSourceMap<'a>>,
}

impl<'a> StylesheetIndent<'a> {
    pub fn standalone(context: &'a IndentContext<'a>) -> Self {
        Self { context, map: None }
    }

    pub fn mounted(context: &'a IndentContext<'a>, map: MarkdownSourceMap<'a>) -> Self {
        Self {
            context,
            map: Some(map),
        }
    }

    pub fn position(self) -> Option<usize> {
        let at = self.context.position();
        if let Some(map) = self.map {
            let (segment, local) = map.segment_at(at, Assoc::After)?;
            Some(local + (at - segment.start))
        } else {
            Some(at)
        }
    }

    pub fn source(self, local: usize) -> usize {
        self.map.map_or(local, |map| map.source_offset(local))
    }

    pub fn syntax_at_line_start(self, line: usize) -> Option<usize> {
        match self.map {
            Some(map) => map.local_at_or_after(line),
            None => Some(line),
        }
    }
}

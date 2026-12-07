use crate::Assoc;

use super::{IndentContext, markdown::MarkdownSourceMap};

/// Keep syntax positions local, but measure indentation in the host's text.
#[derive(Clone, Copy)]
pub(super) struct StylesheetIndent<'a> {
    pub context: &'a IndentContext<'a>,
    offsets: Offsets<'a>,
}

#[derive(Clone, Copy)]
enum Offsets<'a> {
    Contiguous(usize),
    Markdown(MarkdownSourceMap<'a>),
}

impl<'a> StylesheetIndent<'a> {
    pub fn standalone(context: &'a IndentContext<'a>) -> Self {
        Self::contiguous(context, 0)
    }

    pub fn contiguous(context: &'a IndentContext<'a>, origin: usize) -> Self {
        Self {
            context,
            offsets: Offsets::Contiguous(origin),
        }
    }

    pub fn mounted(context: &'a IndentContext<'a>, map: MarkdownSourceMap<'a>) -> Self {
        Self {
            context,
            offsets: Offsets::Markdown(map),
        }
    }

    pub fn indentation(self, syntax: &crate::language_data::NativeSyntax) -> Option<usize> {
        use crate::language_data::NativeSyntax;
        match syntax {
            NativeSyntax::Css(doc) => doc.mounted_indentation(self),
            NativeSyntax::Less(doc) => doc.mounted_indentation(self),
            NativeSyntax::Sass(doc) => doc.mounted_indentation(self),
            _ => None,
        }
    }

    pub fn position(self) -> Option<usize> {
        let at = self.context.position();
        match self.offsets {
            Offsets::Markdown(map) => {
                let (segment, local) = map.segment_at(at, Assoc::After)?;
                Some(local + (at - segment.start))
            }
            Offsets::Contiguous(origin) => at.checked_sub(origin),
        }
    }

    pub fn source(self, local: usize) -> usize {
        match self.offsets {
            Offsets::Markdown(map) => map.source_offset(local),
            Offsets::Contiguous(origin) => origin + local,
        }
    }

    pub fn syntax_at_line_start(self, line: usize) -> Option<usize> {
        match self.offsets {
            Offsets::Markdown(map) => map.local_at_or_after(line),
            Offsets::Contiguous(origin) => Some(line.saturating_sub(origin)),
        }
    }
}

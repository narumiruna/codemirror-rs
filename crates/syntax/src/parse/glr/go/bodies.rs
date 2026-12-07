//! Use the physical Tree from the selected LR history. A balanced anonymous
//! repeat need not correspond to a traced reduction on the winning stack.
use super::super::{Glr, GlrMode};
use crate::{
    Parser, SyntaxTree,
    tree::{
        cold::wast::{Cursor, PhysicalFragments, UnitView},
        go::GoBodyFragments,
    },
};

pub(in crate::parse::glr) struct Bodies {
    parser: &'static Parser,
    strict: bool,
    len: usize,
    fragments: PhysicalFragments,
    published: GoBodyFragments,
}

impl Bodies {
    pub(in crate::parse::glr) fn new(
        parse: &mut Glr<'static, 'static>,
        previous: &GoBodyFragments,
    ) -> Option<Box<Self>> {
        let parser = parse.parser;
        let input = UnitView::new(parse.tokens.input_source())?;
        let len = parse.tokens.input_source().len();
        let strict = parse.mode == GlrMode::EditorStrict;
        let fragments = previous.for_job(parser, strict, len);
        let cursor = Cursor::composed(parser, &input, &fragments);
        parse.cold_tape.as_mut()?.wast_capture = true;
        parse.track_physical_history();
        parse.install_physical(cursor);
        Some(Box::new(Self {
            parser,
            strict,
            len,
            fragments,
            published: Default::default(),
        }))
    }

    pub(in crate::parse::glr) fn rebind(&mut self, len: usize) {
        self.len = len;
        self.fragments = Default::default();
        self.published = Default::default();
    }

    pub(in crate::parse::glr) fn publish(&mut self, tree: &SyntaxTree) {
        self.fragments = self.fragments.add_tree(tree);
        self.published =
            GoBodyFragments::published(self.parser, self.strict, self.len, self.fragments.clone());
    }

    pub(in crate::parse::glr) fn published(&self) -> GoBodyFragments {
        self.published.clone()
    }
}

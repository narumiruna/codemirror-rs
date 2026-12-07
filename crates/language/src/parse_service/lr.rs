use codemirror_state::{ChangeSet, Text};
use codemirror_syntax::{ParseError, Parser, SyntaxTree, TreeFragment, session::RecoveringSession};

use super::{ParseJob, ParseRequest, ParseStep};

/// Adapt a strict byte LR parser. One step parses the whole document. After
/// edits, offer unchanged gaps from the last published tree, including across
/// multiple edits without publication. The parser verifies its own reuse
/// conditions. A parse error does not replace the last tree or its edit map.
/// This does not interrupt a scan or implement upstream fragment selection.
pub fn incremental_lr(parser: &Parser) -> impl ParseJob<Tree = SyntaxTree, Error = ParseError> {
    IncrementalLr(parser)
}

struct IncrementalLr<'a>(&'a Parser);

impl ParseJob for IncrementalLr<'_> {
    type Tree = SyntaxTree;
    type Error = ParseError;

    fn advance(
        &mut self,
        request: ParseRequest<'_, SyntaxTree>,
    ) -> Result<ParseStep<SyntaxTree>, ParseError> {
        let mut fragments = Vec::new();
        if let Some((snapshot, changes)) = request.previous.zip(request.changes_since_previous) {
            fragments.extend(changes.gaps().map(|(old_range, new_range)| TreeFragment {
                tree: snapshot.tree(),
                old_range,
                new_range,
            }));
        }
        let tree = self
            .0
            .parse_incremental_fragments(request.text.as_str(), &fragments)?;
        Ok(ParseStep::publish(tree, request.text.len()))
    }

    fn restart(&mut self) {}
}

/// Adapt a resumable LR parser. `start` must return a byte session on the exact
/// supplied string, without line normalization. Each step runs at most one
/// position round and stages a tree when it reaches the requested prefix. A
/// token or a staged tree can extend beyond the requested end. Edits retain
/// a frontier only if the session verifies the unchanged input and work cap.
pub fn viewport_lr(
    start: impl FnMut(String) -> RecoveringSession,
) -> impl ParseJob<Tree = SyntaxTree, Error = ParseError> {
    ViewportLr {
        start,
        session: None,
    }
}

struct ViewportLr<F> {
    start: F,
    session: Option<RecoveringSession>,
}

impl<F: FnMut(String) -> RecoveringSession> ParseJob for ViewportLr<F> {
    type Tree = SyntaxTree;
    type Error = ParseError;

    fn advance(
        &mut self,
        request: ParseRequest<'_, SyntaxTree>,
    ) -> Result<ParseStep<SyntaxTree>, ParseError> {
        let session = self
            .session
            .get_or_insert_with(|| (self.start)(request.text.as_str().to_owned()));
        let step = session.advance(request.upto, 1)?;
        Ok(match step.output {
            None => ParseStep::Pending,
            Some((tree, complete)) => ParseStep::publish(
                tree,
                if complete {
                    request.text.len()
                } else {
                    request.upto
                },
            ),
        })
    }

    fn restart(&mut self) {
        self.session = None;
    }

    fn changed(&mut self, text: &Text, changes: &ChangeSet) {
        if let Some(session) = &mut self.session
            && let Some((first, _)) = changes.changes().next()
            && !session.rebind_unread_tail(text.as_str().to_owned(), first.start)
        {
            self.restart();
        }
    }
}

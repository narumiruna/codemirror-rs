use std::{cell::RefCell, ops::Range, sync::LazyLock};

use crate::{
    Assoc,
    autocomplete::brackets::utf16::{CloseBracketSyntax, close_bracket_syntax_provider},
    language::{
        markdown::{MarkdownUnitSyntax, markdown_syntax_utf16},
        unit_language::{self, UnitSyntax},
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    utf16::Extension,
};

use super::UnitNode;

pub(crate) fn unit_quote_provider() -> Extension {
    // Install once for all built-in LR unit attachments. Only the active
    // language has a syntax snapshot, even when several are installed.
    static PROVIDER: LazyLock<Extension> = LazyLock::new(|| {
        close_bracket_syntax_provider(|state, visit| {
            if let Some(wrapper) =
                yaml_frontmatter_syntax_utf16(state).expect("resolved front matter syntax")
            {
                visit(&UnitQuoteTree::new(UnitNode::frontmatter(&wrapper)));
                return;
            }
            match unit_language::syntax(state).expect("resolved LR unit syntax") {
                Some(UnitSyntax::Json(json)) => visit(json.as_ref()),
                None => {
                    if let Some(markdown) =
                        markdown_syntax_utf16(state).expect("resolved Markdown syntax")
                    {
                        visit(&UnitQuoteTree {
                            root: Root::Markdown(&markdown),
                            paths: RefCell::new(Vec::new()),
                        });
                    }
                }
                Some(syntax) => visit(&UnitQuoteTree::new(syntax.unit_root())),
            }
        })
    });
    PROVIDER.clone()
}

struct Entry<'a> {
    node: UnitNode<'a>,
    parent: Option<usize>,
}

// Borrow just the paths used by the quote query. These IDs are local to one
// call to the provider; no parent index is added to the published tree.
struct UnitQuoteTree<'a> {
    root: Root<'a>,
    paths: RefCell<Vec<Entry<'a>>>,
}

enum Root<'a> {
    Fixed(UnitNode<'a>),
    Markdown(&'a MarkdownUnitSyntax),
}

impl<'a> UnitQuoteTree<'a> {
    fn new(root: UnitNode<'a>) -> Self {
        Self {
            root: Root::Fixed(root),
            paths: RefCell::new(Vec::new()),
        }
    }

    fn add(&self, node: UnitNode<'a>, parent: Option<usize>) -> usize {
        let mut paths = self.paths.borrow_mut();
        let id = paths.len();
        paths.push(Entry { node, parent });
        id
    }
}

impl CloseBracketSyntax for UnitQuoteTree<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let mut node = match self.root {
            Root::Fixed(root) => root,
            Root::Markdown(markdown) => markdown.mounted_root_at(pos, side)?,
        };
        let root = node.range();
        if pos < root.start || pos > root.end {
            return None;
        }
        let mut parent = None;
        loop {
            let id = self.add(node, parent);
            let child = node.enter(pos, side);
            let Some(child) = child else { return Some(id) };
            parent = Some(id);
            node = child;
        }
    }

    fn range(&self, node: usize) -> Range<usize> {
        self.paths.borrow()[node].node.range()
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.paths.borrow()[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        let child = self.paths.borrow()[node].node.children().next()?;
        Some(self.add(child, Some(node)))
    }
}

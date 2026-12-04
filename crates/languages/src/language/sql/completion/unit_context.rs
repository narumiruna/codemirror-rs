use crate::{
    Assoc,
    language::lezer::{SyntaxNode, UnitNode},
    utf16::Text,
};

type Path = Vec<Vec<u16>>;

pub(super) struct UnitContext {
    pub from: usize,
    pub quoted: Option<u16>,
    pub parents: Path,
    pub empty: bool,
    pub aliases: Vec<(Vec<u16>, Path)>,
}

impl UnitContext {
    pub fn root(position: usize) -> Self {
        Self {
            from: position,
            quoted: None,
            parents: Vec::new(),
            empty: true,
            aliases: Vec::new(),
        }
    }

    pub fn at(text: &Text, root: UnitNode<'_>, position: usize) -> Option<Self> {
        let mut node = root;
        let mut statement = (node.syntax().name() == "Statement").then(|| node.absolute());
        while let Some(child) = node.enter(position, Some(Assoc::Before)) {
            if child.syntax().name() == "Statement" {
                statement = Some(child.absolute());
            }
            node = child;
        }
        let node = node.absolute();
        let mut context = Self {
            aliases: match statement {
                Some(node) => aliases(text, node)?,
                None => Vec::new(),
            },
            ..Self::root(position)
        };
        let mut previous = match node.name() {
            "Identifier" | "QuotedIdentifier" | "Keyword" => {
                context.from = node.range().start;
                if node.name() == "QuotedIdentifier" {
                    context.quoted = text.iter_units(node.range()).ok()?.next();
                }
                token_before(root, node)
            }
            "." => node,
            _ => return Some(context),
        };
        context.empty = false;
        while previous.name() == "." {
            let name = token_before(root, previous);
            if !plain_id(name) {
                break;
            }
            context.parents.push(id_name(text, name)?);
            previous = token_before(root, name);
        }
        context.parents.reverse();
        Some(context)
    }
}

fn token_before<'a>(root: UnitNode<'a>, mut node: SyntaxNode<'a>) -> SyntaxNode<'a> {
    loop {
        let start = node.range().start;
        let mut previous = root;
        while let Some(child) = previous.enter(start, Some(Assoc::Before)) {
            previous = child;
        }
        node = previous.absolute();
        if !node.name().contains("Comment") || node.range().start >= start {
            return node;
        }
    }
}

fn plain_id(node: SyntaxNode<'_>) -> bool {
    matches!(node.name(), "Identifier" | "QuotedIdentifier")
}

const OPEN: [u16; 4] = [b'`' as u16, b'\'' as u16, b'"' as u16, b'[' as u16];
const CLOSE: [u16; 4] = [b'`' as u16, b'\'' as u16, b'"' as u16, b']' as u16];

pub(super) fn quoted_span(text: &[u16]) -> bool {
    let text = match text {
        [first, rest @ ..] if OPEN.contains(first) => rest,
        _ => text,
    };
    let text = match text {
        [rest @ .., last] if CLOSE.contains(last) => rest,
        _ => text,
    };
    text.iter().copied().all(super::word)
}

fn id_name(text: &Text, node: SyntaxNode<'_>) -> Option<Vec<u16>> {
    // Syntax reads LF for a stored break. Leave literal CR and surrogate
    // units alone. The pin strips one pair of familiar delimiters, without
    // unescaping, and only when its body has no JS line terminator.
    let mut name: Vec<_> = text.iter_units(node.range()).ok()?.collect();
    if let [open, body @ .., close] = name.as_slice()
        && OPEN.contains(open)
        && CLOSE.contains(close)
        && !body.iter().any(|c| matches!(c, 10 | 13 | 0x2028 | 0x2029))
    {
        name.pop();
        name.remove(0);
    }
    Some(name)
}

fn aliases(text: &Text, statement: SyntaxNode<'_>) -> Option<Vec<(Vec<u16>, Path)>> {
    let mut aliases: Vec<(Vec<u16>, Path)> = Vec::new();
    let mut children = statement.children().peekable();
    let mut saw_from = false;
    let mut previous: Option<SyntaxNode<'_>> = None;
    while let Some(node) = children.next() {
        let keyword = if node.name() == "Keyword" {
            // The parser's keyword table can include Unicode in a custom dialect.
            Some(
                String::from_utf16(&id_name(text, node)?)
                    .unwrap_or_default()
                    .to_lowercase(),
            )
        } else {
            None
        };
        let alias = if !saw_from {
            saw_from = keyword.as_deref() == Some("from");
            None
        } else if keyword.as_deref() == Some("as") {
            children.peek().copied().filter(|node| plain_id(*node))
        } else if matches!(
            keyword.as_deref(),
            Some(
                "where"
                    | "group"
                    | "having"
                    | "order"
                    | "union"
                    | "intersect"
                    | "except"
                    | "all"
                    | "distinct"
                    | "limit"
                    | "offset"
                    | "fetch"
                    | "for"
            )
        ) {
            break;
        } else {
            plain_id(node).then_some(node)
        };
        if let Some((id, alias)) = previous.zip(alias) {
            let name = id_name(text, alias)?;
            if !name.is_empty() {
                let path = if id.name() == "CompositeIdentifier" {
                    id.children()
                        .filter(|&node| plain_id(node))
                        .map(|node| id_name(text, node))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    vec![id_name(text, id)?]
                };
                if let Some(entry) = aliases.iter_mut().find(|(key, _)| key == &name) {
                    entry.1 = path;
                } else {
                    aliases.push((name, path));
                }
            }
        }
        previous = matches!(
            node.name(),
            "Identifier" | "QuotedIdentifier" | "CompositeIdentifier"
        )
        .then_some(node);
    }
    aliases.sort_by_cached_key(|(name, _)| {
        String::from_utf16(name).map_or(u32::MAX, |name| super::object_key_order(&name))
    });
    Some(aliases)
}

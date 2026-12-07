//! Outer wrapper grammar from `@codemirror/lang-yaml` 6.1.3.
//! See `docs/licenses/codemirror-lang-yaml.txt`.

use std::{ops::Range, sync::LazyLock};

use crate::{
    Text,
    language::{
        HighlightTag,
        lezer::{
            GrammarSpec, NodeTypes, ParseError, Parser, SerializedTables, SyntaxTree, style_tags,
        },
        line_projection::NormalizedInput,
    },
};

const NAMES: &str = "⚠ Document Frontmatter DashLine FrontmatterContent Body";

static PARSER: LazyLock<Parser> = LazyLock::new(parser);
static UNIT_PARSER: LazyLock<Parser> = LazyLock::new(|| {
    parser()
        .with_pruned_recovery()
        .with_forward_unit_fragments()
});

fn parser() -> Parser {
    Parser::deserialize(GrammarSpec {
        tables: SerializedTables {
            version: 14,
            states: "!vOQOPOOO]OPO'#C_OhOPO'#C^OOOO'#Cc'#CcOpOPO'#CaQOOOOOO{OPOOOOOO'#Cb'#CbO!WOPO'#C`O!`OPO,58xOOOO-E6a-E6aOOOO-E6`-E6`OOOO'#C_'#C_OOOO1G.d1G.d",
            state_data: "!h~OXPOYROWTP~OWVXXRXYRX~OYVOXSP~OXROYROWTX~OXROYROWTP~OYVOXSX~OX[O~OXY~",
            goto: "vWPPX[beioRUOQQOR]XRXQTTOUQWQRZWSSOURYS",
            token_data: "$z~RXOYnYZ!^Z]n]^!^^}n}!O!i!O;'Sn;'S;=`!c<%lOn~qXOYnYZ!^Z]n]^!^^;'Sn;'S;=`!c<%l~n~On~~!^~!cOY~~!fP;=`<%ln~!lZOYnYZ!^Z]n]^!^^}n}!O#_!O;'Sn;'S;=`!c<%l~n~On~~!^~#bZOYnYZ!^Z]n]^!^^}n}!O$T!O;'Sn;'S;=`!c<%l~n~On~~!^~$WXOYnYZ$sZ]n]^$s^;'Sn;'S;=`!c<%l~n~On~~$s~$zOX~Y~",
        },
        node_names: NAMES,
        max_term: 10,
        repeat_node_count: 2,
        tokenizers: &[0],
        top_rule: [0, 1],
        token_prec: 67,
    })
    .expect("valid tables for the pinned YAML wrapper grammar")
}

pub(super) fn wrapper_session(
    source: Vec<u16>,
    ranges: &[Range<usize>],
) -> Result<codemirror_syntax::session::RecoveringSession, ParseError> {
    codemirror_syntax::session::RecoveringSession::new_lr_unit_ranges(
        UNIT_PARSER.raw(),
        source,
        ranges,
        false,
    )
}

pub(super) fn wrapper_tree(raw: codemirror_syntax::SyntaxTree) -> SyntaxTree {
    static ROWS: LazyLock<NodeTypes> = LazyLock::new(|| {
        NodeTypes::new(NAMES, 2, 1, &[0], |_, _, _| ()).extend(&[style_tags([(
            "DashLine",
            vec![HighlightTag::new("meta")],
        )])
        .expect("stock front matter styles")])
    });
    SyntaxTree::from_raw(raw).with_grammar_rows(ROWS.clone())
}

pub(super) fn parse_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
) -> Result<SyntaxTree, ParseError> {
    UNIT_PARSER
        .raw()
        .parse_dfa_utf16_ranges(source, ranges, false)
        .map(wrapper_tree)
}

pub(super) fn parse(
    source: &Text,
    explicit_lf: bool,
    cutoff: Option<usize>,
) -> Result<SyntaxTree, ParseError> {
    let input = if explicit_lf && !source.has_explicit_lines() {
        NormalizedInput {
            text: source.as_str().into(),
            offsets: Default::default(),
        }
    } else {
        NormalizedInput::for_text(source, true)
    };
    let mut tree = if let Some(cutoff) = cutoff {
        let stop = input.normalized_byte(cutoff);
        let mut parser = codemirror_syntax::session::RecoveringSession::new_lezer(
            PARSER.raw(),
            input.text.to_string(),
        );
        parser.advance(stop, usize::MAX).map(|step| {
            let (tree, _) = step.output.expect("fresh wrapper reached cutoff");
            SyntaxTree::from_raw(tree)
        })
    } else {
        match PARSER.parse(&input.text) {
            Err(ParseError::Ambiguous { .. } | ParseError::UnexpectedToken { .. }) => {
                PARSER.parse_recovering(&input.text)
            }
            result => result,
        }
    }
    .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
    if input.text.len() != source.len() {
        tree.project_glr_ranges(|at| input.original_byte(at));
    }
    Ok(tree)
}

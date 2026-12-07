use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        html::{
            HtmlLanguage, HtmlOptions, auto_close_tag_input_utf16, html_language,
            utf16::fresh_completion_support,
        },
        template_html_overlay::{TemplateBase, UnitMountParser},
        unit_language,
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension},
};

use super::{
    super::{
        HighlightTag, TagModifier,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrUnitFold,
            LrUnitIndent, LrUnitIndentContext, NodePropSource, NodeType, NodeTypes, OPENED_BY,
            ParseError, SyntaxTree, UNIT_FOLD, UNIT_INDENT, stock_unit_comment_fold,
            stock_unit_fold, style_tags,
        },
        utf16::is_indent_whitespace,
    },
    PhpTop, parse_raw_utf16, tables, unit_syntax,
};

/// A PHP parser configuration for exact UTF-16 input or a lossless editor.
/// Clones keep the same attachment identity.
#[derive(Clone, Debug)]
pub struct PhpLanguage {
    top: PhpTop,
    strict: bool,
    stock_template: bool,
    html_base: Option<TemplateBase>,
    rows: NodeTypes,
    metadata: Extension,
}

/// The stock unmounted PHP language (`Template`, permissive).
/// Configure [`PhpTop::Program`] to parse PHP without tags.
pub fn php_language() -> &'static PhpLanguage {
    static LANGUAGE: LazyLock<PhpLanguage> = LazyLock::new(|| PhpLanguage {
        top: PhpTop::Template,
        strict: false,
        stock_template: false,
        html_base: None,
        rows: stock_rows(),
        metadata: unit_language::metadata_provider(),
    });
    &LANGUAGE
}

/// Install the stock lossless PHP template, nested HTML parsers, completion
/// sources, and HTML tag closing. The host drives completion and input.
pub fn php_utf16_extension() -> Extension {
    // php() configures a fresh Template parser. Reuse the returned extension
    // to retain that parser across support-only changes.
    Extension::group([
        php_language().with_stock_html_overlay().utf16_extension(),
        fresh_completion_support(),
        auto_close_tag_input_utf16(),
    ])
}

impl PhpLanguage {
    /// Set the top rule and strict policy. `None` keeps the current setting.
    /// The configured node rows do not change.
    pub fn configure(&self, top: Option<PhpTop>, strict: Option<bool>) -> Self {
        Self {
            stock_template: false,
            top: top.unwrap_or(self.top),
            strict: strict.unwrap_or(self.strict),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Attach one stock HTML overlay to text outside PHP code.
    /// All PHP `Text` ranges share a permissive HTML parse with closing-tag
    /// matching disabled. Stock CSS and script parsers mount inside HTML.
    /// The parser alone does not install their completion or input extensions.
    /// `Program` can also contain text after a closing PHP tag. Direct
    /// [`Self::parse_utf16`] still returns the unmounted grammar tree.
    pub fn with_stock_html_overlay(&self) -> Self {
        let options = HtmlOptions {
            match_closing_tags: false,
            ..HtmlOptions::default()
        };
        let mut language = self.with_html_base(
            &html_language()
                .configure(Some(options), None)
                .with_stock_mounts(),
        );
        language.stock_template = self.same_configuration(php_language());
        language
    }

    /// Mount a configured lossless HTML base on all `Text` ranges. The dialect,
    /// rows, and nested routes stay active through edits. A strict base or
    /// configured JSON child error rejects the state change. This does not
    /// install support extensions or affect raw parsing.
    pub fn with_html_base(&self, base: &HtmlLanguage) -> Self {
        Self {
            stock_template: false,
            html_base: Some(TemplateBase::Html(base.clone())),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Parse all selected PHP template text ranges together with a caller-supplied parser.
    pub fn with_base_parser(&self, parser: UnitMountParser) -> Self {
        Self {
            stock_template: false,
            html_base: Some(TemplateBase::Parser(parser)),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    pub(super) fn base(&self) -> Option<&TemplateBase> {
        self.html_base.as_ref()
    }

    /// Override node properties without changing the parse rules.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            stock_template: false,
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Parser for a caller-driven mixed job using this top rule and base.
    pub fn mixed_parser(&self) -> crate::language::TemplateMixedParser {
        crate::language::TemplateMixedParser::outer(
            (
                self.top.parser().raw(),
                self.rows.clone(),
                NativeLanguage::Php,
                self.strict,
            ),
            self.html_base.clone(),
        )
    }

    /// Start a bounded outer parse with the selected top rule and node rows.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> crate::language::TemplateUnitParseJob {
        crate::language::TemplateUnitParseJob::new(
            source,
            self.top.parser(),
            self.rows.clone(),
            NativeLanguage::Php,
            self.strict,
        )
    }

    pub fn top(&self) -> PhpTop {
        self.top
    }

    /// Read the immutable grammar rows in term order, including anonymous rows.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// The stock data facet, shared by `Program` and `Template`.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        stock_facet()
    }

    /// Attach PHP syntax to a lossless editor. The stock mounted template uses
    /// [`crate::language::template_view_worker_utf16`]. Other configurations
    /// parse synchronously and preserve strict validation. Only the first unit
    /// language in precedence order parses. The parser sees one LF per stored
    /// break; it does not normalize content units. A strict error rejects the
    /// state change. When replacing an attached unit language, the winner
    /// parses the accepted text. A first install on a bare state also checks
    /// the starting text. The active root row controls metadata. HTML is
    /// opt-in via [`Self::with_stock_html_overlay`]. No completion sources
    /// or input handlers are installed.
    pub fn utf16_extension(&self) -> Extension {
        let term = match self.top {
            PhpTop::Template => tables::TEMPLATE[1],
            PhpTop::Program => tables::PROGRAM[1],
        };
        let root_data = self.rows.get(term).and_then(NodeType::data_facet);
        unit_syntax::install(self.clone(), root_data, self.metadata.clone())
    }

    /// Install a metadata row for the shared stock facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Whether the active root advertises the stock PHP facet at this unit
    /// position. An entered HTML overlay has its own facet.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// The whole document range when PHP wins, even if its root facet changed.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Php, self.data_facet())
    }

    pub(super) fn is_stock_template(&self) -> bool {
        self.stock_template
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    /// Parse exact units with this handle's rows, top rule, and strict policy.
    /// See [`parse_raw_utf16`] for offset and recovery rules.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(self.top, source, self.strict)
            .map(|tree| tree.with_node_types(NativeLanguage::Php.highlight_id(), self.rows.clone()))
    }
}

fn stock_rows() -> NodeTypes {
    const TOPS: [u16; 2] = [tables::TEMPLATE[1], tables::PROGRAM[1]];
    // These are term IDs, not names: several PHP rows have the same name.
    const EXPRESSIONS: &[u16] = &[
        2, 8, 49, 82, 84, 86, 89, 94, 95, 103, 107, 108, 112, 113, 116, 120, 126, 132, 137, 139,
        140, 154, 155, 156, 157, 160, 161, 173, 174, 188, 190, 191, 192, 193, 194, 200,
    ];
    let inside = stock_unit_fold();
    let comment = stock_unit_comment_fold();
    let colon: LrUnitFold = Arc::new(|node, _| {
        let range = node.range();
        Some(range.start + 1..range.end)
    });
    let indent_if = continued(true, &[b"else", b"elseif", b"endif"]);
    let indent_try = continued(true, &[b"catch", b"finally"]);
    let indent_statement = continued(
        false,
        &[b"endfor", b"endforeach", b"endswitch", b"endwhile"],
    );
    let indent_switch: LrUnitIndent = Arc::new(|cx| {
        let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
        let after = trim_space(&after);
        let steps = if after.starts_with(&[0x7d]) {
            0
        } else if starts_word(after, b"case") || starts_word(after, b"default") {
            1
        } else {
            2
        };
        step(cx, steps)
    });
    let indent_block: LrUnitIndent = Arc::new(|cx| {
        let node = cx.node();
        let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
        let closed = trim_space(&after).starts_with(&[0x7d]);
        match node
            .children()
            .find(|child| child.range().end > node.range().start)
        {
            Some(open) => cx.delimited_indent(open, closed),
            None => step(cx, usize::from(!closed)),
        }
    });
    let indent_step: LrUnitIndent = Arc::new(|cx| step(cx, 1));
    let no_indent: LrUnitIndent = Arc::new(|_| None);
    NodeTypes::with_tops(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        &TOPS,
        &[0],
        |term, name, props| {
            if let Some(group) = match term {
                121 | 123..=125 => Some("Type"),
                _ if EXPRESSIONS.contains(&term) => Some("Expression"),
                _ if tables::STATEMENTS.contains(&term) => Some("Statement"),
                _ => None,
            } {
                props.insert(&GROUP, vec![group.into()]);
            }
            // Keep the published mate names, including case and asymmetry.
            match term {
                67 | 68 | 71 | 200 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                70 => props.insert(&OPENED_BY, vec!["phpOpen".into()]),
                77 => props.insert(&OPENED_BY, vec!["{".into()]),
                87 => props.insert(&OPENED_BY, vec!["(".into()]),
                102 => props.insert(&OPENED_BY, vec!["#[".into()]),
                72 => props.insert(&CLOSED_BY, vec!["phpClose".into()]),
                78 => props.insert(&CLOSED_BY, vec!["}".into()]),
                88 => props.insert(&CLOSED_BY, vec![")".into()]),
                165 => props.insert(&CLOSED_BY, vec!["]".into()]),
                _ if TOPS.contains(&term) => {
                    props.insert(&LANGUAGE_DATA, Some(stock_facet().clone()))
                }
                _ => (),
            }
            let indent = match name {
                "IfStatement" => Some(&indent_if),
                "TryStatement" => Some(&indent_try),
                "SwitchBody" => Some(&indent_switch),
                "ColonBlock" | "ArrowFunction" => Some(&indent_step),
                "Block" | "EnumBody" | "DeclarationList" => Some(&indent_block),
                "String" | "BlockComment" => Some(&no_indent),
                _ if tables::STATEMENTS.contains(&term) => Some(&indent_statement),
                _ => None,
            };
            if let Some(indent) = indent {
                props.insert(&UNIT_INDENT, Some(indent.clone()));
            }
            let fold = match name {
                "Block" | "EnumBody" | "DeclarationList" | "SwitchBody" | "ArrayExpression"
                | "ValueList" => Some(&inside),
                "ColonBlock" => Some(&colon),
                "BlockComment" => Some(&comment),
                _ => None,
            };
            if let Some(fold) = fold {
                props.insert(&UNIT_FOLD, Some(fold.clone()));
            }
        },
    )
    .extend(&[stock_styles()])
}

fn stock_facet() -> &'static LanguageFacet {
    static DATA: LazyLock<LanguageFacet> =
        LazyLock::new(|| LanguageFacet::with_utf16_default(None, Some(unit_syntax::stock_data())));
    &DATA
}

fn continued(trim: bool, except: &'static [&[u8]]) -> LrUnitIndent {
    Arc::new(move |cx| {
        let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
        let after = if trim { trim_space(&after) } else { &after };
        let except =
            after.starts_with(&[0x7b]) || except.iter().any(|word| starts_word(after, word));
        step(cx, usize::from(!except))
    })
}

fn step(cx: &LrUnitIndentContext<'_, '_>, units: usize) -> Option<usize> {
    Some(
        cx.base_indent()?
            .saturating_add(cx.context().unit().saturating_mul(units)),
    )
}

pub(super) fn trim_space(units: &[u16]) -> &[u16] {
    &units[units
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count()..]
}

fn starts_word(units: &[u16], word: &[u8]) -> bool {
    units
        .split_at_checked(word.len())
        .is_some_and(|(prefix, rest)| {
            prefix
                .iter()
                .copied()
                .eq(word.iter().copied().map(u16::from))
                && !rest
                    .first()
                    .and_then(|&unit| u8::try_from(unit).ok())
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn stock_styles() -> NodePropSource {
    use TagModifier::{Definition, Function, Special};
    style_tags([
        ("Visibility abstract final static", "modifier", &[][..]),
        ("for foreach while do if else elseif switch try catch finally return throw break continue default case", "controlKeyword", &[]),
        ("endif endfor endforeach endswitch endwhile declare enddeclare goto match", "controlKeyword", &[]),
        ("and or xor yield unset clone instanceof insteadof", "operatorKeyword", &[]),
        ("function fn class trait implements extends const enum global interface use var", "definitionKeyword", &[]),
        ("include include_once require require_once namespace", "moduleKeyword", &[]),
        ("new from echo print array list as", "keyword", &[]),
        ("null", "null", &[]),
        ("Boolean", "bool", &[]),
        ("VariableName", "variableName", &[]),
        ("NamespaceName/...", "namespace", &[]),
        ("NamedType/...", "typeName", &[]),
        ("Name", "name", &[]),
        ("CallExpression/Name", "variableName", &[Function]),
        ("LabelStatement/Name", "labelName", &[]),
        ("MemberExpression/Name ScopedExpression/ClassMemberName/Name", "propertyName", &[]),
        ("MemberExpression/VariableName ScopedExpression/ClassMemberName/VariableName", "propertyName", &[Special]),
        ("CallExpression/MemberExpression/Name CallExpression/ScopedExpression/ClassMemberName/Name", "propertyName", &[Function]),
        ("MethodDeclaration/Name FunctionDefinition/Name", "variableName", &[Definition, Function]),
        ("ClassDeclaration/Name", "className", &[Definition]),
        ("UpdateOp", "updateOperator", &[]),
        ("ArithOp", "arithmeticOperator", &[]),
        ("LogicOp IntersectionType/&", "logicOperator", &[]),
        ("BitOp", "bitwiseOperator", &[]),
        ("CompareOp", "compareOperator", &[]),
        ("ControlOp", "controlOperator", &[]),
        ("AssignOp", "definitionOperator", &[]),
        ("$ ConcatOp", "operator", &[]),
        ("LineComment", "lineComment", &[]),
        ("BlockComment", "blockComment", &[]),
        ("Integer", "integer", &[]),
        ("Float", "float", &[]),
        ("String", "string", &[]),
        ("ShellExpression", "string", &[Special]),
        ("=> ->", "punctuation", &[]),
        ("( )", "paren", &[]),
        ("#[ [ ]", "squareBracket", &[]),
        ("${ { }", "brace", &[]),
        ("-> ?->", "derefOperator", &[]),
        (", ; :: : \\", "separator", &[]),
        ("PhpOpen PhpClose", "processingInstruction", &[]),
    ].map(|(selector, name, modifiers)| {
        (selector, vec![modifiers.iter().copied().fold(HighlightTag::new(name), HighlightTag::with_modifier)])
    }))
    .expect("valid pinned PHP style selectors")
}

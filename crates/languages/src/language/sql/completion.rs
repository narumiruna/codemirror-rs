//! Native completion sources from `@codemirror/lang-sql` 6.10.0.
//! See `docs/licenses/codemirror-lang-sql.txt`.

mod context;
mod keyword;
mod native;
mod schema;
mod unit_context;
mod unit_keyword;
mod unit_schema;
pub(super) use unit_schema::items_for;

pub use keyword::{SqlKeywordCompletionSource, keyword_completion_source};
pub use native::NativeSqlSchemaExtension;
pub use schema::{
    SqlNamespace, SqlSchemaCompletionSource, SqlSchemaConfig, SqlSchemaOption,
    schema_completion_source, try_schema_completion_source,
};
pub use unit_keyword::{
    keyword_completion_source_units_with, keyword_completion_source_utf16,
    keyword_completion_source_with_utf16, keyword_completion_support_utf16,
    try_keyword_completion_source_with_utf16,
};
pub use unit_schema::{
    SqlUnitSchemaConfig, schema_completion_source_items_utf16, schema_completion_source_utf16,
    schema_completion_support_utf16,
};

// Both SQL sources inspect the installed tree, including an inner grammar in Markdown.
fn with_unit_root<T>(
    state: &crate::utf16::EditorState,
    pos: usize,
    inspect: impl FnOnce(crate::language::lezer::UnitNode<'_>) -> T,
) -> Result<Option<T>, crate::ConfigurationError> {
    use crate::language::{
        lezer::UnitNode, markdown::markdown_syntax_utf16, unit_language,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    };
    if let Some(syntax) = unit_language::syntax(state)? {
        Ok(Some(inspect(syntax.unit_root())))
    } else if let Some(markdown) = markdown_syntax_utf16(state)? {
        Ok(markdown
            .mounted_root_at(pos, Some(crate::Assoc::Before))
            .map(inspect))
    } else {
        Ok(yaml_frontmatter_syntax_utf16(state)?.map(|s| inspect(UnitNode::frontmatter(&s))))
    }
}

fn word(unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

// Object.keys puts canonical array indices before the other keys.
pub(super) fn object_key_order(mut units: impl Iterator<Item = u16>) -> u32 {
    let Some(first @ 48..=57) = units.next() else {
        return u32::MAX;
    };
    let mut value = u32::from(first - 48);
    for unit in units {
        if value == 0 || !(48..=57).contains(&unit) {
            return u32::MAX;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(u32::from(unit - 48));
    }
    value
}

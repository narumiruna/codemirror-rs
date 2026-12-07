use std::{collections::HashMap, sync::OnceLock};

use super::{SqlLanguage, SqlNodeKind};

mod specs;

/// The eight dialects exported by `@codemirror/lang-sql`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SqlDialect {
    #[default]
    StandardSql,
    PostgreSql,
    MySql,
    MariaSql,
    MsSql,
    Sqlite,
    Cassandra,
    PlSql,
}

impl SqlDialect {
    /// Resolve an exact upstream export name.
    pub fn from_export(name: &str) -> Option<Self> {
        match name {
            "StandardSQL" => Some(Self::StandardSql),
            "PostgreSQL" => Some(Self::PostgreSql),
            "MySQL" => Some(Self::MySql),
            "MariaSQL" => Some(Self::MariaSql),
            "MSSQL" => Some(Self::MsSql),
            "SQLite" => Some(Self::Sqlite),
            "Cassandra" => Some(Self::Cassandra),
            "PLSQL" => Some(Self::PlSql),
            _ => None,
        }
    }

    /// The dialect's configuration, including defaults for omitted options.
    pub const fn spec(self) -> SqlDialectSpec<'static> {
        match self {
            Self::StandardSql => SqlDialectSpec::DEFAULT,
            Self::PostgreSql => specs::POSTGRESQL,
            Self::MySql => specs::MYSQL,
            Self::MariaSql => specs::MARIASQL,
            Self::MsSql => specs::MSSQL,
            Self::Sqlite => specs::SQLITE,
            Self::Cassandra => specs::CASSANDRA,
            Self::PlSql => specs::PLSQL,
        }
    }

    pub fn language(self) -> &'static SqlLanguage {
        static BUILT_INS: [OnceLock<SqlLanguage>; 8] = [const { OnceLock::new() }; 8];
        BUILT_INS[self as usize].get_or_init(|| SqlLanguage::new(self.spec(), Some(self)))
    }
}

/// Native counterpart of `SQLDialectSpec`. Word lists use space separators.
/// If `keywords` is empty, the standard word lists replace all three lists.
#[derive(Debug, Eq, PartialEq)]
pub struct SqlDialectSpec<'a, S: ?Sized = str> {
    pub keywords: &'a S,
    pub builtin: &'a S,
    pub types: &'a S,
    pub backslash_escapes: bool,
    pub hash_comments: bool,
    pub slash_comments: bool,
    pub space_after_dashes: bool,
    pub double_dollar_quoted_strings: bool,
    pub double_quoted_strings: bool,
    pub char_set_casts: bool,
    pub plsql_quoting_mechanism: bool,
    pub operator_chars: &'a S,
    pub special_var: &'a S,
    pub identifier_quotes: &'a S,
    /// Schema completion metadata. It does not affect tokenization.
    pub case_insensitive_identifiers: bool,
    pub unquoted_bit_literals: bool,
    pub treat_bits_as_bytes: bool,
}

/// Exact JavaScript strings. A list separator is one ASCII space.
pub type SqlUnitDialectSpec<'a> = SqlDialectSpec<'a, [u16]>;

impl<S: ?Sized> Copy for SqlDialectSpec<'_, S> {}
impl<S: ?Sized> Clone for SqlDialectSpec<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, S: ?Sized> SqlDialectSpec<'a, S> {
    pub(super) fn strings(self) -> [&'a S; 6] {
        [
            self.keywords,
            self.types,
            self.builtin,
            self.operator_chars,
            self.special_var,
            self.identifier_quotes,
        ]
    }

    pub(super) fn with_strings<'b, U: ?Sized>(
        self,
        [
            keywords,
            types,
            builtin,
            operator_chars,
            special_var,
            identifier_quotes,
        ]: [&'b U; 6],
    ) -> SqlDialectSpec<'b, U> {
        SqlDialectSpec {
            keywords,
            types,
            builtin,
            operator_chars,
            special_var,
            identifier_quotes,
            backslash_escapes: self.backslash_escapes,
            hash_comments: self.hash_comments,
            slash_comments: self.slash_comments,
            space_after_dashes: self.space_after_dashes,
            double_dollar_quoted_strings: self.double_dollar_quoted_strings,
            double_quoted_strings: self.double_quoted_strings,
            char_set_casts: self.char_set_casts,
            plsql_quoting_mechanism: self.plsql_quoting_mechanism,
            case_insensitive_identifiers: self.case_insensitive_identifiers,
            unquoted_bit_literals: self.unquoted_bit_literals,
            treat_bits_as_bytes: self.treat_bits_as_bytes,
        }
    }
}

impl Default for SqlUnitDialectSpec<'_> {
    fn default() -> Self {
        static STRINGS: OnceLock<[Vec<u16>; 6]> = OnceLock::new();
        let defaults = SqlDialectSpec::DEFAULT;
        let strings =
            STRINGS.get_or_init(|| defaults.strings().map(|s| s.encode_utf16().collect()));
        defaults.with_strings(strings.each_ref().map(Vec::as_slice))
    }
}

impl SqlDialectSpec<'_> {
    pub const DEFAULT: Self = Self {
        keywords: "",
        builtin: "",
        types: "",
        backslash_escapes: false,
        hash_comments: false,
        slash_comments: false,
        space_after_dashes: false,
        double_dollar_quoted_strings: false,
        double_quoted_strings: false,
        char_set_casts: false,
        plsql_quoting_mechanism: false,
        operator_chars: "*+-%<>!=&|~^/",
        special_var: "?",
        identifier_quotes: "\"",
        case_insensitive_identifiers: false,
        unquoted_bit_literals: false,
        treat_bits_as_bytes: false,
    };
}

impl Default for SqlDialectSpec<'_> {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A word in the dialect's keyword completion table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SqlWord<S = String> {
    pub label: S,
    /// Its word-table class before the tokenizer applies lexical rules.
    pub kind: SqlNodeKind,
}

impl<S> SqlWord<S> {
    /// The upstream completion type, which is distinct from the token kind.
    pub const fn completion_type(&self) -> &'static str {
        match self.kind {
            SqlNodeKind::Type => "type",
            SqlNodeKind::Keyword => "keyword",
            _ => "variable",
        }
    }
}

#[derive(Debug)]
pub(super) struct LexConfig {
    pub(super) words: Vec<SqlWord<Vec<u16>>>,
    word_indices: HashMap<Vec<u16>, usize>,
    pub(super) backslash_escapes: bool,
    pub(super) hash_comments: bool,
    pub(super) slash_comments: bool,
    pub(super) space_after_dashes: bool,
    pub(super) double_dollar_quoted_strings: bool,
    pub(super) double_quoted_strings: bool,
    pub(super) char_set_casts: bool,
    pub(super) plsql_quoting_mechanism: bool,
    pub(super) operator_chars: Vec<u16>,
    pub(super) special_var: Vec<u16>,
    pub(super) identifier_quotes: Vec<u16>,
    pub(super) unquoted_bit_literals: bool,
    pub(super) treat_bits_as_bytes: bool,
}

impl LexConfig {
    pub(super) fn new(spec: SqlUnitDialectSpec<'_>) -> Self {
        use SqlNodeKind::{Bool, Builtin, Keyword, Null, Type};
        let mut words: Vec<SqlWord<Vec<u16>>> = Vec::new();
        let mut word_indices = HashMap::new();
        let mut add = |list: &[u16], kind| {
            for label in list.split(|&c| c == 32).filter(|s| !s.is_empty()) {
                let index = *word_indices.entry(label.to_vec()).or_insert(words.len());
                if index == words.len() {
                    words.push(SqlWord {
                        label: label.to_vec(),
                        kind,
                    });
                } else {
                    words[index].kind = kind;
                }
            }
        };
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        add(&units("false true"), Bool);
        add(&units("unknown null"), Null);
        if spec.keywords.is_empty() {
            add(&units(specs::STANDARD_KEYWORDS), Keyword);
            add(&units(specs::STANDARD_TYPES), Type);
        } else {
            add(spec.keywords, Keyword);
            add(spec.types, Type);
            add(spec.builtin, Builtin);
        }
        words.sort_by_key(|w| super::completion::object_key_order(w.label.iter().copied()));
        for (i, w) in words.iter().enumerate() {
            *word_indices.get_mut(&w.label).unwrap() = i;
        }
        Self {
            words,
            word_indices,
            backslash_escapes: spec.backslash_escapes,
            hash_comments: spec.hash_comments,
            slash_comments: spec.slash_comments,
            space_after_dashes: spec.space_after_dashes,
            double_dollar_quoted_strings: spec.double_dollar_quoted_strings,
            double_quoted_strings: spec.double_quoted_strings,
            char_set_casts: spec.char_set_casts,
            plsql_quoting_mechanism: spec.plsql_quoting_mechanism,
            operator_chars: spec.operator_chars.to_vec(),
            special_var: spec.special_var.to_vec(),
            identifier_quotes: spec.identifier_quotes.to_vec(),
            unquoted_bit_literals: spec.unquoted_bit_literals,
            treat_bits_as_bytes: spec.treat_bits_as_bytes,
        }
    }

    pub(super) fn word_kind(&self, lowercase: &[u16]) -> SqlNodeKind {
        self.word_indices
            .get(lowercase)
            .map_or(SqlNodeKind::Identifier, |&i| self.words[i].kind)
    }
}

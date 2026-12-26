//! KQL, the Kusto Query Language (Azure Data Explorer, Fabric Eventhouse): lexing, the blocks of a
//! script, completion, and which commands write.
//!
//! A script holds queries and management commands (`.show tables`) with blank lines between them,
//! as in Microsoft's own editors. The service takes one of them per request, so [`blocks`] is both
//! what "run the current statement" picks and how a whole script is sent.
//!
//! Completion follows the pipeline: after `|` come the operators, where a table can stand come
//! tables, and elsewhere come the columns that the operators so far have left in the row.

use crate::completion::{CompletionItem, CompletionKind, Completions};
use crate::lexer::{LineState, Token, TokenKind};
use crate::snippets::{Snippet, UserSnippet};
use cobalt_core::chart::{ChartKind, Render};
use cobalt_core::{DatabaseCatalog, ObjectKind, SqlType};
use once_cell::sync::Lazy;
use std::collections::HashSet;

/// Tabular operators, with what each does.
pub static KQL_OPERATORS: &[(&str, &str)] = &[
    ("as", "Name the table so far"),
    ("consume", "Read the rows and return none"),
    ("count", "The number of rows"),
    ("distinct", "The distinct combinations of columns"),
    ("evaluate", "Call a plugin"),
    ("extend", "Add calculated columns"),
    ("facet", "One table of counts per column"),
    ("filter", "Keep the rows that match"),
    ("find", "Find rows across tables"),
    ("fork", "Run several operators on the same rows"),
    ("getschema", "The columns and their types"),
    ("graph-match", "Find patterns in a graph"),
    ("graph-shortest-paths", "The shortest paths in a graph"),
    ("graph-to-table", "A graph's nodes or edges as a table"),
    ("invoke", "Call a function that takes the table"),
    ("join", "Match rows with another table"),
    ("limit", "Any n rows"),
    ("lookup", "Add columns from a dimension table"),
    ("make-graph", "Build a graph from edges and nodes"),
    ("make-series", "Aggregate into arrays along an axis"),
    ("mv-apply", "Run a subquery on each array"),
    ("mv-expand", "One row per element of an array"),
    ("order", "Sort the rows"),
    ("parse", "Read columns out of a text"),
    ("parse-kv", "Read columns out of key-value text"),
    ("parse-where", "Read columns out of a text, and drop the rows that don't match"),
    ("partition", "Run a subquery on each part"),
    ("print", "One row of calculated values"),
    ("project", "Choose, rename, and calculate columns"),
    ("project-away", "Leave out columns"),
    ("project-keep", "Keep only these columns"),
    ("project-rename", "Rename columns"),
    ("project-reorder", "Put columns in another order"),
    ("range", "A table of evenly spaced values"),
    ("reduce", "Group texts by pattern"),
    ("render", "Draw the result as a chart"),
    ("sample", "Any n random rows"),
    ("sample-distinct", "Any n distinct values"),
    ("scan", "Match a sequence of steps"),
    ("search", "Search text in every column"),
    ("serialize", "Fix the order of the rows"),
    ("sort", "Sort the rows"),
    ("summarize", "Aggregate by group"),
    ("take", "Any n rows"),
    ("top", "The first n rows by a column"),
    ("top-hitters", "The most common values, about"),
    ("top-nested", "The top values, level by level"),
    ("union", "The rows of several tables"),
    ("where", "Keep the rows that match"),
];

/// Operators that start a query rather than follow a `|`.
const SOURCES: &[&str] = &["datatable", "externaldata", "find", "let", "print", "range", "search", "set", "union"];

/// Words other than the operators.
const WORDS: &[&str] = &[
    "alias", "and", "anti", "asc", "between", "by", "cluster", "contains", "contains_cs", "database", "datatable", "declare", "default", "desc", "endswith", "endswith_cs", "externaldata",
    "false", "first", "from", "has", "has_all", "has_any", "has_cs", "hasprefix", "hasprefix_cs", "hassuffix", "hassuffix_cs", "hint", "in", "isfuzzy", "kind", "last", "let", "like",
    "materialize", "matches", "notcontains", "null", "nulls", "of", "on", "or", "pack", "pattern", "query_parameters", "regex", "restrict", "access", "set", "startswith", "startswith_cs", "step", "to", "true",
    "typeof", "view", "with", "withsource", "toscalar",
];

/// Operators between two values that are words, offered after a column.
const COMPARISONS: &[&str] = &[
    "and", "between", "contains", "endswith", "has", "has_all", "has_any", "has_cs", "hasprefix", "hassuffix", "in", "in~", "matches regex", "or", "startswith", "!between", "!contains", "!has", "!in", "!startswith",
];

/// Types, as a column declaration or a literal (`datetime(2026-01-01)`) writes them.
pub static KQL_TYPES: &[&str] = &["bool", "date", "datetime", "decimal", "double", "dynamic", "guid", "int", "long", "real", "string", "time", "timespan"];

/// Join kinds.
const JOIN_KINDS: &[&str] = &["inner", "innerunique", "leftouter", "rightouter", "fullouter", "leftsemi", "rightsemi", "leftanti", "rightanti"];

/// Charts of the `render` operator.
const CHARTS: &[&str] = &["anomalychart", "areachart", "barchart", "card", "columnchart", "linechart", "piechart", "scatterchart", "stackedareachart", "table", "timechart"];

/// Aggregation functions (in `summarize`, `make-series`, `top-nested`).
pub static KQL_AGGREGATES: &[&str] = &[
    "arg_max", "arg_min", "avg", "avgif", "binary_all_and", "binary_all_or", "binary_all_xor", "buildschema", "count", "count_distinct", "count_distinctif", "countif", "dcount", "dcountif", "hll", "hll_if",
    "hll_merge", "make_bag", "make_bag_if", "make_list", "make_list_if", "make_list_with_nulls", "make_set", "make_set_if", "max", "maxif", "min", "minif", "percentile", "percentiles",
    "percentiles_array", "percentilesw", "percentilesw_array", "stdev", "stdevif", "stdevp", "sum", "sumif", "take_any", "take_anyif", "tdigest", "tdigest_merge", "variance", "varianceif", "variancep",
];

/// Scalar functions.
pub static KQL_FUNCTIONS: &[&str] = &[
    "abs", "acos", "ago", "array_concat", "array_iff", "array_index_of", "array_length", "array_reverse", "array_rotate_left", "array_rotate_right", "array_shift_left", "array_shift_right", "array_slice",
    "array_sort_asc", "array_sort_desc", "array_split", "array_sum", "asin", "atan", "atan2", "bag_has_key", "bag_keys", "bag_merge", "bag_pack", "bag_pack_columns", "bag_remove_keys", "bag_set_key",
    "base64_decode_toarray", "base64_decode_toguid", "base64_decode_tostring", "base64_encode_fromguid", "base64_encode_tostring", "beta_cdf", "beta_inv", "beta_pdf", "bin", "bin_at", "bin_auto", "binary_and",
    "binary_not", "binary_or", "binary_shift_left", "binary_shift_right", "binary_xor", "bitset_count_ones", "case", "ceiling", "coalesce", "column_ifexists", "convert_angle", "convert_energy", "convert_force",
    "convert_length", "convert_mass", "convert_speed", "convert_temperature", "convert_volume", "cos", "cot", "countof", "current_cluster_endpoint", "current_database", "current_principal",
    "current_principal_details", "current_principal_is_member_of", "cursor_after", "cursor_before_or_at", "cursor_current", "datetime_add", "datetime_diff", "datetime_local_to_utc", "datetime_part",
    "datetime_utc_to_local", "dayofmonth", "dayofweek", "dayofyear", "dcount_hll", "degrees", "endofday", "endofmonth", "endofweek", "endofyear", "erf", "erfc", "estimate_data_size", "exp", "exp10", "exp2",
    "extent_id", "extent_tags", "external_table", "extract", "extract_all", "extract_json", "floor", "format_bytes", "format_datetime", "format_ipv4", "format_ipv4_mask", "format_timespan", "gamma",
    "geo_angle", "geo_azimuth", "geo_closest_point_on_line", "geo_closest_point_on_polygon", "geo_distance_2points", "geo_distance_point_to_line", "geo_distance_point_to_polygon", "geo_from_wkt",
    "geo_geohash_neighbors", "geo_geohash_to_central_point", "geo_geohash_to_polygon", "geo_h3cell_children", "geo_h3cell_level", "geo_h3cell_neighbors", "geo_h3cell_parent", "geo_h3cell_rings",
    "geo_h3cell_to_central_point", "geo_h3cell_to_polygon", "geo_info_from_ip_address", "geo_intersection_2lines", "geo_intersection_2polygons", "geo_intersection_line_with_polygon", "geo_intersects_2lines",
    "geo_intersects_2polygons", "geo_intersects_line_with_polygon", "geo_line_buffer", "geo_line_centroid", "geo_line_densify", "geo_line_interpolate_point", "geo_line_length", "geo_line_locate_point",
    "geo_line_simplify", "geo_line_to_s2cells", "geo_point_buffer", "geo_point_in_circle", "geo_point_in_polygon", "geo_point_to_geohash", "geo_point_to_h3cell", "geo_point_to_s2cell", "geo_polygon_area",
    "geo_polygon_buffer", "geo_polygon_centroid", "geo_polygon_densify", "geo_polygon_perimeter", "geo_polygon_simplify", "geo_polygon_to_h3cells", "geo_polygon_to_s2cells", "geo_s2cell_neighbors",
    "geo_s2cell_to_central_point", "geo_s2cell_to_polygon", "geo_simplify_polygons_array", "geo_union_lines_array", "geo_union_polygons_array", "getmonth", "gettype", "getyear", "has_any_index", "has_any_ipv4",
    "has_any_ipv4_prefix", "has_ipv4", "has_ipv4_prefix", "hash", "hash_combine", "hash_many", "hash_md5", "hash_sha1", "hash_sha256", "hash_xxhash64", "hourofday", "iff", "iif", "indexof", "indexof_regex",
    "ingestion_time", "ipv4_compare", "ipv4_is_in_any_range", "ipv4_is_in_range", "ipv4_is_match", "ipv4_is_private", "ipv4_netmask_suffix", "ipv4_range_to_cidr_list", "ipv6_compare", "ipv6_is_in_any_range",
    "ipv6_is_in_range", "ipv6_is_match", "isascii", "isempty", "isfinite", "isinf", "isnan", "isnotempty", "isnotnull", "isnull", "isutf8", "jaccard_index", "log", "log10", "log2", "loggamma", "make_datetime",
    "make_string", "make_timespan", "materialized_view", "max_of", "merge_tdigest", "min_of", "monthofyear", "new_guid", "next", "not", "now", "pack_all", "pack_array", "pack_dictionary", "parse_command_line",
    "parse_csv", "parse_ipv4", "parse_ipv4_mask", "parse_ipv6", "parse_ipv6_mask", "parse_json", "parse_path", "parse_url", "parse_urlquery", "parse_user_agent", "parse_version", "parse_xml",
    "percentile_array_tdigest", "percentile_tdigest", "percentrank_tdigest", "pi", "pow", "prev", "punycode_from_string", "punycode_to_string", "radians", "rand", "range", "rank_tdigest", "regex_quote", "repeat",
    "replace_regex", "replace_string", "replace_strings", "reverse", "round", "row_cumsum", "row_number", "row_rank_dense", "row_rank_min", "row_window_session", "series_abs", "series_acos", "series_add",
    "series_asin", "series_atan", "series_ceiling", "series_cos", "series_cosine_similarity", "series_decompose", "series_decompose_anomalies", "series_decompose_forecast", "series_divide", "series_dot_product",
    "series_equals", "series_exp", "series_fft", "series_fill_backward", "series_fill_const", "series_fill_forward", "series_fill_linear", "series_fir", "series_fit_2lines", "series_fit_2lines_dynamic",
    "series_fit_line", "series_fit_line_dynamic", "series_fit_poly", "series_floor", "series_greater", "series_greater_equals", "series_ifft", "series_iir", "series_less", "series_less_equals", "series_log",
    "series_magnitude", "series_multiply", "series_not_equals", "series_outliers", "series_pearson_correlation", "series_periods_detect", "series_periods_validate", "series_pow", "series_product",
    "series_seasonal", "series_sign", "series_sin", "series_stats", "series_stats_dynamic", "series_subtract", "series_sum", "series_tan", "set_difference", "set_has_element", "set_intersect", "set_union",
    "sign", "sin", "split", "sqrt", "startofday", "startofmonth", "startofweek", "startofyear", "strcat", "strcat_array", "strcat_delim", "strcmp", "string_size", "strlen", "strrep", "substring", "table", "tan",
    "tobool", "todatetime", "todecimal", "todouble", "todynamic", "toguid", "tohex", "toint", "tolong", "tolower", "toreal", "toscalar", "tostring", "totimespan", "toupper", "translate", "treepath", "trim",
    "trim_end", "trim_start", "unicode_codepoints_from_string", "unicode_codepoints_to_string", "unixtime_microseconds_todatetime", "unixtime_milliseconds_todatetime", "unixtime_nanoseconds_todatetime",
    "unixtime_seconds_todatetime", "url_decode", "url_encode", "url_encode_component", "week_of_year", "weekofyear", "welch_test", "zip", "zlib_compress_to_base64_string", "zlib_decompress_from_base64_string",
];

/// Plugins of the `evaluate` operator.
const PLUGINS: &[&str] = &[
    "autocluster", "azure_digital_twins_query_request", "bag_unpack", "basket", "cosmosdb_sql_request", "diffpatterns", "diffpatterns_text", "geo_line_lookup", "geo_polygon_lookup", "http_request",
    "http_request_post", "infer_storage_schema", "ipv4_lookup", "mysql_request", "narrow", "pivot", "postgresql_request", "preview", "rolling_percentile", "rows_near", "schema_merge", "sequence_detect",
    "session_count", "sliding_window_counts", "sql_request",
];

/// Plugins that send something of the caller's choosing to another service, which could write there.
const OUTSIDE_PLUGINS: &[&str] = &["azure_digital_twins_query_request", "cosmosdb_sql_request", "http_request", "http_request_post", "mysql_request", "postgresql_request", "sql_request"];

/// Management commands worth offering; the ones that change something say so.
const COMMANDS: &[(&str, &str)] = &[
    (".show tables", "The tables"),
    (".show tables details", "The tables with row counts and sizes"),
    (".show table ${1:name} schema as json$0", "A table's columns"),
    (".show table ${1:name} ingestion mappings$0", "A table's ingestion mappings"),
    (".show table ${1:name} policy retention$0", "How long a table keeps its rows"),
    (".show functions", "The stored functions"),
    (".show materialized-views", "The materialized views"),
    (".show external tables", "The external tables"),
    (".show databases", "The databases"),
    (".show database schema", "Every table and column"),
    (".show queries", "Queries that ran"),
    (".show running queries", "Queries that are running"),
    (".show commands", "Commands that ran"),
    (".show ingestion failures", "What couldn't be ingested"),
    (".show version", "The service's version"),
    (".create table ${1:name} (${2:id}: ${3:long})$0", "Changes the database"),
    (".create-or-alter function ${1:name}(${2}) {\n    ${3:query}\n}$0", "Changes the database"),
    (".create materialized-view ${1:name} on table ${2:table} {\n    ${2:table}\n    | summarize ${3:take_any(*)} by ${4:id}\n}$0", "Changes the database"),
    (".alter table ${1:name} (${2:id}: ${3:long})$0", "Changes the database"),
    (".drop table ${1:name}$0", "Changes the database"),
    (".set-or-append ${1:name} <|\n    ${2:query}$0", "Changes the database"),
    (".ingest inline into table ${1:name} <|\n${2:values}$0", "Changes the database"),
];

/// The KQL snippets.
pub static KQL_SNIPPETS: &[Snippet] = &[
    Snippet { prefix: "take", label: "Table | take 100", body: "${1:Table}\n| take 100$0" },
    Snippet { prefix: "last", label: "The last hour", body: "${1:Table}\n| where ${2:Timestamp} > ago(${3:1h})$0" },
    Snippet { prefix: "bytime", label: "Count over time, as a chart", body: "${1:Table}\n| summarize count() by bin(${2:Timestamp}, ${3:1h})\n| render timechart$0" },
];

static OPERATOR_SET: Lazy<HashSet<&'static str>> = Lazy::new(|| KQL_OPERATORS.iter().map(|o| o.0).chain(["graph-mark-components"]).collect());
static WORD_SET: Lazy<HashSet<&'static str>> = Lazy::new(|| WORDS.iter().copied().collect());
static FUNCTION_SET: Lazy<HashSet<&'static str>> = Lazy::new(|| KQL_FUNCTIONS.iter().chain(KQL_AGGREGATES).chain(PLUGINS).copied().collect());
static TYPE_SET: Lazy<HashSet<&'static str>> = Lazy::new(|| KQL_TYPES.iter().chain(&["boolean", "uniqueid", "uuid"]).copied().collect());

/// True if `word` is a word of the language (KQL is case-sensitive).
pub fn is_kql_keyword(word: &str) -> bool {
    WORD_SET.contains(word) || OPERATOR_SET.contains(word)
}

// ---------------------------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------------------------

/// A name as KQL writes it: bare, or `['two words']`.
pub fn quote_name(name: &str) -> String {
    let bare = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    // these mean something in one place only, but the cluster refuses them bare everywhere
    let refused = matches!(name, "flags" | "title") || CHARTS.contains(&name);
    if bare && !refused && !is_kql_keyword(name) && !TYPE_SET.contains(name) {
        name.to_string()
    } else {
        format!("['{}']", escape(name))
    }
}

/// `text` as a string literal.
pub fn quote_text(text: &str) -> String {
    format!("'{}'", escape(text))
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// The name a token stands for: a bare word, or what `['…']` holds.
fn name_of(t: &Token, src: &str) -> Option<String> {
    let s = t.text(src);
    match t.kind {
        TokenKind::BracketedIdentifier => {
            let inner = s.trim_start_matches('[').trim_end_matches(']').trim();
            let q = inner.chars().next()?;
            let inner = inner.strip_prefix(q)?;
            let inner = inner.strip_suffix(q).unwrap_or(inner);
            Some(inner.replace("\\'", "'").replace("\\\"", "\"").replace("\\\\", "\\"))
        }
        TokenKind::Identifier | TokenKind::Keyword | TokenKind::Function | TokenKind::Type if s.starts_with(|c: char| c.is_alphabetic() || c == '_') => Some(s.to_string()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------------------------

fn ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn ident_part(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Tokens of `src` (a script, or a line that starts in `state`), and the state after it. The tokens
/// cover the text. A quoted string ends with its line; only ```` ``` ```` and `~~~` go on.
pub(crate) fn lex(src: &str, state: LineState) -> (Vec<Token>, LineState) {
    let b = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut end_state = LineState::INITIAL;
    let mut i = 0;
    // the end of a ``` or ~~~ text whose inside starts at `from`
    let long_text = |from: usize, q: u8, end_state: &mut LineState| -> usize {
        match src[from..].find(if q == b'`' { "```" } else { "~~~" }) {
            Some(n) => from + n + 3,
            None => {
                end_state.in_string = Some(q as char);
                src.len()
            }
        }
    };
    if let Some(q) = state.in_string.filter(|_| !src.is_empty()) {
        i = long_text(0, q as u8, &mut end_state);
        out.push(Token { kind: TokenKind::String, start: 0, end: i });
    }
    while i < b.len() {
        let start = i;
        let c = b[i];
        let next = b.get(i + 1).copied();
        // a ' or " string from the quote at `q`
        let text = |q: usize, verbatim: bool| -> usize {
            let mut j = q + 1;
            while j < b.len() && !matches!(b[j], b'\n' | b'\r') {
                if b[j] == b[q] {
                    if verbatim && b.get(j + 1) == Some(&b[q]) {
                        j += 2;
                        continue;
                    }
                    return j + 1;
                }
                j += if b[j] == b'\\' && !verbatim && b.get(j + 1).is_some_and(|n| !matches!(n, b'\n' | b'\r')) { 2 } else { 1 };
            }
            j.min(b.len())
        };
        let kind = match c {
            b'\n' => {
                i += 1;
                TokenKind::Newline
            }
            b'\r' => {
                i += if next == Some(b'\n') { 2 } else { 1 };
                TokenKind::Newline
            }
            b' ' | b'\t' | 0x0b | 0x0c => {
                while i < b.len() && matches!(b[i], b' ' | b'\t' | 0x0b | 0x0c) {
                    i += 1;
                }
                TokenKind::Whitespace
            }
            b'/' if next == Some(b'/') => {
                while i < b.len() && !matches!(b[i], b'\n' | b'\r') {
                    i += 1;
                }
                TokenKind::LineComment
            }
            b'\'' | b'"' => {
                i = text(i, false);
                TokenKind::String
            }
            b'@' if matches!(next, Some(b'\'' | b'"')) => {
                i = text(i + 1, true);
                TokenKind::String
            }
            b'h' | b'H' if matches!(next, Some(b'\'' | b'"')) => {
                i = text(i + 1, false);
                TokenKind::String
            }
            b'h' | b'H' if next == Some(b'@') && matches!(b.get(i + 2), Some(b'\'' | b'"')) => {
                i = text(i + 2, true);
                TokenKind::String
            }
            b'`' | b'~' if b[i..].starts_with(&[c, c, c]) => {
                i = long_text(i + 3, c, &mut end_state);
                TokenKind::String
            }
            b'[' if !glued_to_value(src, &out) && quoted_name_end(b, i).is_some() => {
                i = quoted_name_end(b, i).unwrap_or(i + 1);
                TokenKind::BracketedIdentifier
            }
            b'0'..=b'9' => {
                i = number(b, i);
                TokenKind::Number
            }
            // `.show`, `.create-or-alter`: a command, when nothing is before it on the line
            b'.' if next.is_some_and(|n| n.is_ascii_alphabetic()) && out.last().is_none_or(|t| t.kind.is_trivia()) && line_is_blank(&out) => {
                i += 1;
                while i < b.len() && (ident_part(b[i]) || (b[i] == b'-' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()))) {
                    i += 1;
                }
                TokenKind::Keyword
            }
            b'!' if next.is_some_and(|n| n.is_ascii_alphabetic()) => {
                i += 1;
                while i < b.len() && ident_part(b[i]) {
                    i += 1;
                }
                if b.get(i) == Some(&b'~') {
                    i += 1;
                }
                TokenKind::Keyword
            }
            b'$' if next.is_some_and(ident_start) => {
                i += 1;
                while i < b.len() && ident_part(b[i]) {
                    i += 1;
                }
                TokenKind::Variable
            }
            c if ident_start(c) => {
                while i < b.len() && ident_part(b[i]) {
                    i += 1;
                }
                let member = out.last().is_some_and(|t| t.text(src) == ".");
                // `project-away`, `mv-expand`
                let mut j = i;
                while !member && b.get(j) == Some(&b'-') && b.get(j + 1).is_some_and(|n| n.is_ascii_alphabetic()) {
                    j += 1;
                    while j < b.len() && ident_part(b[j]) {
                        j += 1;
                    }
                    if OPERATOR_SET.contains(&src[start..j]) {
                        i = j;
                    }
                }
                let word = &src[start..i];
                if matches!(word, "in" | "has_any" | "has_all") && b.get(i) == Some(&b'~') {
                    i += 1;
                    TokenKind::Keyword
                } else if member {
                    TokenKind::Identifier
                } else {
                    let rest = src[i..].trim_start_matches([' ', '\t']);
                    if rest.starts_with('(') && FUNCTION_SET.contains(word) {
                        TokenKind::Function
                    } else if TYPE_SET.contains(word) {
                        TokenKind::Type
                    } else if OPERATOR_SET.contains(word) && !WORD_SET.contains(word) {
                        // an operator's name can be a column's elsewhere
                        let prev = out.iter().rev().find(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::LineComment)).map(|t| (t.kind, t.text(src)));
                        let place = prev.is_none_or(|(k, s)| k == TokenKind::Newline || matches!(s, "|" | "(" | "{" | ";" | "=" | "=>" | "<|"));
                        if place && !rest.starts_with(['=', ',']) { TokenKind::Keyword } else { TokenKind::Identifier }
                    } else if WORD_SET.contains(word) || JOIN_KINDS.contains(&word) || (word != "table" && CHARTS.contains(&word)) {
                        TokenKind::Keyword
                    } else {
                        TokenKind::Identifier
                    }
                }
            }
            b'(' | b')' | b'[' | b']' | b'{' | b'}' | b',' | b';' => {
                i += 1;
                TokenKind::Punct
            }
            b'.' if next == Some(b'.') => {
                i += 2;
                TokenKind::Operator
            }
            b'.' => {
                i += 1;
                TokenKind::Punct
            }
            b'=' | b'!' | b'<' | b'>' | b'|' | b'+' | b'-' | b'*' | b'/' | b'%' | b':' | b'~' | b'?' => {
                let two = matches!((c, next), (b'=', Some(b'=' | b'~' | b'>')) | (b'!', Some(b'=' | b'~')) | (b'<', Some(b'=' | b'>' | b'|')) | (b'>', Some(b'=')) | (b'-', Some(b'-' | b'>')));
                i += if two { 2 } else { 1 };
                TokenKind::Operator
            }
            _ => {
                i += 1;
                TokenKind::Unknown
            }
        };
        while !src.is_char_boundary(i) {
            i += 1;
        }
        out.push(Token { kind, start, end: i });
    }
    (out, end_state)
}

/// Whether the last token is a value that a `[` right after it subscripts: `d["key"]`, `f(x)["key"]`.
fn glued_to_value(src: &str, out: &[Token]) -> bool {
    out.last().is_some_and(|t| t.kind.is_name() || matches!(t.kind, TokenKind::Keyword | TokenKind::Function) || matches!(t.text(src), ")" | "]"))
}

fn line_is_blank(out: &[Token]) -> bool {
    out.iter().rev().take_while(|t| t.kind != TokenKind::Newline).all(|t| t.kind.is_trivia())
}

/// The end of `['name']` or `["name"]` at `i`.
fn quoted_name_end(b: &[u8], i: usize) -> Option<usize> {
    let skip = |mut j: usize| {
        while matches!(b.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        j
    };
    let q = skip(i + 1);
    if !matches!(b.get(q), Some(b'\'' | b'"')) {
        return None;
    }
    let mut j = q + 1;
    while *b.get(j)? != b[q] {
        if matches!(b[j], b'\n' | b'\r') {
            return None;
        }
        j += if b[j] == b'\\' { 2 } else { 1 };
    }
    let e = skip(j + 1);
    (b.get(e) == Some(&b']')).then_some(e + 1)
}

/// `1`, `1.5`, `1e5`, `0x1f`, and the timespans `1d`, `1.5h`, `100ms`.
fn number(b: &[u8], mut i: usize) -> usize {
    if b[i] == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X')) {
        i += 2;
        while b.get(i).is_some_and(u8::is_ascii_hexdigit) {
            i += 1;
        }
        return i;
    }
    let digits = |mut j: usize| {
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        j
    };
    i = digits(i);
    if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i = digits(i + 1);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            return digits(j);
        }
    }
    let mut j = i;
    while b.get(j).is_some_and(u8::is_ascii_alphabetic) {
        j += 1;
    }
    const UNITS: &[&[u8]] = &[b"d", b"h", b"m", b"s", b"ms", b"day", b"days", b"hour", b"hours", b"minute", b"minutes", b"second", b"seconds", b"milli", b"millisecond", b"milliseconds", b"micro", b"microsecond", b"microseconds", b"tick", b"ticks"];
    if UNITS.contains(&&b[i..j]) { j } else { i }
}

// ---------------------------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------------------------

/// One query or command of a script: `start..end` without the blank lines and comments around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KqlBlock {
    /// Byte offset of the first token.
    pub start: usize,
    /// Byte offset after the last token.
    pub end: usize,
    /// 1-based line on which it starts.
    pub line: u32,
}

/// The queries and commands of a script: blank lines separate them. A blank line inside brackets
/// or a multi-line text doesn't, nor does one after a statement that only prepares (`let x = 1;`)
/// or next to a `|`.
pub fn blocks(text: &str) -> Vec<KqlBlock> {
    let toks = lex(text, LineState::INITIAL).0;
    // a bracket that is never closed would hold the rest of the script
    let parts = split(text, &toks, true).or_else(|| split(text, &toks, false)).unwrap_or_default();
    let mut out: Vec<KqlBlock> = Vec::with_capacity(parts.len());
    let (mut at, mut line) = (0, 1);
    for (a, z) in parts {
        let (start, end) = (toks[a].start, toks[z].end);
        line += text[at..start].bytes().filter(|b| *b == b'\n').count() as u32;
        at = start;
        out.push(KqlBlock { start, end, line });
    }
    out
}

/// Token ranges (first and last, no trivia) of the blocks. `None` when `nested` and a bracket stays open.
fn split(text: &str, toks: &[Token], nested: bool) -> Option<Vec<(usize, usize)>> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    // the block being read, and whether a blank line came since its last token
    let mut cur: Option<(usize, usize)> = None;
    let mut depth = 0i32;
    let mut blank = false;
    let mut line_has_text = false;
    for (i, t) in toks.iter().enumerate() {
        match t.kind {
            TokenKind::Newline => {
                if !line_has_text {
                    blank = true;
                }
                line_has_text = false;
                continue;
            }
            TokenKind::Whitespace => continue,
            TokenKind::LineComment => {
                line_has_text = true;
                continue;
            }
            _ => line_has_text = true,
        }
        let s = t.text(text);
        if let (Some((a, z)), true) = (cur, blank) {
            let inline = toks[a].text(text) == ".ingest";
            let prev = toks[z].text(text);
            let goes_on = !inline && (depth > 0 || matches!(prev, "|" | "," | "=" | "<|") || s == "|" || (prev == ";" && prepares(text, &toks[a..=z])));
            if !goes_on {
                out.push((a, z));
                cur = None;
                depth = 0;
            }
        }
        blank = false;
        cur = Some((cur.map_or(i, |c| c.0), i));
        if nested && t.kind == TokenKind::Punct {
            match s {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = (depth - 1).max(0),
                _ => {}
            }
        }
    }
    let inline = cur.is_some_and(|c| toks[c.0].text(text) == ".ingest");
    if depth > 0 && !inline {
        return None;
    }
    out.extend(cur);
    Some(out)
}

/// Whether the last statement of a block that ends with `;` returns nothing by itself.
fn prepares(text: &str, toks: &[Token]) -> bool {
    let mut depth = 0i32;
    let mut first = None;
    for t in toks[..toks.len() - 1].iter().filter(|t| !t.kind.is_trivia()) {
        match t.text(text) {
            "(" | "[" | "{" if t.kind == TokenKind::Punct => depth += 1,
            ")" | "]" | "}" if t.kind == TokenKind::Punct => depth -= 1,
            ";" if depth <= 0 => {
                first = None;
                continue;
            }
            _ => {}
        }
        first = first.or(Some(t.text(text)));
    }
    matches!(first, Some("let" | "set" | "declare" | "alias" | "restrict"))
}

/// The block to run with the caret at `cursor`: the one it is in, in its comments, or after.
pub fn block_at(text: &str, cursor: usize) -> Option<KqlBlock> {
    let all = blocks(text);
    let k = all.iter().rposition(|b| b.start <= cursor);
    match k {
        None => all.first().copied(),
        Some(k) => {
            // on a comment directly above the next block
            if let Some(n) = all.get(k + 1).filter(|_| cursor > all[k].end) {
                let mut lines = text[cursor..n.start].lines();
                let from = text[..cursor].rfind('\n').map_or(0, |p| p + 1);
                if text[from..].lines().next().is_some_and(|l| l.trim_start().starts_with("//")) && (lines.next().is_some() && lines.all(|l| l.trim_start().starts_with("//"))) {
                    return Some(*n);
                }
            }
            Some(all[k])
        }
    }
}

/// Something in a script that returns rows: a command, or a tabular statement of a query.
pub(crate) struct KqlResult {
    /// Where it starts, the `let` and `set` statements before it included.
    pub start: usize,
    /// Where the statement itself starts.
    pub query: usize,
    pub end: usize,
    /// Its `render`, and where that is.
    pub render: Option<(Render, (usize, usize))>,
}

/// What a script returns, in order.
pub(crate) fn results(text: &str) -> Vec<KqlResult> {
    let all: Vec<Token> = lex(text, LineState::INITIAL).0.into_iter().filter(|t| !t.kind.is_trivia()).collect();
    let mut out = vec![];
    for b in blocks(text) {
        let toks: Vec<Token> = all.iter().copied().filter(|t| t.start >= b.start && t.end <= b.end).collect();
        let t = Toks { src: text, t: &toks };
        if t.s(0).starts_with('.') {
            // `.set-or-append T <| … | render` stores its rows
            out.push(KqlResult { start: b.start, query: b.start, end: b.end, render: None });
            continue;
        }
        let mut start = None;
        for s in t.parts(";").into_iter().filter(|s| s.len() > 0) {
            let from = *start.get_or_insert(s.t[0].start);
            if matches!(s.s(0), "let" | "set" | "declare" | "alias" | "restrict") {
                continue;
            }
            start = None;
            let last = s.parts("|").pop().filter(|p| p.s(0) == "render");
            let end = s.t[s.len() - 1].end;
            out.push(KqlResult { start: from, query: s.t[0].start, end, render: last.and_then(|p| Some((render(p)?, (p.t[0].start, end)))) });
        }
    }
    out
}

/// `render timechart with (xcolumn=T, ycolumns=a, b, series=c, kind=stacked)`; `None` for what isn't
/// a chart here (`table`, `card`).
fn render(t: Toks) -> Option<Render> {
    let mut r = Render::default();
    match t.s(1) {
        "timechart" | "anomalychart" => (r.kind, r.over_time) = (ChartKind::Line, true),
        "linechart" => r.kind = ChartKind::Line,
        "areachart" => r.kind = ChartKind::Area,
        "stackedareachart" => (r.kind, r.stacked) = (ChartKind::Area, true),
        "barchart" => (r.kind, r.horizontal) = (ChartKind::Bar, true),
        "columnchart" => r.kind = ChartKind::Bar,
        "piechart" => r.kind = ChartKind::Pie,
        "scatterchart" => r.kind = ChartKind::Scatter,
        _ => return None,
    }
    // the properties: in `with (…)`, or, as older queries have them, after the chart
    let props = if t.s(2) == "with" && t.s(3) == "(" { t.sub(4, t.close(3).saturating_sub(1).max(4)) } else { t.sub(2, t.len()) };
    let mut key = "";
    for i in 0..props.len() {
        if props.s(i + 1) == "=" {
            key = props.s(i);
            continue;
        }
        let word = props.s(i);
        if matches!(word, "=" | ",") {
            continue;
        }
        let name = || props.name(i).or_else(|| (props.t[i].kind == TokenKind::String).then(|| props.t[i].text(props.src).trim_matches(['\'', '"']).to_string()));
        match key {
            "kind" => r.stacked |= matches!(word, "stacked" | "stacked100"),
            "xcolumn" => r.x = name(),
            "ycolumns" => r.y.extend(name()),
            "series" if r.series.is_none() => r.series = name(),
            _ => {}
        }
    }
    Some(r)
}

/// The columns of the first query at or after `from`: what a `// cobalt` comment above it can name.
fn columns_after(req: &KqlCompletionRequest, from: usize) -> Vec<String> {
    let Some(r) = results(req.text).into_iter().find(|r| r.query >= from) else { return vec![] };
    let toks: Vec<Token> = lex(req.text, LineState::INITIAL).0.into_iter().filter(|t| !t.kind.is_trivia() && t.start >= r.start && t.end <= r.end).collect();
    let parts = Toks { src: req.text, t: &toks }.parts(";");
    let (query, before) = parts.split_last().expect("a result has a statement");
    pipeline(*query, &lets(before, req.catalog), 0).into_iter().map(|c| c.name).collect()
}

// ---------------------------------------------------------------------------------------------
// What writes
// ---------------------------------------------------------------------------------------------

/// Whether a block is a management command rather than a query.
pub fn is_command(block: &str) -> bool {
    lex(block, LineState::INITIAL).0.iter().find(|t| !t.kind.is_trivia()).is_some_and(|t| t.text(block).starts_with('.'))
}

/// The byte where `script` first writes: a command other than `.show`, or a plugin that sends a
/// request to another service. A query can't write otherwise.
pub(crate) fn first_write(script: &str) -> Option<usize> {
    blocks(script).iter().find_map(|b| {
        let text = &script[b.start..b.end];
        let toks: Vec<Token> = lex(text, LineState::INITIAL).0.into_iter().filter(|t| !t.kind.is_trivia()).collect();
        let first = toks.first()?;
        if first.text(text).starts_with('.') {
            return (first.text(text) != ".show").then_some(b.start);
        }
        plugin(text, &toks).map(|i| b.start + toks[i].start)
    })
}

/// A call of one of [`OUTSIDE_PLUGINS`].
fn plugin(text: &str, toks: &[Token]) -> Option<usize> {
    toks.windows(2).position(|w| w[1].text(text) == "(" && OUTSIDE_PLUGINS.contains(&w[0].text(text)))
}

/// Whether a coding agent may run `script`: one query, or one `.show`.
pub(crate) fn agent_may_run(script: &str) -> Result<(), String> {
    let all = blocks(script);
    let [b] = all[..] else {
        return Err("Send one query at a time, without blank lines between its parts.".into());
    };
    let text = &script[b.start..b.end];
    let toks: Vec<Token> = lex(text, LineState::INITIAL).0.into_iter().filter(|t| !t.kind.is_trivia()).collect();
    let first = toks[0].text(text);
    if first.starts_with('.') && first != ".show" {
        return Err(format!("{first} changes something. Only queries and .show commands can run."));
    }
    // elsewhere than in this database, or beyond Kusto
    let away = toks.windows(2).position(|w| w[1].text(text) == "(" && matches!(w[0].text(text), "cluster" | "externaldata" | "external_table")).or_else(|| plugin(text, &toks));
    let away = away.or_else(|| toks.iter().position(|t| t.text(text) == "externaldata"));
    match away {
        Some(i) => Err(format!("{} can't be part of an agent's query: it reaches outside this cluster.", toks[i].text(text))),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------------------------

/// A column of the row at some point of a pipeline.
#[derive(Clone, Debug, PartialEq)]
struct Col {
    name: String,
    /// The type's name, where known.
    ty: String,
}

fn col(name: impl Into<String>, ty: &str) -> Col {
    Col { name: name.into(), ty: ty.into() }
}

/// How a query names an object of the catalog. External tables come as synonyms.
pub fn object_source(obj: &cobalt_core::ObjectRef) -> String {
    match obj.kind {
        ObjectKind::Synonym => format!("external_table({})", quote_text(&obj.name)),
        _ => quote_name(&obj.name),
    }
}

/// Kusto's name for a column's type.
pub fn type_name(t: &SqlType) -> String {
    match t {
        SqlType::Bit => "bool".into(),
        SqlType::TinyInt | SqlType::SmallInt | SqlType::Int => "int".into(),
        SqlType::BigInt => "long".into(),
        SqlType::Float | SqlType::Real => "real".into(),
        SqlType::Decimal { .. } | SqlType::Numeric { .. } | SqlType::Money | SqlType::SmallMoney => "decimal".into(),
        SqlType::Date | SqlType::DateTime | SqlType::SmallDateTime | SqlType::DateTime2 { .. } | SqlType::DateTimeOffset { .. } => "datetime".into(),
        SqlType::Time { .. } => "timespan".into(),
        SqlType::UniqueIdentifier => "guid".into(),
        SqlType::Json => "dynamic".into(),
        // what Kusto itself reports: decimal and timespan
        SqlType::Other { name } => name.clone(),
        _ => "string".into(),
    }
}

/// The type a Kusto type's name stands for.
pub fn parse_type(name: &str) -> Option<SqlType> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "bool" | "boolean" => SqlType::Bit,
        "int" => SqlType::Int,
        "long" => SqlType::BigInt,
        "real" | "double" => SqlType::Float,
        "datetime" | "date" => SqlType::DateTime2 { scale: 7 },
        "guid" => SqlType::UniqueIdentifier,
        "dynamic" => SqlType::Json,
        "string" => SqlType::NVarChar { len: None },
        t @ ("decimal" | "timespan") => SqlType::Other { name: t.into() },
        _ => return None,
    })
}

/// A command that makes a table.
pub fn create_table(name: &str, columns: &[(String, SqlType, bool)]) -> String {
    let cols: Vec<String> = columns.iter().map(|(n, t, _)| format!("{}: {}", quote_name(n), type_name(t))).collect();
    format!(".create table {} ({})", quote_name(name), cols.join(", "))
}

/// What the names of a script can stand for.
struct Env<'a> {
    catalog: Option<&'a DatabaseCatalog>,
    /// `let` names, with the columns of those that are tables.
    lets: Vec<(String, Option<Vec<Col>>)>,
}

impl Env<'_> {
    fn columns(&self, name: &str) -> Vec<Col> {
        if let Some((_, c)) = self.lets.iter().rev().find(|(n, _)| n == name) {
            return c.clone().unwrap_or_default();
        }
        let Some(cat) = self.catalog else { return vec![] };
        let Some(o) = cat.objects.iter().find(|o| o.name == name) else { return vec![] };
        o.object_id.and_then(|id| cat.columns.get(&id)).map(|cs| cs.iter().map(|c| Col { name: c.name.clone(), ty: type_name(&c.sql_type) }).collect()).unwrap_or_default()
    }
    fn is_table(&self, name: &str) -> bool {
        self.lets.iter().any(|(n, c)| n == name && c.is_some()) || self.catalog.is_some_and(|c| c.objects.iter().any(|o| o.name == name))
    }
}

/// The text of tokens and the tokens, without trivia.
#[derive(Clone, Copy)]
struct Toks<'a> {
    src: &'a str,
    t: &'a [Token],
}

impl<'a> Toks<'a> {
    fn s(&self, i: usize) -> &'a str {
        self.t.get(i).map_or("", |t| if t.kind == TokenKind::String { "''" } else { t.text(self.src) })
    }
    fn len(&self) -> usize {
        self.t.len()
    }
    fn sub(&self, a: usize, z: usize) -> Toks<'a> {
        let z = z.min(self.t.len());
        Toks { src: self.src, t: &self.t[a.min(z)..z] }
    }
    fn name(&self, i: usize) -> Option<String> {
        self.t.get(i).and_then(|t| name_of(t, self.src))
    }
    /// The index after the bracket that closes the one at `i` (the end when none does).
    fn close(&self, i: usize) -> usize {
        let mut depth = 0;
        for k in i..self.len() {
            match self.s(k) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth -= 1;
                    if depth == 0 {
                        return k + 1;
                    }
                }
                _ => {}
            }
        }
        self.len()
    }
    /// The parts between `sep` outside brackets.
    fn parts(&self, sep: &str) -> Vec<Toks<'a>> {
        let mut out = vec![];
        let (mut from, mut i) = (0, 0);
        while i < self.len() {
            match self.s(i) {
                "(" | "[" | "{" => {
                    i = self.close(i);
                    continue;
                }
                s if s == sep => {
                    out.push(self.sub(from, i));
                    from = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        out.push(self.sub(from, self.len()));
        out
    }
    fn find(&self, word: &str) -> Option<usize> {
        let mut i = 0;
        while i < self.len() {
            match self.s(i) {
                "(" | "[" | "{" => i = self.close(i),
                s if s == word => return Some(i),
                _ => i += 1,
            }
        }
        None
    }
}

/// The columns a pipeline returns.
fn pipeline(t: Toks, env: &Env, depth: usize) -> Vec<Col> {
    if depth > 12 {
        return vec![];
    }
    let parts = t.parts("|");
    let mut cols = source(parts[0], env, depth);
    for p in &parts[1..] {
        cols = operator(*p, cols, env, depth);
    }
    cols
}

/// The columns of what a pipeline starts with.
fn source(t: Toks, env: &Env, depth: usize) -> Vec<Col> {
    match t.s(0) {
        "(" => pipeline(t.sub(1, t.close(0) - 1), env, depth + 1),
        "union" => union(t.sub(1, t.len()), vec![], env, depth),
        "print" => named(t.sub(1, t.len()), &[], "print_"),
        "range" => t.name(1).map(|n| vec![col(n, "")]).unwrap_or_default(),
        "datatable" | "externaldata" => declared(t.sub(2, t.close(1).saturating_sub(1))),
        "materialize" | "view" if t.s(1) == "(" => pipeline(t.sub(2, t.close(1) - 1), env, depth + 1),
        "table" | "materialized_view" | "external_table" if t.s(1) == "(" => {
            let raw = t.t.get(2).filter(|t| t.kind == TokenKind::String).map(|x| x.text(t.src).trim_matches(['\'', '"']).to_string());
            raw.map(|n| env.columns(&n)).unwrap_or_default()
        }
        // another database's table can have other columns
        "database" | "cluster" => vec![],
        _ => t.name(0).map(|n| env.columns(&n)).unwrap_or_default(),
    }
}

/// `a:string, b:long`.
fn declared(t: Toks) -> Vec<Col> {
    t.parts(",").iter().filter_map(|p| Some(col(p.name(0)?, p.s(2)))).collect()
}

fn union(t: Toks, mut cols: Vec<Col>, env: &Env, depth: usize) -> Vec<Col> {
    for p in t.parts(",") {
        // `union kind=outer withsource=Source A, B`
        let mut i = 0;
        while p.s(i + 1) == "=" {
            if p.s(i) == "withsource" {
                cols.extend(p.name(i + 2).map(|n| col(n, "string")));
            }
            i += 3;
        }
        add(&mut cols, source(p.sub(i, p.len()), env, depth + 1));
    }
    cols
}

fn add(cols: &mut Vec<Col>, more: Vec<Col>) {
    for c in more {
        if !cols.iter().any(|x| x.name == c.name) {
            cols.push(c);
        }
    }
}

/// The columns of a list of expressions: `a`, `x = a + 1`, `count()`, `(p, q) = f()`.
fn named(t: Toks, from: &[Col], other: &str) -> Vec<Col> {
    let mut out: Vec<Col> = vec![];
    for (n, p) in t.parts(",").into_iter().enumerate() {
        if p.len() == 0 {
            continue;
        }
        if p.s(1) == "=" {
            out.extend(p.name(0).map(|n| col(n, kind_of(p.sub(2, p.len()), from))));
        } else if p.s(0) == "(" && p.s(p.close(0)) == "=" {
            out.extend(p.sub(1, p.close(0) - 1).parts(",").iter().filter_map(|x| x.name(0)).map(|n| col(n, "")));
        } else if p.s(1) == "(" {
            // `count()` is count_, `bin(at, 1h)` is at, `avg(value)` is avg_value
            let args = p.sub(2, p.close(1).saturating_sub(1));
            let ty = kind_of(p, from);
            match p.s(0) {
                "arg_max" | "arg_min" => {
                    for a in args.parts(",") {
                        match a.s(0) {
                            "*" => out.extend(from.iter().filter(|c| !out.iter().any(|o| o.name == c.name)).cloned().collect::<Vec<_>>()),
                            _ => out.extend(a.name(0).filter(|_| a.len() == 1).map(|n| col(n.clone(), from.iter().find(|c| c.name == n).map_or("", |c| &c.ty)))),
                        }
                    }
                }
                f if KQL_AGGREGATES.contains(&f) => out.push(col(format!("{f}_{}", args.name(0).filter(|_| args.parts(",")[0].len() == 1).unwrap_or_default()), ty)),
                _ => out.extend(args.name(0).filter(|n| from.iter().any(|c| c.name == *n)).map(|n| col(n, ty))),
            }
        } else if p.len() == 1 && p.s(0) != "*" {
            out.extend(p.name(0).map(|n| col(n.clone(), from.iter().find(|c| c.name == n).map_or("", |c| &c.ty))));
        } else if !other.is_empty() {
            out.push(col(format!("{other}{n}"), ""));
        } else if let Some(name) = p.name(p.len() - 1).filter(|_| p.s(p.len() - 2) == ".") {
            // `props.build` is props_build
            out.push(col(format!("{}_{name}", p.name(0).unwrap_or_default()), "dynamic"));
        }
    }
    out
}

/// The type of an expression, where its first word says it.
fn kind_of<'a>(p: Toks<'a>, from: &'a [Col]) -> &'a str {
    if p.len() == 1 {
        return p.name(0).and_then(|n| from.iter().find(|c| c.name == n)).map_or("", |c| &c.ty);
    }
    if p.s(1) != "(" || p.close(1) != p.len() {
        return "";
    }
    match p.s(0) {
        "count" | "countif" | "dcount" | "dcountif" | "count_distinct" | "count_distinctif" | "strlen" | "array_length" | "tolong" | "row_number" | "datetime_diff" | "indexof" => "long",
        "avg" | "avgif" | "stdev" | "variance" | "todouble" | "toreal" | "geo_distance_2points" | "rand" => "real",
        "toint" | "getyear" | "getmonth" | "monthofyear" | "dayofmonth" | "dayofyear" | "hourofday" | "datetime_part" => "int",
        "tostring" | "strcat" | "strcat_delim" | "substring" | "tolower" | "toupper" | "replace_string" | "replace_regex" | "format_datetime" | "format_timespan" | "extract" | "trim" | "url_decode" | "url_encode" => "string",
        "make_list" | "make_set" | "make_bag" | "parse_json" | "todynamic" | "pack_all" | "pack_array" | "bag_pack" | "split" | "array_concat" => "dynamic",
        "todatetime" | "now" | "ago" | "datetime_add" | "startofday" | "startofweek" | "startofmonth" | "startofyear" | "endofday" | "make_datetime" | "ingestion_time" => "datetime",
        "isnull" | "isnotnull" | "isempty" | "isnotempty" | "tobool" | "not" => "bool",
        "bin" | "min" | "max" | "sum" | "floor" | "take_any" | "round" | "abs" => p.name(2).and_then(|n| from.iter().find(|c| c.name == n)).map_or("", |c| &c.ty),
        _ => "",
    }
}

/// The columns after an operator.
fn operator(t: Toks, mut cols: Vec<Col>, env: &Env, depth: usize) -> Vec<Col> {
    let rest = t.sub(1, t.len());
    // `kind=inner`, `hint.strategy=shuffle` before what the operator works on
    let skip = |t: Toks| {
        let mut i = 0;
        loop {
            if t.s(i + 1) == "=" && matches!(t.s(i), "kind" | "with_itemindex" | "bagexpansion" | "isfuzzy" | "flags") {
                i += 3;
            } else if t.s(i) == "hint" && t.s(i + 1) == "." {
                i += 5;
            } else {
                return i;
            }
        }
    };
    let wild = |t: Toks| -> Vec<String> {
        let list = t.parts(",");
        cols.iter()
            .filter(|c| {
                list.iter().any(|p| {
                    let pattern: String = (0..p.len()).map(|i| p.name(i).unwrap_or_else(|| p.s(i).to_string())).collect();
                    match pattern.split_once('*') {
                        Some((a, z)) => c.name.len() >= a.len() + z.len() && c.name.starts_with(a) && c.name.ends_with(z.trim_end_matches('*')),
                        None => c.name == pattern,
                    }
                })
            })
            .map(|c| c.name.clone())
            .collect()
    };
    match t.s(0) {
        "project" | "distinct" => {
            if rest.s(0) == "*" {
                return cols;
            }
            named(rest, &cols, "")
        }
        "extend" => {
            for c in named(rest, &cols, "") {
                match cols.iter_mut().find(|x| x.name == c.name) {
                    Some(x) => *x = c,
                    None => cols.push(c),
                }
            }
            cols
        }
        "project-away" => {
            let gone = wild(rest);
            cols.retain(|c| !gone.contains(&c.name));
            cols
        }
        "project-keep" => {
            let kept = wild(rest);
            cols.retain(|c| kept.contains(&c.name));
            cols
        }
        "project-rename" => {
            for p in rest.parts(",").iter().filter(|p| p.s(1) == "=") {
                if let (Some(new), Some(old)) = (p.name(0), p.name(2)) {
                    if let Some(c) = cols.iter_mut().find(|c| c.name == old) {
                        c.name = new;
                    }
                }
            }
            cols
        }
        "summarize" | "make-series" => {
            let rest = rest.sub(skip(rest), rest.len());
            let by = rest.find("by").unwrap_or(rest.len());
            let mut aggregates = rest.sub(0, by);
            let mut axis = vec![];
            if t.s(0) == "make-series" {
                let on = aggregates.find("on").unwrap_or(by);
                axis = named(aggregates.sub(on + 1, aggregates.find("from").or(aggregates.find("in")).or(aggregates.find("step")).unwrap_or(by)), &cols, "");
                aggregates = aggregates.sub(0, on);
            }
            let mut out = named(rest.sub(by + 1, rest.len()), &cols, "");
            add(&mut out, named(aggregates, &cols, ""));
            add(&mut out, axis);
            out
        }
        "count" => vec![col("Count", "long")],
        "getschema" => vec![col("ColumnName", "string"), col("ColumnOrdinal", "int"), col("DataType", "string"), col("ColumnType", "string")],
        "join" | "lookup" => {
            let kind = (0..rest.len()).find(|i| rest.s(*i) == "kind").map_or("", |i| rest.s(i + 2));
            let r = rest.sub(skip(rest), rest.len());
            let end = r.find("on").unwrap_or(r.len());
            let right = source(r.sub(0, end), env, depth + 1);
            match kind {
                "leftsemi" | "leftanti" | "anti" => cols,
                "rightsemi" | "rightanti" => right,
                _ => {
                    // a name both sides have gets a 1 on the right
                    let keys: Vec<String> = r.sub(end + 1, r.len()).parts(",").iter().filter(|p| p.len() == 1).filter_map(|p| p.name(0)).collect();
                    let lookup = t.s(0) == "lookup";
                    for mut c in right {
                        if cols.iter().any(|x| x.name == c.name) {
                            if lookup && keys.contains(&c.name) {
                                continue;
                            }
                            c.name.push('1');
                        }
                        cols.push(c);
                    }
                    cols
                }
            }
        }
        "union" => union(rest, cols, env, depth),
        "mv-expand" => {
            let mut more = named(rest.sub(skip(rest), rest.find("limit").unwrap_or(rest.len())), &cols, "");
            more.retain(|c| !cols.iter().any(|x| x.name == c.name));
            cols.extend(more);
            cols
        }
        "parse" | "parse-where" => {
            // `parse text with "a" name:string "b" other`
            let from = rest.find("with").unwrap_or(rest.len());
            let mut i = from + 1;
            while i < rest.len() {
                if let Some(n) = rest.name(i).filter(|_| rest.s(i) != "*") {
                    let typed = rest.s(i + 1) == ":";
                    add(&mut cols, vec![col(n, if typed { rest.s(i + 2) } else { "string" })]);
                    i += if typed { 3 } else { 1 };
                } else {
                    i += 1;
                }
            }
            cols
        }
        "parse-kv" => {
            if let Some(a) = rest.find("as") {
                add(&mut cols, declared(rest.sub(a + 2, rest.close(a + 1).saturating_sub(1))));
            }
            cols
        }
        "reduce" => vec![col("Pattern", "string"), col("Count", "long"), col("Representative", "string")],
        // the plugin decides
        "evaluate" | "graph-match" | "graph-to-table" | "invoke" => vec![],
        _ => cols,
    }
}

/// Input to [`complete_kql`].
#[derive(Clone, Copy, Debug)]
pub struct KqlCompletionRequest<'a> {
    /// The full editor text.
    pub text: &'a str,
    /// Cursor position as a byte offset into `text` (clamped to a char boundary).
    pub cursor: usize,
    /// The database's tables, views, functions and columns.
    pub catalog: Option<&'a DatabaseCatalog>,
    /// Database names on the cluster (for `database('…')`).
    pub databases: &'a [String],
    /// The user's own snippets.
    pub user_snippets: &'a [UserSnippet],
    /// Maximum items to return (0 = unlimited).
    pub max_items: usize,
}

/// What the cursor is at.
#[derive(Debug, PartialEq)]
enum Place {
    Nothing,
    /// The first word of a block: a table, a `let`, or a command.
    Start,
    /// Where a table can stand.
    Table,
    /// After `|`.
    Operator,
    /// In an expression of the operator named.
    Expression(String),
    JoinKind,
    Chart,
    Plugin,
    Database,
}

/// Completions at the cursor. Never panics, and offers what it can on a query that is half written.
pub fn complete_kql(req: &KqlCompletionRequest) -> Completions {
    let text = req.text;
    let mut cursor = req.cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let none = Completions { items: vec![], replace_start: cursor, replace_end: cursor, value_column: None };
    // in a comment: a `// cobalt` directive's words, or nothing
    if let Some(c) = lex(text, LineState::INITIAL).0.iter().find(|t| t.kind == TokenKind::LineComment && t.start < cursor && cursor <= t.end) {
        let Some((at, words)) = crate::directives::complete(&text[c.start..cursor], &columns_after(req, c.end)) else { return none };
        let end = text[cursor..].find(char::is_whitespace).map_or(text.len(), |p| cursor + p);
        let items = words.into_iter().enumerate().map(|(i, (label, insert, detail))| item(label, insert, CompletionKind::Directive, Some(detail.into()), 1000 - i as i32));
        return Completions { items: items.collect(), replace_start: c.start + at, replace_end: end, value_column: None };
    }
    // the block, up to the cursor; a caret on the blank lines after one starts another
    let block = blocks(text).into_iter().find(|b| b.start <= cursor && cursor <= b.end).or_else(|| {
        let b = block_at(text, cursor).filter(|b| b.end < cursor)?;
        let gap = &text[b.end..cursor];
        // whole lines between the two; the one with the caret on it doesn't count
        let lines: Vec<&str> = gap.split('\n').collect();
        let apart = lines.len() > 2 && lines[1..lines.len() - 1].iter().any(|l| l.trim().is_empty());
        (!apart || text[..b.end].ends_with([';', '|', ','])).then_some(b)
    });
    let base = block.map_or(cursor, |b| b.start);
    let base = if base == cursor { text[..cursor].rfind('\n').map_or(0, |p| p + 1) } else { base };
    let before = &text[base..cursor];
    let (all, state) = lex(before, LineState::INITIAL);
    if state.in_string.is_some() {
        return none;
    }
    let mut toks: Vec<Token> = all.iter().copied().filter(|t| !t.kind.is_trivia()).collect();
    if let Some(last) = all.last() {
        let s = last.text(before);
        let open_text = last.kind == TokenKind::String && !(s.len() > 1 && s.ends_with(['\'', '"']));
        if last.kind == TokenKind::LineComment || (open_text && !is_database_arg(before, &toks)) || last.kind == TokenKind::Number {
            return none;
        }
    }
    // the word being typed
    let bytes = text.as_bytes();
    let mut start = cursor;
    while start > base && ident_part(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = cursor;
    while end < bytes.len() && ident_part(bytes[end]) {
        end += 1;
    }
    // `project-aw`, `.create-or`, `.show tab`
    let line_start = text[..cursor].rfind('\n').map_or(0, |p| p + 1).max(base);
    let line = &text[line_start..cursor];
    let dashed = line.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).map_or(line_start, |p| line_start + p + 1);
    if dashed < start && text[dashed..start].contains('-') && KQL_OPERATORS.iter().any(|o| o.0.starts_with(&text[dashed..cursor])) {
        start = dashed;
        while end < bytes.len() && (ident_part(bytes[end]) || bytes[end] == b'-') {
            end += 1;
        }
    }
    let command = line.trim_start().starts_with('.') && text[base..line_start].trim().is_empty();
    if command {
        let start = cursor - line.trim_start().len();
        let items = COMMANDS.iter().map(|(c, d)| item(c.split("${").next().unwrap_or(c).split('\n').next().unwrap_or(c).trim_end(), *c, if c.contains('$') { CompletionKind::Snippet } else { CompletionKind::Keyword }, Some((*d).into()), if d.starts_with("Changes") { 50 } else { 60 }));
        return finish(items.collect(), &text[start..cursor], start, cursor.max(end), req.max_items);
    }
    let prefix = &text[start..cursor];
    toks.retain(|t| base + t.start < start);
    let t = Toks { src: before, t: &toks };
    // a command's text isn't a query, except after `<|`
    if t.s(0).starts_with('.') && t.find("<|").is_none() && !toks.iter().any(|x| x.text(before) == "{") {
        let tables = objects(req, &Env { catalog: req.catalog, lets: vec![] });
        return finish(tables, prefix, start, end, req.max_items);
    }
    let (statement, inner) = scope(t);
    let env = lets(&statement, req.catalog);
    let parts = inner.parts("|");
    let last = parts[parts.len() - 1];
    let place = place(t, inner, last, parts.len() > 1);
    let mut items = vec![];
    match &place {
        Place::Nothing => return none,
        Place::Operator => items.extend(KQL_OPERATORS.iter().filter(|o| !matches!(o.0, "print" | "range")).map(|(o, d)| item(*o, *o, CompletionKind::Keyword, Some((*d).into()), 90))),
        Place::JoinKind => items.extend(JOIN_KINDS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, Some("Join kind".into()), 90))),
        Place::Chart => items.extend(CHARTS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, Some("Chart".into()), 90))),
        Place::Plugin => items.extend(PLUGINS.iter().map(|k| item(*k, format!("{k}("), CompletionKind::Function, Some("Plugin".into()), 90))),
        Place::Database => {
            // the text between the quotes is what is replaced
            let quote = all.last().map_or(0, |t| base + t.start + 1);
            let names = req.databases.iter().map(|d| item(d.clone(), d.clone(), CompletionKind::Database, None, 90)).collect();
            return finish(names, &text[quote..cursor], quote, cursor, req.max_items);
        }
        Place::Start | Place::Table => {
            items.extend(objects(req, &env));
            items.extend(SOURCES.iter().map(|k| item(*k, *k, CompletionKind::Keyword, None, 60)));
            items.extend(["database", "materialized_view", "external_table"].iter().map(|f| item(*f, format!("{f}("), CompletionKind::Function, Some("Function".into()), 55)));
            if place == Place::Start {
                items.extend(KQL_SNIPPETS.iter().map(|s| item(s.prefix, s.body, CompletionKind::Snippet, Some(s.label.into()), 45)));
                items.extend(req.user_snippets.iter().map(|s| item(s.prefix.clone(), s.body.clone(), CompletionKind::Snippet, Some(if s.label.is_empty() { s.prefix.clone() } else { s.label.clone() }), 46)));
            }
        }
        Place::Expression(op) => {
            // the row as it comes into this operator
            let mut cols = if parts.len() > 1 { source(parts[0], &env, 0) } else { vec![] };
            for p in parts.iter().take(parts.len() - 1).skip(1) {
                cols = operator(*p, cols, &env, 0);
            }
            // `on` matches both sides; `summarize` can use only what came in
            if matches!(op.as_str(), "join" | "lookup") {
                let both = operator(last, cols.clone(), &env, 0);
                add(&mut cols, both);
            }
            items.extend(cols.iter().map(|c| item(c.name.clone(), quote_name(&c.name), CompletionKind::Column, (!c.ty.is_empty()).then(|| c.ty.clone()), 100)));
            items.extend(env.lets.iter().map(|(n, _)| item(n.clone(), quote_name(n), CompletionKind::Variable, Some("let".into()), 92)));
            if let Some(cat) = req.catalog {
                items.extend(cat.objects.iter().filter(|o| matches!(o.kind, ObjectKind::ScalarFunction | ObjectKind::TableFunction)).map(|o| item(o.name.clone(), format!("{}(", quote_name(&o.name)), CompletionKind::ScalarFunction, Some("Stored function".into()), 80)));
            }
            let aggregates = matches!(op.as_str(), "summarize" | "make-series" | "top-nested" | "mv-apply");
            items.extend(KQL_AGGREGATES.iter().filter(|_| aggregates).map(|f| item(*f, format!("{f}("), CompletionKind::Function, Some("Aggregation".into()), 75)));
            items.extend(KQL_FUNCTIONS.iter().map(|f| item(*f, format!("{f}("), CompletionKind::Function, Some("Function".into()), 60)));
            items.extend(["datetime", "timespan", "dynamic", "guid"].iter().map(|f| item(*f, format!("{f}("), CompletionKind::Type, Some("Literal".into()), 58)));
            let words: &[&str] = match op.as_str() {
                "sort" | "order" | "top" => &["by", "asc", "desc", "nulls first", "nulls last"],
                "summarize" => &["by"],
                "make-series" => &["by", "default", "on", "from", "to", "step"],
                "join" => &["on", "kind"],
                "lookup" => &["on", "kind"],
                "parse" | "parse-where" => &["with", "kind"],
                "mv-expand" => &["to typeof", "limit"],
                _ => &[],
            };
            items.extend(words.iter().map(|w| item(*w, *w, CompletionKind::Keyword, None, 78)));
            items.extend(COMPARISONS.iter().chain(&["true", "false"]).map(|w| item(*w, *w, CompletionKind::Keyword, None, 50)));
        }
    }
    finish(items, prefix, start, end, req.max_items)
}

/// The `let` names that statements define.
fn lets<'a>(statements: &[Toks], catalog: Option<&'a DatabaseCatalog>) -> Env<'a> {
    let mut env = Env { catalog, lets: vec![] };
    for s in statements {
        if s.s(0) == "let" && s.s(2) == "=" {
            if let Some(n) = s.name(1) {
                let body = s.sub(3, s.len());
                let tabular = body.find("|").is_some() || matches!(body.s(0), "datatable" | "materialize" | "union" | "print" | "range" | "externaldata" | "view") || (body.len() == 1 && body.name(0).is_some_and(|n| env.is_table(&n)));
                let cols = tabular.then(|| pipeline(body, &env, 0));
                env.lets.push((n, cols));
            }
        }
    }
    env
}

/// Whether the text being typed is the name in `database('…`.
fn is_database_arg(src: &str, toks: &[Token]) -> bool {
    let n = toks.len();
    n >= 3 && toks[n - 2].text(src) == "(" && toks[n - 3].text(src) == "database"
}

/// The statements of the block before the one the cursor is in, and the innermost pipeline the
/// cursor is in: a subquery in brackets, or the statement itself.
fn scope(t: Toks) -> (Vec<Toks>, Toks) {
    // brackets that are open at the cursor, with their positions
    let mut open: Vec<usize> = vec![];
    let mut statements = vec![];
    let mut from = 0;
    for i in 0..t.len() {
        match t.s(i) {
            "(" | "[" | "{" => open.push(i),
            ")" | "]" | "}" => {
                open.pop();
            }
            ";" if open.is_empty() => {
                statements.push(t.sub(from, i));
                from = i + 1;
            }
            _ => {}
        }
    }
    for &o in open.iter().rev() {
        let inside = t.sub(o + 1, t.len());
        let before = if o > 0 { t.s(o - 1) } else { "" };
        // `f(a | …` isn't KQL, so a pipe makes it a subquery; so do these before the bracket
        let sub = inside.find("|").is_some() || (t.s(o) == "{") || (inside.len() == 0 && takes_table(t, o, before));
        if sub {
            let mut inside = inside;
            if t.s(o) == "{" {
                if let Some(k) = (0..inside.len()).rev().find(|k| inside.s(*k) == ";") {
                    statements.extend(inside.sub(0, k).parts(";"));
                    inside = inside.sub(k + 1, inside.len());
                }
            }
            return (statements, inside);
        }
    }
    let mut s = t.sub(from, t.len());
    if s.s(0) == "let" && s.s(2) == "=" {
        s = s.sub(3, s.len());
    } else if let Some(p) = s.find("<|") {
        s = s.sub(p + 1, s.len());
    }
    (statements, s)
}

/// Whether the bracket at `o` starts a table: after `join`, `union`, `in`, `toscalar`.
fn takes_table(t: Toks, o: usize, before: &str) -> bool {
    if matches!(before, "in" | "!in" | "in~" | "!in~" | "toscalar" | "materialize" | "join" | "lookup" | "union" | "" | ",") && !(before == "," && !(0..o).rev().take_while(|k| t.s(*k) != "|").any(|k| t.s(k) == "union")) {
        return true;
    }
    // `join kind=inner (`
    (0..o).rev().take_while(|k| t.s(*k) != "|").any(|k| matches!(t.s(k), "join" | "lookup")) && !(0..o).rev().take_while(|k| t.s(*k) != "|").any(|k| t.s(k) == "on")
}

fn place(t: Toks, inner: Toks, last: Toks, piped: bool) -> Place {
    let n = last.len();
    let prev = if n > 0 { last.s(n - 1) } else { "" };
    if n > 1 && last.s(n - 2) == "(" && last.s(n.saturating_sub(3)) == "database" && last.t[n - 1].kind == TokenKind::String {
        return Place::Database;
    }
    if prev == "." || prev == ":" {
        return Place::Nothing;
    }
    if n == 0 {
        return if piped {
            Place::Operator
        } else if t.len() == 0 {
            Place::Start
        } else {
            Place::Table
        };
    }
    let op = last.s(0);
    if !piped {
        return match op {
            "let" | "set" | "declare" => Place::Nothing,
            "print" | "range" => Place::Expression(op.into()),
            "union" | "find" | "search" if prev == "," || n == 1 || (last.s(n.saturating_sub(2)) == "=") => Place::Table,
            // `T w`: only a pipe can follow
            _ if inner.find("(").is_some() || matches!(prev, "=" | "(" | "," | "+" | "-" | ">" | "<" | "==") => Place::Expression(String::new()),
            _ => Place::Nothing,
        };
    }
    match op {
        "join" | "lookup" | "union" => {
            if prev == "=" && last.s(n.saturating_sub(2)) == "kind" {
                return Place::JoinKind;
            }
            let on = last.find("on").is_some();
            if op != "union" && on {
                return Place::Expression(op.into());
            }
            if n == 1 || prev == "," || (n >= 4 && last.s(n - 2) == "=") {
                return Place::Table;
            }
            Place::Expression(op.into())
        }
        "render" => if n == 1 { Place::Chart } else { Place::Nothing },
        "evaluate" if n == 1 => Place::Plugin,
        "as" => Place::Nothing,
        _ => Place::Expression(op.into()),
    }
}

/// The tables, views, functions and `let` tables a query can start with.
fn objects(req: &KqlCompletionRequest, env: &Env) -> Vec<CompletionItem> {
    let mut out: Vec<CompletionItem> = env.lets.iter().map(|(n, c)| item(n.clone(), quote_name(n), if c.is_some() { CompletionKind::Alias } else { CompletionKind::Variable }, Some("let".into()), 95)).collect();
    let Some(cat) = req.catalog else { return out };
    out.extend(cat.objects.iter().map(|o| {
        let name = quote_name(&o.name);
        match o.kind {
            ObjectKind::View => item(o.name.clone(), name, CompletionKind::View, Some("Materialized view".into()), 90),
            ObjectKind::Synonym => item(o.name.clone(), format!("external_table({})", quote_text(&o.name)), CompletionKind::Table, Some("External table".into()), 88),
            ObjectKind::ScalarFunction | ObjectKind::TableFunction => item(o.name.clone(), format!("{name}("), CompletionKind::TableFunction, Some("Stored function".into()), 86),
            _ => item(o.name.clone(), name, CompletionKind::Table, Some("Table".into()), 90),
        }
    }));
    out
}

fn item(label: impl Into<String>, insert: impl Into<String>, kind: CompletionKind, detail: Option<String>, score: i32) -> CompletionItem {
    CompletionItem { label: label.into(), insert: insert.into(), kind, detail, score }
}

fn finish(mut items: Vec<CompletionItem>, prefix: &str, start: usize, end: usize, max: usize) -> Completions {
    let p = prefix.to_lowercase();
    items.retain_mut(|i| {
        let l = i.label.to_lowercase();
        if l.starts_with(&p) {
            i.score += if p.is_empty() { 0 } else if l == p { 1010 } else { 1000 };
            true
        } else {
            l.contains(&p)
        }
    });
    items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert((i.label.clone(), i.insert.clone())));
    if max > 0 {
        items.truncate(max);
    }
    Completions { items, replace_start: start, replace_end: end, value_column: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::{ColumnInfo, ObjectRef};

    fn kinds(src: &str) -> Vec<(TokenKind, &str)> {
        let toks = lex(src, LineState::INITIAL).0;
        assert_eq!(toks.iter().map(|t| t.text(src)).collect::<String>(), src, "tokens cover the text");
        toks.into_iter().filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Newline)).map(|t| (t.kind, t.text(src))).collect()
    }

    #[test]
    fn words_names_and_literals() {
        use TokenKind::*;
        assert_eq!(
            kinds("events // all\n| where level != 'it\\'s' and ['two words'] !in~ (\"a\", @\"b\\\")"),
            vec![
                (Identifier, "events"), (LineComment, "// all"), (Operator, "|"), (Keyword, "where"), (Identifier, "level"), (Operator, "!="), (String, "'it\\'s'"), (Keyword, "and"),
                (BracketedIdentifier, "['two words']"), (Keyword, "!in~"), (Punct, "("), (String, "\"a\""), (Punct, ","), (String, "@\"b\\\""), (Punct, ")"),
            ]
        );
        assert_eq!(kinds("| project-away props[\"a\"].count, 1.5h, 1..5, 0x1F, 1e5"), vec![
            (Operator, "|"), (Keyword, "project-away"), (Identifier, "props"), (Punct, "["), (String, "\"a\""), (Punct, "]"), (Punct, "."), (Identifier, "count"), (Punct, ","), (Number, "1.5h"), (Punct, ","),
            (Number, "1"), (Operator, ".."), (Number, "5"), (Punct, ","), (Number, "0x1F"), (Punct, ","), (Number, "1e5"),
        ]);
        assert_eq!(kinds(".create-or-alter function f() { T | count }")[..3], [(Keyword, ".create-or-alter"), (Identifier, "function"), (Identifier, "f")]);
        assert_eq!(kinds("| summarize count(), avg(x) by sample")[1..], [(Keyword, "summarize"), (Function, "count"), (Punct, "("), (Punct, ")"), (Punct, ","), (Function, "avg"), (Punct, "("), (Identifier, "x"), (Punct, ")"), (Keyword, "by"), (Identifier, "sample")]);
        assert_eq!(kinds("on $left.a == $right.b")[1..3], [(Variable, "$left"), (Punct, ".")]);
        // a quote that isn't closed ends with the line
        assert_eq!(kinds("print 'a\nT")[1..], [(String, "'a"), (Identifier, "T")]);
        kinds("é ['ü'] 'ß\\é' € ~ `` ~~~é");
    }

    #[test]
    fn long_texts_go_on_over_lines() {
        let (t, st) = lex("print ```a", LineState::INITIAL);
        assert_eq!((t.last().unwrap().kind, st.in_string), (TokenKind::String, Some('`')));
        let (t, st) = lex("", st);
        assert!(t.is_empty() && st == LineState::INITIAL || st.in_string.is_none());
        let (t, st) = lex("b ' ``` , x", LineState { in_string: Some('`'), ..LineState::INITIAL });
        assert_eq!((t[0].end, t[0].kind, st.in_string), (7, TokenKind::String, None));
    }

    fn texts(s: &str) -> Vec<(&str, u32)> {
        blocks(s).iter().map(|b| (&s[b.start..b.end], b.line)).collect()
    }

    #[test]
    fn blank_lines_separate_blocks() {
        assert_eq!(texts("// first\nT\n| take 1\n\n// only a note\n\n\nU | count // end\n"), vec![("T\n| take 1", 2), ("U | count", 8)]);
        assert_eq!(texts("T\r\n| take 1\r\n  \r\nU"), vec![("T\r\n| take 1", 1), ("U", 4)]);
        // what only prepares belongs to what follows; two queries don't
        assert_eq!(texts("let a = 1;\n\nset x;\n\nT | where b == a"), vec![("let a = 1;\n\nset x;\n\nT | where b == a", 1)]);
        assert_eq!(texts("let a = 1;\nT;\n\nU").len(), 2);
        assert_eq!(texts("T\n\n| take 1\n|\n\ncount").len(), 1);
        assert_eq!(texts(".create function f() {\n  let a = 1;\n\n  T\n}\n\nf()"), vec![(".create function f() {\n  let a = 1;\n\n  T\n}", 1), ("f()", 7)]);
        assert_eq!(texts("print ```a\n\nb```\n\nT").len(), 2);
        assert_eq!(texts(".ingest inline into table T <|\n1,(a\n2,b\n\nT")[1].0, "T");
        // an open bracket doesn't swallow the rest
        assert_eq!(texts("T | where (a > 1\n\nU").len(), 2);
        assert!(texts("\n// nothing\n").is_empty());
    }

    #[test]
    fn the_block_at_the_caret() {
        let s = "T\n| take 1\n\n// about U\nU\n\nV";
        let at = |c: usize| block_at(s, c).map(|b| &s[b.start..b.end]);
        assert_eq!([at(0), at(10), at(11), at(15), at(s.len()), at(24)], [Some("T\n| take 1"), Some("T\n| take 1"), Some("T\n| take 1"), Some("U"), Some("V"), Some("U")]);
        assert_eq!(block_at("// x", 1), None);
        assert_eq!(block_at("\n\nT", 0).map(|b| b.start), Some(2));
    }

    #[test]
    fn what_writes() {
        let w = |s: &str| crate::readonly::first_write(s, crate::Dialect::Kql);
        assert_eq!(w("T | where a == '.drop table T'\n\n.show tables | count\n\nlet a = 1; T"), None);
        assert_eq!(w("T\n\n// clean\n.drop table T"), Some(".drop table T".into()));
        assert!(w(".set-or-append T <| U").is_some() && w("evaluate sql_request('x', 'DROP')").is_some() && w(".showx").is_some());
        let a = |s: &str| crate::readonly::agent_may_run(s, crate::Dialect::Kql).is_ok();
        assert!(a("T | take 1") && a(".show tables") && a("let a = 1;\nT | where b == a"));
        assert!(!a("T\n\nU") && !a(".clear table T data") && !a("cluster('x').database('y').T") && !a("externaldata(a:string)['https://x']") && !a("") && !a("print 1 | evaluate http_request_post('x')"));
    }

    #[test]
    fn names_are_quoted_when_they_must_be() {
        for name in ["title", "flags", "card", "kind", "uniqueid"] {
            assert_eq!(quote_name(name), format!("['{name}']"));
        }
        assert_eq!(quote_name("level"), "level");
        assert_eq!([quote_name("a_1"), quote_name("two words"), quote_name("it's"), quote_name("where"), quote_name("1st")], ["a_1", "['two words']", "['it\\'s']", "['where']", "['1st']"].map(String::from));
    }

    fn catalog() -> DatabaseCatalog {
        let mut c = DatabaseCatalog { database: "db".into(), ..Default::default() };
        let mut add = |id: i32, name: &str, kind: ObjectKind, cols: &[(&str, SqlType)]| {
            c.objects.push(ObjectRef { database: "db".into(), schema: String::new(), name: name.into(), kind, object_id: Some(id) });
            c.columns.insert(id, cols.iter().enumerate().map(|(i, (n, t))| ColumnInfo::new(*n, t.clone(), true, i)).collect());
        };
        add(1, "events", ObjectKind::Table, &[("id", SqlType::BigInt), ("at", SqlType::DateTime2 { scale: 7 }), ("device", SqlType::NVarChar { len: None }), ("props", SqlType::Json)]);
        add(2, "devices", ObjectKind::Table, &[("device", SqlType::NVarChar { len: None }), ("site name", SqlType::NVarChar { len: None })]);
        add(3, "events_of", ObjectKind::TableFunction, &[]);
        c
    }

    /// Labels offered at `^`, best first.
    fn at(marked: &str) -> Vec<String> {
        let cursor = marked.find('^').unwrap();
        let text = marked.replacen('^', "", 1);
        let c = catalog();
        let dbs = ["db".to_string(), "other".to_string()];
        complete_kql(&KqlCompletionRequest { text: &text, cursor, catalog: Some(&c), databases: &dbs, user_snippets: &[], max_items: 0 }).items.into_iter().map(|i| i.label).collect()
    }
    fn cols(marked: &str) -> Vec<String> {
        let cursor = marked.find('^').unwrap();
        let text = marked.replacen('^', "", 1);
        let c = catalog();
        complete_kql(&KqlCompletionRequest { text: &text, cursor, catalog: Some(&c), databases: &[], user_snippets: &[], max_items: 0 }).items.into_iter().filter(|i| i.kind == CompletionKind::Column).map(|i| i.label).collect()
    }

    #[test]
    fn a_block_starts_with_tables_and_a_pipe_with_operators() {
        assert_eq!(at("^")[..3], ["devices", "events", "events_of"]);
        assert_eq!(at("ev^")[..2], ["events", "events_of"]);
        assert_eq!(at("events\n| ^").len(), KQL_OPERATORS.len() - 2);
        assert_eq!(at("events | project-aw^")[0], "project-away");
        assert_eq!(at("events | take 1\n\n^")[0], "devices");
        assert_eq!(at("events | join kind=^")[0], "fullouter");
        assert_eq!(at("events | render ti^")[0], "timechart");
        assert_eq!(at("events | evaluate piv^")[0], "pivot");
        assert_eq!(at("events | join kind=inner (dev^")[0], "devices");
        assert_eq!(at("union events, ^")[0], "devices");
        assert_eq!(at("database('o^")[0], "other");
        assert!(at(".show tab^")[0].starts_with(".show table"));
        assert_eq!(at("let hot = events | where id > 1;\nho^")[0], "hot");
        for nothing in ["events | where device == 'a^'", "// ev^", "events | where at > ago(1^", "events | as ^", "events ^"] {
            assert!(at(nothing).is_empty(), "{nothing}: {:?}", at(nothing));
        }
    }

    #[test]
    fn columns_follow_the_pipeline() {
        assert_eq!(cols("events | where ^"), ["at", "device", "id", "props"]);
        assert_eq!(cols("events | project id, day = startofday(at) | where ^"), ["day", "id"]);
        assert_eq!(cols("events | extend x = 1 | project-away i*, props | where ^"), ["at", "device", "x"]);
        assert_eq!(cols("events | summarize count(), n = dcount(id), avg(id) by device, bin(at, 1h) | where ^"), ["at", "avg_id", "count_", "device", "n"]);
        assert_eq!(cols("events | project-rename when = at | where wh^"), ["when"]);
        assert_eq!(cols("events | join kind=leftouter (devices) on device | where ^"), ["at", "device", "device1", "id", "props", "site name"]);
        assert_eq!(cols("events | lookup devices on device | where ^"), ["at", "device", "id", "props", "site name"]);
        assert_eq!(cols("events | join (devices | where ^"), ["device", "site name"]);
        assert_eq!(cols("events | where device in (devices | project ^"), ["device", "site name"]);
        assert_eq!(cols("let d = devices | distinct device;\nd | where ^"), ["device"]);
        assert_eq!(cols("events | parse device with 'device-' n:int * | where ^"), ["at", "device", "id", "n", "props"]);
        assert_eq!(cols("events | mv-expand p = props | count | where ^"), ["Count"]);
        assert_eq!(cols("datatable(a:string, b:long)['x', 1] | where ^"), ["a", "b"]);
        assert_eq!(cols("events | make-series n = count() on at from ago(1d) to now() step 1h by device | where ^"), ["at", "device", "n"]);
        assert_eq!(cols(".create function f() {\n  let a = 1;\n  devices | where ^"), ["device", "site name"]);
        assert_eq!(cols("events | sort by ^"), ["at", "device", "id", "props"]);
    }

    #[test]
    fn aggregations_come_with_summarize() {
        assert!(at("events | summarize dco^").contains(&"dcount".to_string()));
        assert!(!at("events | where dco^").contains(&"dcountif".to_string()));
        let c = catalog();
        let got = complete_kql(&KqlCompletionRequest { text: "devices | where si", cursor: 18, catalog: Some(&c), databases: &[], user_snippets: &[], max_items: 1 });
        assert_eq!((got.items[0].insert.as_str(), got.items[0].detail.as_deref(), got.replace_start), ("['site name']", Some("string"), 16));
    }

    #[test]
    fn half_written_queries_never_panic() {
        let s = "let é = datatable(a:string)['ü', \"\\é\"];\n\né | where a has 'x' | summarize arg_max(a, *), (p, q) = f(1) by b\n| join kind=inner hint.strategy=shuffle (union T, (U | parse x with * 'a' y:int)) on $left.a == $right.b\n| make-series n=count() on at step 1d\n\n.create-merge table T (a:string) <| ```x\n\n``` ~~~";
        let c = catalog();
        for i in 0..=s.len() {
            for t in [s, s.get(..i).unwrap_or(""), s.get(i..).unwrap_or("")] {
                complete_kql(&KqlCompletionRequest { text: t, cursor: i, catalog: Some(&c), databases: &[], user_snippets: &[], max_items: 5 });
                blocks(t);
                block_at(t, i.min(t.len()));
                first_write(t);
            }
        }
    }
}

use base64::Engine;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ColumnSpec {
    pub key: String,
    pub label: String,
    pub explicit_label: bool,
    pub label_key_parts: Vec<String>,
    pub alias: Option<String>,
    pub subformat: Option<String>,
    pub transforms: Vec<Transform>,
    pub align_right: bool,
    pub align_center: bool,
    pub sort_order: Option<i64>,
    pub reverse: bool,
    pub optional: bool,
    pub width: Option<usize>,
    pub wrap: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum SynthItem {
    Literal { name: String, value: String },
    KeyAlias { name: String, key: String },
    ExpandKey(String),
}

#[derive(Debug, Clone)]
pub enum Transform {
    Basename {
        undefined: String,
    },
    Segment {
        index: i32,
        undefined: String,
        invalid_index: bool,
    },
    Scope(Vec<String>),
    YesNo {
        yes: Option<String>,
        no: String,
    },
    List {
        separator: String,
        show: Option<String>,
        undefined: String,
    },
    Len,
    Count,
    Date {
        format: Option<String>,
        tz: Option<String>,
        tz_default: Option<String>,
        unit: f64,
        undefined: String,
        invalid: bool,
    },
    Iso {
        undefined: String,
    },
    Lower,
    Upper,
    Slice {
        start: Option<isize>,
        end: Option<isize>,
        step: Option<isize>,
        single_index: Option<isize>,
        undefined: String,
        invalid: bool,
    },
    Encode {
        encoding: String,
        undefined: String,
    },
    Decode {
        encoding: String,
        undefined: String,
    },
    FirstOf(Vec<String>),
    Format {
        fmt: String,
        args: Vec<String>,
    },
    Extract(Vec<String>),
    Flatten {
        show: String,
        undefined: String,
        separator: String,
    },
    Group(Vec<String>),
    Map(usize),
    Regex {
        pattern: String,
        match_val: Option<String>,
        nomatch_val: String,
        missing_pattern: bool,
    },
    Trailoff {
        limit: Option<isize>,
        undefined: String,
        missing_limit: bool,
        invalid_limit: bool,
    },
    Filter(String),
    Resolution {
        undefined: String,
        transpose: bool,
    },
    Collection {
        undefined: String,
    },
    Synthesize(Vec<Vec<SynthItem>>),
    Color(Vec<String>),
    Always,
    If(String),
    Error(Option<String>),
    Fatal(Option<String>),
    Enum {
        undefined: String,
    },
    Quota,
    Sub {
        pattern: String,
        replacement: String,
        count: isize,
        ignorecase: bool,
        invalid_count: bool,
        missing_args: bool,
    },
    Split {
        sep: String,
        undefined: String,
    },
    Join {
        sep: String,
        undefined: String,
    },
    Sort(Option<String>),
    Size {
        units_in: Option<String>,
        units_out: Option<String>,
        precision: Option<usize>,
        zero: Option<String>,
        min: Option<f64>,
        invalid_arg: bool,
    },
    Duration {
        start: Option<String>,
        end: Option<String>,
        parts: usize,
        precision: usize,
        calendar: bool,
        unit: f64,
        undefined: String,
        invalid: bool,
    },
    Float {
        precision: usize,
        spec: Option<char>,
        undefined: String,
        invalid_err: Option<String>,
    },
    NotNull(String),
    Uri {
        undefined: String,
    },
}

pub(crate) fn is_known_transform_name(name: &str) -> bool {
    let clean = name.trim_start_matches('*');
    matches!(
        clean,
        "firstof"
            | "basename"
            | "collection"
            | "segment"
            | "scope"
            | "yesno"
            | "list"
            | "len"
            | "count"
            | "date"
            | "iso"
            | "lower"
            | "upper"
            | "slice"
            | "encode"
            | "decode"
            | "enum"
            | "error"
            | "fatal"
            | "sub"
            | "split"
            | "join"
            | "sort"
            | "size"
            | "duration"
            | "float"
            | "notnull"
            | "uri"
            | "format"
            | "always"
            | "color"
            | "extract"
            | "flatten"
            | "filter"
            | "group"
            | "if"
            | "map"
            | "regex"
            | "resolution"
            | "synthesize"
            | "trailoff"
    )
}

/// Validate all `fn(...)` transform calls appearing in a key/projection expression.
pub(crate) fn validate_transform_calls_in_expr(expr: &str) -> Result<(), String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    // R25-S3-4: Reject trailing non-transform path segments or trailing subscripts after a transform
    // (e.g. `name.upper().bogus_field` or `synthesize(...).slice(0)[0]`).
    let dot_parts = split_top_level(trimmed, '.');
    let mut seen_transform = false;
    for part in &dot_parts {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        // R26-S3-8: Bare `*` / `**` dot-separated segment (e.g. `properties.*.lower()`) expands
        // upstream to `properties.map(1)..lower()` -> `Non-empty key name expected`.
        if p.chars().all(|c| c == '*') {
            return Err(format!("Non-empty key name expected [{trimmed}]"));
        }
        let has_open_paren = p.contains('(');
        if has_open_paren {
            seen_transform = true;
            if !p.ends_with(')') {
                return Err(format!("Expected ) in projection expression [{trimmed}]"));
            }
        } else if seen_transform {
            return Err(format!("Transform function expected [{trimmed}]"));
        }
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    let mut in_quote: Option<u8> = None;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            in_quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'[' {
            bracket_depth += 1;
            i += 1;
            continue;
        }
        if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if b == b'(' {
            if paren_depth == 0 && bracket_depth == 0 {
                // Scan backwards for identifier immediately preceding `(`
                let mut start = i;
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                {
                    start -= 1;
                }
                let fn_name = &trimmed[start..i];
                if !fn_name.is_empty() && !is_known_transform_name(fn_name) {
                    return Err(format!("Unknown transform function [{fn_name}]"));
                }
                if !fn_name.is_empty()
                    && let Some(close_rel) = find_matching_paren(&trimmed[i + 1..])
                {
                    let raw_inner = trimmed[i + 1..i + 1 + close_rel].trim();
                    validate_builtin_transform_args(fn_name, raw_inner)?;
                    if fn_name == "filter" {
                        let inner = unquote_unescape(raw_inner);
                        crate::filter::validate_filter(&inner)?;
                    } else if fn_name == "format" {
                        // R25-S3-3: Recursively validate projection/transform args inside `format(...)`.
                        let fmt_args = split_top_level(raw_inner, ',');
                        for sub_arg in fmt_args.iter().skip(1) {
                            let sub_expr = unquote(sub_arg.trim());
                            validate_transform_calls_in_expr(sub_expr)?;
                        }
                    }
                }
            }
            paren_depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        i += 1;
    }
    Ok(())
}

/// Validate positional arity and keyword argument names for all builtin gcloud transforms,
/// matching upstream `googlecloudsdk/core/resource/resource_transform.py`.
fn validate_builtin_transform_args(fn_name: &str, raw_inner: &str) -> Result<(), String> {
    let clean = fn_name.trim_start_matches('*');
    let (min_args, max_args, allowed_kwargs, eq_is_pos): (usize, usize, &[&str], bool) = match clean
    {
        "len" | "upper" | "lower" | "count" | "always" | "quota" | "notnull" => (0, 0, &[], false),
        "basename" | "iso" | "uri" | "collection" => (0, 1, &["undefined"], false),
        "segment" => (0, 2, &["index", "undefined"], false),
        "scope" => (0, usize::MAX, &[], false),
        "yesno" => (0, 2, &["yes", "no"], false),
        "list" => (0, 3, &["show", "undefined", "separator"], false),
        "date" => (
            0,
            5,
            &["format", "unit", "undefined", "tz", "tz_default"],
            false,
        ),
        "slice" => (0, 2, &["op", "undefined"], false),
        "encode" | "decode" => (1, 2, &["encoding", "undefined"], false),
        "sub" => (
            2,
            4,
            &["pattern", "replacement", "count", "ignorecase"],
            false,
        ),
        "split" | "join" => (0, 2, &["sep", "undefined"], false),
        "sort" => (0, 1, &["attr"], false),
        "size" => (
            0,
            5,
            &["zero", "precision", "units_in", "units_out", "min"],
            false,
        ),
        "duration" => (
            0,
            7,
            &[
                "start",
                "end",
                "parts",
                "precision",
                "calendar",
                "unit",
                "undefined",
            ],
            false,
        ),
        "float" => (0, 3, &["precision", "spec", "undefined"], false),
        "format" => (1, usize::MAX, &[], true),
        "firstof" | "extract" | "group" | "synthesize" => (0, usize::MAX, &[], true),
        "flatten" => (0, 3, &["show", "undefined", "separator"], false),
        "map" => (0, 1, &["depth"], false),
        "regex" => (1, 3, &["expression", "does_match", "nomatch"], false),
        "trailoff" => (1, 2, &["character_limit", "undefined"], false),
        "filter" => (1, 1, &["expression"], true),
        "resolution" => (0, 2, &["undefined", "transpose"], false),
        "color" => (0, usize::MAX, &[], true),
        "if" => (1, 1, &[], true),
        "error" | "fatal" => (0, 1, &["message"], false),
        "enum" => (1, 3, &["enums", "inverse", "undefined"], false),
        _ => return Ok(()),
    };
    let args: Vec<String> = if raw_inner.is_empty() {
        Vec::new()
    } else {
        split_top_level(raw_inner, ',')
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let mut total_args = 0usize;
    for arg in &args {
        if let Some((lhs, _)) = arg.split_once('=') {
            let kt = lhs.trim();
            if !kt.is_empty()
                && !kt.starts_with('"')
                && !kt.starts_with('\'')
                && kt.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !allowed_kwargs.contains(&kt)
                && !eq_is_pos
            {
                return Err(format!(
                    "TypeError: Transform {clean}() got an unexpected keyword argument '{kt}'"
                ));
            }
        }
        total_args += 1;
    }
    if total_args < min_args {
        return Err(format!(
            "TypeError: Transform {clean}() missing required positional arguments (expected at least {min_args}, got {total_args})"
        ));
    }
    if total_args > max_args {
        return Err(format!(
            "TypeError: Transform {clean}() takes at most {max_args} arguments ({total_args} given)"
        ));
    }
    Ok(())
}

std::thread_local! {
    static ACTIVE_FLAG_SYMBOLS: std::cell::RefCell<Value> =
        std::cell::RefCell::new(Value::Object(serde_json::Map::new()));
    static PENDING_TRANSFORM_ERROR: std::cell::RefCell<Option<(bool, String)>> =
        const { std::cell::RefCell::new(None) };
    static NO_TRANSFORMS_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) struct NoTransformsGuard(bool);

impl Drop for NoTransformsGuard {
    fn drop(&mut self) {
        NO_TRANSFORMS_MODE.with(|c| c.set(self.0));
    }
}

pub(crate) fn enter_no_transforms(no_transforms: bool) -> NoTransformsGuard {
    let prev = NO_TRANSFORMS_MODE.with(|c| {
        let old = c.get();
        c.set(no_transforms);
        old
    });
    NoTransformsGuard(prev)
}

pub fn set_active_flag_symbols(flags: Value) {
    ACTIVE_FLAG_SYMBOLS.with(|cell| {
        *cell.borrow_mut() = flags;
    });
}

pub fn take_transform_error() -> Option<(bool, String)> {
    PENDING_TRANSFORM_ERROR.with(|cell| cell.borrow_mut().take())
}

fn record_transform_error(is_fatal: bool, msg: String) {
    PENDING_TRANSFORM_ERROR.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some((is_fatal, msg));
        }
    });
}

/// Evaluate any `.if(expr)` transform on a column against the active command flag symbols.
pub fn column_enabled_by_if(col: &ColumnSpec) -> bool {
    ACTIVE_FLAG_SYMBOLS.with(|cell| {
        let flags = cell.borrow();
        for t in &col.transforms {
            if let Transform::If(expr) = t {
                let e = expr.trim();
                if e.is_empty() {
                    continue;
                }
                // Upstream `.if(expr)` evaluates against the parsed command flag namespace (`args`),
                // NOT a full-text global search across `--format`'s own value!
                let (neg, inner) =
                    if let Some(rest) = e.strip_prefix("NOT ").or_else(|| e.strip_prefix('-')) {
                        (true, rest.trim())
                    } else {
                        (false, e)
                    };
                let is_bare_key = !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
                let final_ok = if is_bare_key {
                    let norm = inner.replace('-', "_");
                    let matched = lookup_single(&flags, inner)
                        .or_else(|| lookup_single(&flags, &norm))
                        .is_some_and(|v| match v {
                            Value::Null => false,
                            Value::Bool(b) => b,
                            Value::String(s) => !s.is_empty(),
                            Value::Array(a) => !a.is_empty(),
                            Value::Object(m) => !m.is_empty(),
                            Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
                        });
                    if neg { !matched } else { matched }
                } else {
                    crate::filter::matches_filter(&flags, e)
                };
                if !final_ok {
                    return false;
                }
            }
        }
        true
    })
}

std::thread_local! {
    static KEY_ONLY_MODIFIERS: std::cell::RefCell<Vec<ColumnSpec>> = const { std::cell::RefCell::new(Vec::new()) };
    static IN_JSON_PRINTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SEEDED_SNAKE_HEADINGS: std::cell::RefCell<(
        std::collections::HashSet<String>,
        std::collections::HashMap<String, String>,
    )> = std::cell::RefCell::new((
        std::collections::HashSet::new(),
        std::collections::HashMap::new(),
    ));
}

pub(crate) struct SeededHeadingsGuard(
    (
        std::collections::HashSet<String>,
        std::collections::HashMap<String, String>,
    ),
);

pub(crate) fn enter_default_snake_headings(default_format: &str) -> SeededHeadingsGuard {
    let mut seeded_headings = std::collections::HashSet::new();
    let mut seeded_key_labels = std::collections::HashMap::new();
    // Upstream `resource_projection_parser.py:175, 205-241`: default format columns populate both
    // the projection tree's per-key labels (inherited when the same key is re-referenced by
    // key-only modifiers or user columns) and `_snake_headings` (for auto-generated labels only).
    if let Some(open) = default_format.find('(')
        && let Some(close) = default_format.rfind(')')
        && close > open
    {
        let inner = &default_format[open + 1..close];
        for raw in split_top_level(inner, ',') {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let col = parse_single_column(raw);
            if col.explicit_label {
                if !col.key.is_empty() {
                    seeded_key_labels.insert(col.key, col.label);
                }
            } else if !col.key.is_empty() && seeded_key_labels.contains_key(&col.key) {
                continue;
            } else if !col.label_key_parts.is_empty() {
                let lbl = angry_snake_case(&col.label_key_parts, &mut seeded_headings);
                if !col.key.is_empty() {
                    seeded_key_labels.insert(col.key, lbl);
                }
            }
        }
    }
    let prev = SEEDED_SNAKE_HEADINGS.with(|cell| {
        std::mem::replace(
            &mut *cell.borrow_mut(),
            (seeded_headings, seeded_key_labels),
        )
    });
    SeededHeadingsGuard(prev)
}

impl Drop for SeededHeadingsGuard {
    fn drop(&mut self) {
        SEEDED_SNAKE_HEADINGS.with(|cell| {
            *cell.borrow_mut() = std::mem::take(&mut self.0);
        });
    }
}

/// Exact upstream `resource_projection_parser.py:150-178` (`_AngrySnakeCase`).
fn angry_snake_case(
    parts: &[String],
    snake_headings: &mut std::collections::HashSet<String>,
) -> String {
    let mut label = String::new();
    for part in parts.iter().rev() {
        let key_snake = to_angry_snake_segment(part);
        if !label.is_empty() {
            label = format!("{key_snake}_{label}");
        } else {
            label = key_snake;
        }
        if !snake_headings.contains(&label) {
            snake_headings.insert(label.clone());
            break;
        }
    }
    label
}

fn to_angry_snake_segment(s: &str) -> String {
    let clean = s.split('[').next().unwrap_or(s);
    let chars: Vec<char> = clean.chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                out.push('_');
            }
        }
        out.push(ch.to_ascii_uppercase());
    }
    out
}

pub(crate) const PY_BYTES_SENTINEL: &str = "\u{0000}__GCLOUD_PY_BYTES_B64__:";

pub(crate) fn decode_py_bytes_sentinel(s: &str) -> Option<(&str, Vec<u8>)> {
    let b64 = s.strip_prefix(PY_BYTES_SENTINEL)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some((b64, bytes))
}

pub(crate) fn format_py_bytes_repr(bytes: &[u8]) -> String {
    let has_sq = bytes.contains(&b'\'');
    let has_dq = bytes.contains(&b'"');
    let quote = if has_sq && !has_dq { '"' } else { '\'' };
    let mut out = String::with_capacity(bytes.len() + 3);
    out.push('b');
    out.push(quote);
    for &b in bytes {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            _ if b == quote as u8 => {
                out.push('\\');
                out.push(quote);
            }
            0x20..=0x7E => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push(quote);
    out
}

pub(crate) struct KeyOnlyGuard(Vec<ColumnSpec>);

pub(crate) fn enter_key_only_modifiers(key_only: &str) -> KeyOnlyGuard {
    let parsed = if key_only.trim().is_empty() {
        Vec::new()
    } else {
        split_top_level(key_only, ',')
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| parse_single_column(&s))
            .collect()
    };
    let prev = KEY_ONLY_MODIFIERS.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), parsed));
    KeyOnlyGuard(prev)
}

impl Drop for KeyOnlyGuard {
    fn drop(&mut self) {
        KEY_ONLY_MODIFIERS.with(|cell| {
            *cell.borrow_mut() = std::mem::take(&mut self.0);
        });
    }
}

pub(crate) struct JsonPrinterGuard(bool);

pub(crate) fn enter_json_printer(active: bool) -> JsonPrinterGuard {
    let prev = IN_JSON_PRINTER.with(|c| c.replace(active));
    JsonPrinterGuard(prev)
}

impl Drop for JsonPrinterGuard {
    fn drop(&mut self) {
        IN_JSON_PRINTER.with(|c| c.set(self.0));
    }
}

fn inherit_column_attrs(dst: &mut ColumnSpec, src: &ColumnSpec) {
    if !dst.explicit_label && src.explicit_label {
        dst.label = src.label.clone();
        dst.explicit_label = true;
    }
    if !dst.align_right && !dst.align_center {
        dst.align_right = src.align_right;
        dst.align_center = src.align_center;
    }
    if dst.sort_order.is_none() && src.sort_order.is_some() {
        dst.sort_order = src.sort_order;
    }
    if !dst.reverse && src.reverse {
        dst.reverse = true;
    }
    if !dst.optional && src.optional {
        dst.optional = true;
    }
    if dst.width.is_none() && src.width.is_some() {
        dst.width = src.width;
    }
    if dst.wrap.is_none() && src.wrap.is_some() {
        dst.wrap = src.wrap;
    }
    if dst.subformat.is_none() && src.subformat.is_some() {
        dst.subformat = src.subformat.clone();
    }
    if dst.transforms.is_empty() && !src.transforms.is_empty() {
        dst.transforms = src.transforms.clone();
    }
}

/// Parse a projection column list like `projectId:label=PROJECT_ID,name,zone.basename():label=ZONE`
pub fn parse_columns(spec_str: &str) -> Vec<ColumnSpec> {
    let parts = split_top_level(spec_str, ',');
    let mut cols = Vec::new();
    for raw in parts {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        cols.push(parse_single_column(raw));
    }
    // R25-S3-1: Apply active key-only modifiers `:(...)` onto matching projected columns.
    KEY_ONLY_MODIFIERS.with(|cell| {
        let kos = cell.borrow();
        if !kos.is_empty() {
            for col in &mut cols {
                if col.key.is_empty() {
                    continue;
                }
                for ko in kos.iter() {
                    if !ko.key.is_empty()
                        && (ko.key == col.key || col.alias.as_deref() == Some(ko.key.as_str()))
                    {
                        inherit_column_attrs(col, ko);
                    }
                }
            }
        }
    });
    // R25-S3-2: Upstream `resource_projection_parser.py:205-255`: repeated references to the same
    // key inherit transforms & attributes accumulated on that key's projection-tree node.
    let mut key_nodes: std::collections::HashMap<String, ColumnSpec> =
        std::collections::HashMap::new();
    for col in &mut cols {
        if col.key.is_empty() {
            continue;
        }
        if let Some(prev) = key_nodes.get(&col.key) {
            inherit_column_attrs(col, prev);
        }
        key_nodes
            .entry(col.key.clone())
            .and_modify(|node| inherit_column_attrs(node, col))
            .or_insert_with(|| col.clone());
    }
    // Upstream `resource_projection_parser.py:150-178, 205-241`:
    // Seed both `_snake_headings` and existing projection-tree per-key labels from default format.
    // Re-referencing a default key inherits its label without re-running `_AngrySnakeCase`;
    // explicit `:label=` never pollutes `_snake_headings`.
    let (mut snake_headings, mut assigned_by_key) =
        SEEDED_SNAKE_HEADINGS.with(|cell| cell.borrow().clone());
    for col in &mut cols {
        if col.explicit_label {
            continue;
        }
        if !col.key.is_empty()
            && let Some(prev_lbl) = assigned_by_key.get(&col.key)
        {
            col.label = prev_lbl.clone();
            continue;
        }
        if !col.label_key_parts.is_empty() {
            col.label = angry_snake_case(&col.label_key_parts, &mut snake_headings);
            if !col.key.is_empty() {
                assigned_by_key.insert(col.key.clone(), col.label.clone());
            }
        }
    }
    cols
}

fn parse_single_column(raw: &str) -> ColumnSpec {
    let segments = split_top_level(raw, ':');
    let expr = segments.first().map(|s| s.trim()).unwrap_or("");
    let mut label: Option<String> = None;
    let mut alias: Option<String> = None;
    let mut subformat: Option<String> = None;
    let mut align_right = false;
    let mut align_center = false;
    let mut sort_order = None;
    let mut reverse = false;
    let mut optional = false;
    let mut width = None;
    let mut wrap = None;

    for attr in segments.iter().skip(1) {
        let attr = attr.trim();
        if let Some(l) = attr.strip_prefix("label=") {
            label = Some(unquote_unescape(l));
        } else if let Some(a) = attr.strip_prefix("alias=") {
            let unq = unquote_unescape(a);
            let unq = unq.trim();
            if !unq.is_empty() {
                alias = Some(unq.to_string());
            }
        } else if let Some(f) = attr.strip_prefix("format=") {
            let unq = unquote_unescape(f);
            subformat = if unq.is_empty() { None } else { Some(unq) };
        } else if attr == "align=right" {
            align_right = true;
            align_center = false;
        } else if attr == "align=center" {
            align_center = true;
            align_right = false;
        } else if attr == "align=left" {
            align_right = false;
            align_center = false;
        } else if let Some(s) = attr.strip_prefix("sort=") {
            // Upstream `resource_projection_spec.py:352`: `:sort=0` is falsy (unordered) while
            // negative integers like `:sort=-1` sort ahead of positive integers.
            sort_order = s.parse::<i64>().ok().filter(|&n| n != 0);
        } else if attr == "reverse" {
            reverse = true;
        } else if attr == "no-reverse" {
            reverse = false;
        } else if attr == "optional" {
            optional = true;
        } else if attr == "no-optional" {
            optional = false;
        } else if let Some(w) = attr.strip_prefix("width=") {
            width = unquote(w).parse::<usize>().ok().filter(|&n| n > 0);
        } else if attr == "wrap" {
            wrap = Some(10); // Upstream default minimum wrap width = 10
        } else if attr == "no-wrap" {
            wrap = None;
        } else if let Some(w) = attr.strip_prefix("wrap=") {
            // Upstream `table_printer.py:509`: `if col.attribute.wrap:` treats `:wrap=0` as disabled.
            wrap = unquote(w).parse::<usize>().ok().filter(|&n| n > 0);
        }
    }
    let explicit_label = label.is_some();

    // Handle top-level synthesize((name:lit, k=v, expand), ...)
    if let Some(after_open) = expr.strip_prefix("synthesize(")
        && let Some(close_rel) = find_matching_paren(after_open)
    {
        let inner = &after_open[..close_rel];
        let trailing = &after_open[close_rel + 1..];
        let schemas = parse_synthesize_schemas(inner);
        let mut transforms = vec![Transform::Synthesize(schemas)];
        if let Some(rest_chain) = trailing.strip_prefix('.') {
            let (_, extra_transforms) = parse_key_and_transforms(rest_chain);
            transforms.extend(extra_transforms);
        }
        return ColumnSpec {
            key: String::new(),
            label: label.unwrap_or_else(|| "SYNTHESIZE".into()),
            explicit_label,
            label_key_parts: vec!["synthesize".into()],
            alias,
            subformat,
            transforms,
            align_right,
            align_center,
            sort_order,
            reverse,
            optional,
            width,
            wrap,
        };
    }

    // Handle top-level format("{0}:{1}", key1, key2)
    if let Some(after_open) = expr.strip_prefix("format(")
        && let Some(close_rel) = find_matching_paren(after_open)
    {
        let inner = &after_open[..close_rel];
        let trailing = &after_open[close_rel + 1..];
        let parts = split_top_level(inner, ',');
        let fmt = parts
            .first()
            .map(|s| unquote_unescape(s.trim()))
            .unwrap_or_default();
        let args: Vec<String> = parts
            .iter()
            .skip(1)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut label_key_parts = vec!["format".to_string(), fmt.clone()];
        for a in &args {
            label_key_parts.push(unquote_unescape(a).trim().to_string());
        }
        let default_label = label_key_parts
            .last()
            .map(|s| to_angry_snake_segment(s))
            .unwrap_or_else(|| "FORMAT".into());
        let mut transforms = vec![Transform::Format { fmt, args }];
        if let Some(rest_chain) = trailing.strip_prefix('.') {
            let (_, extra_transforms) = parse_key_and_transforms(rest_chain);
            transforms.extend(extra_transforms);
        }
        return ColumnSpec {
            key: String::new(),
            label: label.unwrap_or(default_label),
            explicit_label,
            label_key_parts,
            alias,
            subformat,
            transforms,
            align_right,
            align_center,
            sort_order,
            reverse,
            optional,
            width,
            wrap,
        };
    }

    // Handle firstof(a, b) and chained transforms like firstof(a, b).upper().basename()
    if let Some(after_open) = expr.strip_prefix("firstof(")
        && let Some(close_rel) = find_matching_paren(after_open)
    {
        let inner = &after_open[..close_rel];
        let trailing = &after_open[close_rel + 1..];
        let keys: Vec<String> = split_top_level(inner, ',')
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut label_key_parts = vec!["firstof".to_string()];
        for k in &keys {
            label_key_parts.push(unquote_unescape(k).trim().to_string());
        }
        let default_label = label_key_parts
            .last()
            .map(|s| to_angry_snake_segment(s))
            .unwrap_or_else(|| "FIRSTOF".into());
        let mut transforms = vec![Transform::FirstOf(keys.clone())];
        if let Some(rest_chain) = trailing.strip_prefix('.') {
            let (_, extra_transforms) = parse_key_and_transforms(rest_chain);
            transforms.extend(extra_transforms);
        }
        return ColumnSpec {
            key: String::new(),
            label: label.unwrap_or(default_label),
            explicit_label,
            label_key_parts,
            alias,
            subformat,
            transforms,
            align_right,
            align_center,
            sort_order,
            reverse,
            optional,
            width,
            wrap,
        };
    }

    // Split key path from trailing transforms like `.basename()`, `.yesno(yes='*', no='')`
    let (key, transforms) = parse_key_and_transforms(expr);
    let label_key_parts: Vec<String> = if key.is_empty()
        && let Some(first_tr) = transforms.first()
    {
        if let Transform::Extract(keys) = first_tr
            && !keys.is_empty()
        {
            let mut v = vec!["extract".to_string()];
            for k in keys {
                v.push(unquote_unescape(k).trim().to_string());
            }
            v
        } else {
            let raw_fn = expr
                .split('(')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('*');
            if !raw_fn.is_empty() {
                vec![raw_fn.to_string()]
            } else {
                Vec::new()
            }
        }
    } else if !key.is_empty() {
        split_path_segments(&key)
            .into_iter()
            .map(|s| s.trim_end_matches("[]").to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    let final_label = label.unwrap_or_else(|| {
        label_key_parts
            .last()
            .map(|s| to_angry_snake_segment(s))
            .unwrap_or_else(|| key_to_header(&key))
    });

    ColumnSpec {
        key,
        label: final_label,
        explicit_label,
        label_key_parts,
        alias,
        subformat,
        transforms,
        align_right,
        align_center,
        sort_order,
        reverse,
        optional,
        width,
        wrap,
    }
}

fn parse_key_and_transforms(expr: &str) -> (String, Vec<Transform>) {
    let mut key_parts = Vec::new();
    let mut transforms = Vec::new();
    let dot_parts = split_top_level(expr, '.');
    let mut in_transforms = false;

    for part in dot_parts {
        let p = part.trim();
        if p.contains('(') && p.ends_with(')') {
            in_transforms = true;
            // Support `*foo()` / `**foo()` leading-star shorthand for `.map(depth).foo()`
            let stars = p.bytes().take_while(|&b| b == b'*').count();
            let rest = &p[stars..];
            if stars > 0 {
                transforms.push(Transform::Map(stars));
            }
            if let Some(t) = parse_transform(rest) {
                transforms.push(t);
            }
        } else if !in_transforms {
            key_parts.push(p.to_string());
        }
    }
    (key_parts.join("."), transforms)
}

fn parse_synthesize_schemas(args_str: &str) -> Vec<Vec<SynthItem>> {
    let mut schemas = Vec::new();
    for raw_tuple in split_top_level(args_str, ',') {
        let t = raw_tuple.trim();
        let inner = t
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(t);
        let mut items = Vec::new();
        for item_raw in split_top_level(inner, ',') {
            let s = item_raw.trim();
            if s.is_empty() {
                continue;
            }
            let colon_pos = split_top_level(s, ':');
            let eq_pos = split_top_level(s, '=');
            if colon_pos.len() >= 2 && (eq_pos.len() < 2 || colon_pos[0].len() < eq_pos[0].len()) {
                let name = unquote(colon_pos[0].trim()).to_string();
                let val = unquote(colon_pos[1..].join(":").trim()).to_string();
                items.push(SynthItem::Literal { name, value: val });
            } else if eq_pos.len() >= 2 {
                let name = unquote(eq_pos[0].trim()).to_string();
                let key = unquote(eq_pos[1..].join("=").trim()).to_string();
                items.push(SynthItem::KeyAlias { name, key });
            } else {
                items.push(SynthItem::ExpandKey(unquote(s).to_string()));
            }
        }
        if !items.is_empty() {
            schemas.push(items);
        }
    }
    schemas
}

/// Upstream `resource_transform.GetBooleanArgValue`: only `""`, `"false"` (case-insensitive),
/// and numeric `0` (`0`, `0.0`, etc.) evaluate to `false`; all other values (including `"no"`)
/// evaluate to `true`.
fn parse_py_bool_arg(raw: &str) -> bool {
    let uq = unquote_unescape(raw);
    let t = uq.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("false") {
        return false;
    }
    if let Ok(f) = t.parse::<f64>() {
        return f != 0.0;
    }
    true
}

fn parse_transform(s: &str) -> Option<Transform> {
    let open = s.find('(')?;
    let name = &s[..open];
    let args_str = &s[open + 1..s.len() - 1];
    match name {
        "basename" => {
            let mut undefined = String::new();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.is_empty() && !kv.contains('=') && undefined.is_empty() {
                    undefined = unquote_unescape(kv);
                }
            }
            Some(Transform::Basename { undefined })
        }
        "segment" => {
            let mut index = -1i32;
            let mut undefined = String::new();
            let mut invalid_index = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("index=") {
                    match unquote_unescape(v).trim().parse::<i32>() {
                        Ok(n) => index = n,
                        Err(_) => invalid_index = true,
                    }
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    if pos_idx == 0 {
                        match unquote_unescape(kv).trim().parse::<i32>() {
                            Ok(n) => index = n,
                            Err(_) => invalid_index = true,
                        }
                    } else if pos_idx == 1 {
                        undefined = unquote_unescape(kv);
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Segment {
                index,
                undefined,
                invalid_index,
            })
        }
        "scope" => {
            let mut scopes: Vec<String> = split_top_level(args_str, ',')
                .into_iter()
                .map(|a| unquote_unescape(a.trim()))
                .filter(|s| !s.is_empty())
                .collect();
            if scopes.is_empty() {
                scopes = vec!["regions".to_string(), "zones".to_string()];
            }
            Some(Transform::Scope(scopes))
        }
        "firstof" => {
            let keys: Vec<String> = split_top_level(args_str, ',')
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            Some(Transform::FirstOf(keys))
        }
        "yesno" => {
            let mut yes: Option<String> = None;
            let mut no = "No".to_string();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("yes=") {
                    yes = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("no=") {
                    no = unquote_unescape(v);
                } else if pos_idx == 0 {
                    yes = Some(unquote_unescape(kv));
                    pos_idx += 1;
                } else if pos_idx == 1 {
                    no = unquote_unescape(kv);
                    pos_idx += 1;
                }
            }
            Some(Transform::YesNo { yes, no })
        }
        "list" => {
            let mut separator = ",".to_string();
            let mut show = None;
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("separator=") {
                    separator = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("show=") {
                    show = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => show = Some(unquote_unescape(kv)),
                        1 => undefined = unquote_unescape(kv),
                        2 => separator = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::List {
                separator,
                show,
                undefined,
            })
        }
        "len" => Some(Transform::Len),
        "count" => Some(Transform::Count),
        "date" => {
            let mut format = None;
            let mut tz = None;
            let mut tz_default = None;
            let mut unit = 1.0f64;
            let mut undefined = String::new();
            let mut invalid = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("format=") {
                    format = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("tz=") {
                    tz = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("tz_default=") {
                    tz_default = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("unit=") {
                    match unquote_unescape(v).trim().parse::<f64>() {
                        Ok(u) if u.is_finite() => unit = u,
                        _ => invalid = true,
                    }
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 if format.is_none() => format = Some(unquote_unescape(kv)),
                        1 => match unquote_unescape(kv).trim().parse::<f64>() {
                            Ok(u) if u.is_finite() => unit = u,
                            _ => invalid = true,
                        },
                        2 => undefined = unquote_unescape(kv),
                        3 => tz = Some(unquote_unescape(kv)),
                        4 => tz_default = Some(unquote_unescape(kv)),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Date {
                format,
                tz,
                tz_default,
                unit,
                undefined,
                invalid,
            })
        }
        "iso" => {
            let mut undefined = "T".to_string();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    undefined = unquote_unescape(kv);
                }
            }
            Some(Transform::Iso { undefined })
        }
        "lower" => Some(Transform::Lower),
        "upper" => Some(Transform::Upper),
        "slice" => {
            let mut slice_arg = String::new();
            let mut saw_slice_arg = false;
            let mut undefined = String::new();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("op=") {
                    slice_arg = unquote_unescape(v);
                    saw_slice_arg = true;
                } else if !saw_slice_arg {
                    slice_arg = unquote_unescape(kv);
                    saw_slice_arg = true;
                } else {
                    undefined = unquote_unescape(kv);
                }
            }
            if !slice_arg.contains(':') {
                let trimmed_arg = slice_arg.trim();
                let idx = trimmed_arg.parse::<isize>().ok();
                let invalid = if saw_slice_arg {
                    idx.is_none()
                } else {
                    !trimmed_arg.is_empty() && idx.is_none()
                };
                Some(Transform::Slice {
                    start: None,
                    end: None,
                    step: None,
                    single_index: idx,
                    undefined,
                    invalid,
                })
            } else {
                let parts: Vec<&str> = slice_arg.split(':').collect();
                let parse_opt = |s: &str| -> (Option<isize>, bool) {
                    let t = s.trim();
                    if t.is_empty() {
                        (None, false)
                    } else if let Ok(v) = t.parse::<isize>() {
                        (Some(v), false)
                    } else {
                        (None, true)
                    }
                };
                if parts.len() > 3 {
                    Some(Transform::Slice {
                        start: None,
                        end: None,
                        step: None,
                        single_index: None,
                        undefined,
                        invalid: true,
                    })
                } else {
                    let (start, inv1) = parse_opt(parts[0]);
                    let (end, inv2) = parts.get(1).map(|p| parse_opt(p)).unwrap_or((None, false));
                    let (step, inv3) = parts.get(2).map(|p| parse_opt(p)).unwrap_or((None, false));
                    Some(Transform::Slice {
                        start,
                        end,
                        step,
                        single_index: None,
                        undefined,
                        invalid: inv1 || inv2 || inv3,
                    })
                }
            }
        }
        "encode" | "decode" => {
            let mut encoding = String::new();
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("encoding=") {
                    encoding = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => encoding = unquote_unescape(kv),
                        1 => undefined = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            if name == "encode" {
                Some(Transform::Encode {
                    encoding,
                    undefined,
                })
            } else {
                Some(Transform::Decode {
                    encoding,
                    undefined,
                })
            }
        }
        "quota" => Some(Transform::Quota),
        "sub" => {
            let mut pattern = String::new();
            let mut replacement = String::new();
            let mut saw_pattern = false;
            let mut saw_replacement = false;
            let mut count = 0isize;
            let mut ignorecase = true;
            let mut invalid_count = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("pattern=") {
                    pattern = unquote_unescape(v);
                    saw_pattern = true;
                } else if let Some(v) = kv.strip_prefix("replacement=") {
                    replacement = unquote_unescape(v);
                    saw_replacement = true;
                } else if let Some(v) = kv.strip_prefix("count=") {
                    let uq = unquote_unescape(v);
                    if !uq.is_empty() {
                        match uq.trim().parse::<isize>() {
                            Ok(n) => count = n,
                            Err(_) => invalid_count = true,
                        }
                    }
                } else if let Some(v) = kv.strip_prefix("ignorecase=") {
                    ignorecase = parse_py_bool_arg(v);
                } else {
                    match pos_idx {
                        0 => {
                            pattern = unquote_unescape(kv);
                            saw_pattern = true;
                        }
                        1 => {
                            replacement = unquote_unescape(kv);
                            saw_replacement = true;
                        }
                        2 => {
                            let uq = unquote_unescape(kv);
                            if !uq.is_empty() {
                                match uq.trim().parse::<isize>() {
                                    Ok(n) => count = n,
                                    Err(_) => invalid_count = true,
                                }
                            }
                        }
                        3 => ignorecase = parse_py_bool_arg(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Sub {
                pattern,
                replacement,
                count,
                ignorecase,
                invalid_count,
                missing_args: !saw_pattern || !saw_replacement,
            })
        }
        "split" => {
            let mut sep = "/".to_string();
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("sep=") {
                    sep = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else {
                    match pos_idx {
                        0 => sep = unquote_unescape(kv),
                        1 => undefined = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Split { sep, undefined })
        }
        "join" => {
            let mut sep = "/".to_string();
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("sep=") {
                    sep = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else {
                    match pos_idx {
                        0 => sep = unquote_unescape(kv),
                        1 => undefined = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Join { sep, undefined })
        }
        "sort" => {
            let attr = args_str.trim();
            let raw_attr = attr.strip_prefix("attr=").unwrap_or(attr).trim();
            let parsed = if raw_attr.is_empty() {
                None
            } else {
                Some(unquote(raw_attr).to_string())
            };
            Some(Transform::Sort(parsed))
        }
        "size" => {
            let mut units_in = None;
            let mut units_out = None;
            let mut precision = None;
            let mut zero = None;
            // Upstream `TransformSize(r, zero='0', precision=1, units_in=None, units_out=None, min=0)`
            let mut min = Some(0.0f64);
            let mut invalid_arg = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("units_in=") {
                    units_in = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("units_out=") {
                    units_out = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("precision=") {
                    match unquote_unescape(v).trim().parse::<usize>() {
                        Ok(p) => precision = Some(p.min(20)),
                        Err(_) => invalid_arg = true,
                    }
                } else if let Some(v) = kv.strip_prefix("zero=") {
                    zero = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("min=") {
                    match unquote_unescape(v).trim().parse::<f64>() {
                        Ok(x) if x.is_finite() => min = Some(x),
                        _ => invalid_arg = true,
                    }
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => zero = Some(unquote_unescape(kv)),
                        1 => match unquote_unescape(kv).trim().parse::<usize>() {
                            Ok(p) => precision = Some(p.min(20)),
                            Err(_) => invalid_arg = true,
                        },
                        2 => units_in = Some(unquote_unescape(kv)),
                        3 => units_out = Some(unquote_unescape(kv)),
                        4 => match unquote_unescape(kv).trim().parse::<f64>() {
                            Ok(x) if x.is_finite() => min = Some(x),
                            _ => invalid_arg = true,
                        },
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Size {
                units_in,
                units_out,
                precision,
                zero,
                min,
                invalid_arg,
            })
        }
        "duration" => {
            let mut start: Option<String> = None;
            let mut end: Option<String> = None;
            let mut parts = 3usize;
            let mut precision = 3usize;
            let mut calendar = true;
            let mut unit = 1.0f64;
            let mut undefined = String::new();
            let mut invalid = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("start=") {
                    let s = unquote_unescape(v);
                    if !s.is_empty() {
                        start = Some(s);
                    }
                } else if let Some(v) = kv.strip_prefix("end=") {
                    let s = unquote_unescape(v);
                    if !s.is_empty() {
                        end = Some(s);
                    }
                } else if let Some(v) = kv.strip_prefix("parts=") {
                    if let Ok(p) = unquote_unescape(v).trim().parse::<usize>() {
                        parts = p;
                    } else {
                        invalid = true;
                    }
                } else if let Some(v) = kv.strip_prefix("precision=") {
                    if let Ok(p) = unquote_unescape(v).trim().parse::<usize>() {
                        precision = p.min(9);
                    } else {
                        invalid = true;
                    }
                } else if let Some(v) = kv.strip_prefix("calendar=") {
                    calendar = parse_py_bool_arg(v);
                } else if let Some(v) = kv.strip_prefix("unit=") {
                    match unquote_unescape(v).trim().parse::<f64>() {
                        Ok(u) if u.is_finite() => unit = u,
                        _ => invalid = true,
                    }
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    // Match upstream `TransformDuration(r, start='', end='', parts=3, precision=3, calendar=True, unit=1, undefined='')`
                    match pos_idx {
                        0 => {
                            let s = unquote_unescape(kv);
                            if !s.is_empty() {
                                start = Some(s);
                            }
                        }
                        1 => {
                            let s = unquote_unescape(kv);
                            if !s.is_empty() {
                                end = Some(s);
                            }
                        }
                        2 => {
                            if let Ok(p) = unquote_unescape(kv).trim().parse::<usize>() {
                                parts = p;
                            } else {
                                invalid = true;
                            }
                        }
                        3 => {
                            if let Ok(p) = unquote_unescape(kv).trim().parse::<usize>() {
                                precision = p.min(9);
                            } else {
                                invalid = true;
                            }
                        }
                        4 => calendar = parse_py_bool_arg(kv),
                        5 => match unquote_unescape(kv).trim().parse::<f64>() {
                            Ok(u) if u.is_finite() => unit = u,
                            _ => invalid = true,
                        },
                        6 => undefined = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Duration {
                start,
                end,
                parts,
                precision,
                calendar,
                unit,
                undefined,
                invalid,
            })
        }
        "float" => {
            let mut precision = 6usize;
            let mut spec: Option<char> = None;
            let mut undefined = String::new();
            let mut invalid_err: Option<String> = None;
            let mut pos_idx = 0usize;
            let parse_spec = |raw: &str, err_slot: &mut Option<String>| -> Option<char> {
                let s = unquote_unescape(raw);
                let mut cs = s.chars();
                match (cs.next(), cs.next()) {
                    (Some(c), None) if matches!(c, 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') => {
                        Some(c)
                    }
                    _ => {
                        *err_slot = Some(format!(
                            "Unknown format code '{s}' for object of type 'float'"
                        ));
                        None
                    }
                }
            };
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("precision=") {
                    match unquote_unescape(v).trim().parse::<usize>() {
                        Ok(p) => precision = p.min(20),
                        Err(_) => {
                            invalid_err =
                                Some(format!("Invalid float precision [{}]", unquote_unescape(v)));
                        }
                    }
                } else if let Some(v) = kv.strip_prefix("spec=") {
                    spec = parse_spec(v, &mut invalid_err);
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    if pos_idx == 0 {
                        match unquote_unescape(kv).trim().parse::<usize>() {
                            Ok(p) => precision = p.min(20),
                            Err(_) => {
                                invalid_err = Some(format!(
                                    "Invalid float precision [{}]",
                                    unquote_unescape(kv)
                                ));
                            }
                        }
                    } else if pos_idx == 1 {
                        spec = parse_spec(kv, &mut invalid_err);
                    } else if pos_idx == 2 {
                        undefined = unquote_unescape(kv);
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Float {
                precision,
                spec,
                undefined,
                invalid_err,
            })
        }
        "notnull" => Some(Transform::NotNull(unquote_unescape(args_str.trim()))),
        "uri" => {
            let mut undefined = ".".to_string();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    undefined = unquote_unescape(kv);
                }
            }
            Some(Transform::Uri { undefined })
        }
        "extract" => {
            let keys: Vec<String> = split_top_level(args_str, ',')
                .into_iter()
                .map(|s| unquote_unescape(s.trim()))
                .filter(|s| !s.is_empty())
                .collect();
            Some(Transform::Extract(keys))
        }
        "flatten" => {
            let mut show = String::new();
            let mut undefined = String::new();
            let mut separator = ",".to_string();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("show=") {
                    show = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("separator=") {
                    separator = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => show = unquote_unescape(kv),
                        1 => undefined = unquote_unescape(kv),
                        2 => separator = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Flatten {
                show,
                undefined,
                separator,
            })
        }
        "format" => {
            let parts = split_top_level(args_str, ',');
            let fmt = parts
                .first()
                .map(|s| unquote_unescape(s.trim()))
                .unwrap_or_default();
            let args: Vec<String> = parts
                .iter()
                .skip(1)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            Some(Transform::Format { fmt, args })
        }
        "group" => {
            let keys: Vec<String> = split_top_level(args_str, ',')
                .into_iter()
                .map(|s| unquote(s.trim()).to_string())
                .filter(|s| !s.is_empty())
                .collect();
            Some(Transform::Group(keys))
        }
        "map" => {
            let depth = args_str
                .trim()
                .strip_prefix("depth=")
                .unwrap_or(args_str.trim());
            let d = if depth.is_empty() {
                1usize
            } else {
                unquote(depth).parse::<usize>().unwrap_or(1).max(1)
            };
            Some(Transform::Map(d))
        }
        "regex" => {
            let mut pattern = String::new();
            let mut saw_pattern = false;
            let mut match_val: Option<String> = None;
            let mut nomatch_val = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("expression=") {
                    pattern = unquote_unescape(v);
                    saw_pattern = true;
                } else if let Some(v) = kv.strip_prefix("does_match=") {
                    match_val = Some(unquote_unescape(v));
                } else if let Some(v) = kv.strip_prefix("nomatch=") {
                    nomatch_val = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => {
                            pattern = unquote_unescape(kv);
                            saw_pattern = true;
                        }
                        1 => match_val = Some(unquote_unescape(kv)),
                        2 => nomatch_val = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Regex {
                pattern,
                match_val,
                nomatch_val,
                missing_pattern: !saw_pattern,
            })
        }
        "trailoff" => {
            let mut limit: Option<isize> = None;
            let mut saw_limit = false;
            let mut invalid_limit = false;
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("character_limit=") {
                    saw_limit = true;
                    match unquote_unescape(v).trim().parse::<isize>() {
                        Ok(n) => limit = Some(n),
                        Err(_) => invalid_limit = true,
                    }
                } else if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => {
                            saw_limit = true;
                            match unquote_unescape(kv).trim().parse::<isize>() {
                                Ok(n) => limit = Some(n),
                                Err(_) => invalid_limit = true,
                            }
                        }
                        1 => undefined = unquote_unescape(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Trailoff {
                limit,
                undefined,
                missing_limit: !saw_limit,
                invalid_limit,
            })
        }
        "filter" => Some(Transform::Filter(unquote_unescape(args_str.trim()))),
        "resolution" => {
            let mut undefined = String::new();
            let mut transpose = false;
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if let Some(v) = kv.strip_prefix("transpose=") {
                    transpose = parse_py_bool_arg(v);
                } else if !kv.contains('=') {
                    match pos_idx {
                        0 => undefined = unquote_unescape(kv),
                        1 => transpose = parse_py_bool_arg(kv),
                        _ => {}
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Resolution {
                undefined,
                transpose,
            })
        }
        "collection" => {
            let mut undefined = String::new();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.is_empty() && !kv.contains('=') {
                    undefined = unquote_unescape(kv);
                }
            }
            Some(Transform::Collection { undefined })
        }
        "synthesize" => Some(Transform::Synthesize(parse_synthesize_schemas(args_str))),
        "color" => {
            let mut patterns = Vec::new();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if kv.is_empty() {
                    continue;
                }
                let pat = kv
                    .strip_prefix("red=")
                    .or_else(|| kv.strip_prefix("yellow="))
                    .or_else(|| kv.strip_prefix("green="))
                    .or_else(|| kv.strip_prefix("blue="))
                    .unwrap_or(kv);
                let uq = unquote_unescape(pat);
                if !uq.is_empty() {
                    patterns.push(uq);
                }
            }
            Some(Transform::Color(patterns))
        }
        "always" => Some(Transform::Always),
        "if" => Some(Transform::If(unquote_unescape(args_str.trim()))),
        "error" => {
            let mut msg: Option<String> = None;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("message=") {
                    msg = Some(unquote_unescape(v));
                } else if !kv.is_empty() && msg.is_none() && !kv.contains('=') {
                    msg = Some(unquote_unescape(kv));
                }
            }
            Some(Transform::Error(msg))
        }
        "fatal" => {
            let mut msg: Option<String> = None;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("message=") {
                    msg = Some(unquote_unescape(v));
                } else if !kv.is_empty() && msg.is_none() && !kv.contains('=') {
                    msg = Some(unquote_unescape(kv));
                }
            }
            Some(Transform::Fatal(msg))
        }
        "enum" => {
            let mut undefined = String::new();
            let mut pos_idx = 0usize;
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("undefined=") {
                    undefined = unquote_unescape(v);
                } else if !kv.is_empty() && !kv.contains('=') {
                    // Upstream `TransformEnum(r, translations, inverse=False, undefined='')`
                    if pos_idx == 2 {
                        undefined = unquote_unescape(kv);
                    }
                    pos_idx += 1;
                }
            }
            Some(Transform::Enum { undefined })
        }
        _ => None,
    }
}

const MAX_PROJECTION_DEPTH: usize = 64;

pub fn eval_column_value(res: &Value, col: &ColumnSpec) -> Value {
    eval_column_value_depth(res, col, 0)
}

fn eval_column_value_depth(res: &Value, col: &ColumnSpec, depth: usize) -> Value {
    if depth >= MAX_PROJECTION_DEPTH {
        return Value::Null;
    }
    if NO_TRANSFORMS_MODE.with(|c| c.get()) {
        if col.key.is_empty() {
            return Value::Null;
        }
        return lookup_single(res, &col.key).unwrap_or(Value::Null);
    }
    if col.key.is_empty()
        && let Some(Transform::Synthesize(schemas)) = col.transforms.first()
    {
        let mut rendered = apply_synthesize_transform(res, schemas);
        let mut map_depth = 0usize;
        for t in col.transforms.iter().skip(1) {
            if let Transform::Map(d) = t {
                map_depth += *d;
                continue;
            }
            rendered = apply_transform_maybe_mapped(rendered, t, depth, map_depth);
            map_depth = 0;
        }
        return rendered;
    }
    if col.key.is_empty()
        && let Some(Transform::Format { fmt, args }) = col.transforms.first()
    {
        let mut rendered = apply_format_transform(res, fmt, args, depth);
        let mut map_depth = 0usize;
        for t in col.transforms.iter().skip(1) {
            if let Transform::Map(d) = t {
                map_depth += *d;
                continue;
            }
            rendered = apply_transform_maybe_mapped(rendered, t, depth, map_depth);
            map_depth = 0;
        }
        return rendered;
    }
    if col.key.is_empty()
        && let Some(Transform::FirstOf(keys)) = col.transforms.first()
    {
        // R25-S3-3: Upstream `TransformFirstOf` uses plain `GetKeyValue(r, key)` and never evaluates transforms.
        let mut chosen = Value::String(String::new());
        for k in keys {
            let key_expr = unquote(k.trim());
            if let Some(v) = lookup_single(res, key_expr)
                && !v.is_null()
            {
                chosen = v;
                break;
            }
        }
        let mut map_depth = 0usize;
        for t in col.transforms.iter().skip(1) {
            if let Transform::Map(d) = t {
                map_depth += *d;
                continue;
            }
            chosen = apply_transform_maybe_mapped(chosen, t, depth, map_depth);
            map_depth = 0;
        }
        return chosen;
    }

    let mut cur = lookup_single(res, &col.key).unwrap_or(Value::Null);
    let mut map_depth = 0usize;
    for t in &col.transforms {
        if let Transform::Map(d) = t {
            map_depth += *d;
            continue;
        }
        cur = apply_transform_maybe_mapped(cur, t, depth, map_depth);
        map_depth = 0;
    }
    cur
}

fn apply_transform_maybe_mapped(
    val: Value,
    t: &Transform,
    depth: usize,
    map_depth: usize,
) -> Value {
    if map_depth > 0 {
        // Upstream `resource_lex.py:209-227` (`_Transform.Evaluate`):
        // Flatten `map_depth - 1` iterable levels via `nested.extend(item)` (flattening lists,
        // string characters, and dict keys; stopping on non-iterables), then map `t` once.
        match val {
            Value::Array(mut items) => {
                for _ in 1..map_depth {
                    let mut nested = Vec::new();
                    let mut ok = true;
                    for item in &items {
                        match item {
                            Value::Array(sub) => nested.extend(sub.iter().cloned()),
                            Value::String(s) => {
                                for ch in s.chars() {
                                    nested.push(Value::String(ch.to_string()));
                                }
                            }
                            Value::Object(map) => {
                                for k in map.keys() {
                                    nested.push(Value::String(k.clone()));
                                }
                            }
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok {
                        items = nested;
                    } else {
                        break;
                    }
                }
                Value::Array(
                    items
                        .into_iter()
                        .map(|el| apply_transform(el, t, depth))
                        .collect(),
                )
            }
            // Upstream `TransformMap` ONLY maps over lists (never dicts or scalars!),
            // and skips invoking the mapped transform on falsy non-list values.
            other if is_python_falsy_val(&other) => other,
            other => apply_transform(other, t, depth),
        }
    } else {
        apply_transform(val, t, depth)
    }
}

fn is_python_falsy_val(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Number(n) => n.as_f64().is_none_or(|x| x == 0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
    }
}

fn format_py_value_with_spec(val: &Value, fmt_spec: &str) -> String {
    let raw_str = crate::py_str_value(val);
    if fmt_spec.is_empty() {
        return raw_str;
    }
    // Parse Python format spec: [[fill]align][sign][#][0][width][,][.precision][type]
    let chars: Vec<char> = fmt_spec.chars().collect();
    let mut pos = 0usize;
    let mut fill = ' ';
    let mut align: Option<char> = None;
    if chars.len() >= 2 && matches!(chars[1], '<' | '>' | '^' | '=') {
        fill = chars[0];
        align = Some(chars[1]);
        pos = 2;
    } else if !chars.is_empty() && matches!(chars[0], '<' | '>' | '^' | '=') {
        align = Some(chars[0]);
        pos = 1;
    }
    let mut sign_explicit = false;
    let mut sign_plus = false;
    let mut sign_space = false;
    if pos < chars.len() && matches!(chars[pos], '+' | '-' | ' ') {
        sign_explicit = true;
        sign_plus = chars[pos] == '+';
        sign_space = chars[pos] == ' ';
        pos += 1;
    }
    let mut alt_form = false;
    if pos < chars.len() && chars[pos] == '#' {
        alt_form = true;
        pos += 1;
    }
    let mut zero_pad = false;
    if pos < chars.len() && chars[pos] == '0' {
        zero_pad = true;
        if align.is_none() {
            fill = '0';
        }
        pos += 1;
    }
    let w_start = pos;
    while pos < chars.len() && chars[pos].is_ascii_digit() {
        pos += 1;
    }
    let width: usize = if pos > w_start {
        chars[w_start..pos]
            .iter()
            .collect::<String>()
            .parse()
            .unwrap_or(0)
            .min(1024)
    } else {
        0
    };
    let mut grouping_char: Option<char> = None;
    if pos < chars.len() && matches!(chars[pos], ',' | '_') {
        grouping_char = Some(chars[pos]);
        pos += 1;
    }
    let mut precision: Option<usize> = None;
    if pos < chars.len() && chars[pos] == '.' {
        pos += 1;
        let p_start = pos;
        while pos < chars.len() && chars[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == p_start {
            record_transform_error(false, "Format specifier missing precision".to_string());
            return raw_str;
        }
        precision = chars[p_start..pos]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
            .map(|p: usize| p.min(20));
    }
    let ty = chars.get(pos).copied();
    if ty.is_some() && pos + 1 < chars.len() {
        record_transform_error(false, format!("Invalid format specifier '{fmt_spec}'"));
        return raw_str;
    }

    let as_f64 = match val {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    let as_i64 = match val {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    };
    let py_type_name = match val {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "int"
            } else {
                "float"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    };

    let apply_float_grouping = |s: String, gch: Option<char>| -> String {
        let Some(gc) = gch else {
            return s;
        };
        if let Some((int_part, frac_part)) = s.split_once('.') {
            format!("{}.{frac_part}", format_digits_with_sep(int_part, gc, 3))
        } else {
            format_digits_with_sep(&s, gc, 3)
        }
    };
    let sign_prefix = |neg: bool| -> &'static str {
        if neg {
            "-"
        } else if sign_plus {
            "+"
        } else if sign_space {
            " "
        } else {
            ""
        }
    };

    let mut is_numeric_rendered = false;
    let mut rendered = match ty {
        Some('d') => {
            if precision.is_some() {
                record_transform_error(
                    false,
                    "Precision not allowed in integer format specifier".to_string(),
                );
                return raw_str;
            }
            if let Some(n) = as_i64 {
                is_numeric_rendered = true;
                let pfx = sign_prefix(n < 0);
                let digits = n.unsigned_abs().to_string();
                if let Some(gc) = grouping_char {
                    format_int_with_grouping_and_zero_pad(
                        &digits,
                        pfx,
                        gc,
                        3,
                        if zero_pad && align.is_none() {
                            width
                        } else {
                            0
                        },
                    )
                } else {
                    format!("{pfx}{digits}")
                }
            } else {
                record_transform_error(
                    false,
                    format!("Unknown format code 'd' for object of type '{py_type_name}'"),
                );
                raw_str
            }
        }
        Some('c') => {
            if precision.is_some() || sign_explicit || alt_form || grouping_char.is_some() {
                record_transform_error(
                    false,
                    format!("Invalid format specifier '{fmt_spec}' for 'c'"),
                );
                return raw_str;
            }
            if let Some(n) = as_i64
                && n >= 0
                && let Ok(u) = u32::try_from(n)
                && let Some(ch) = char::from_u32(u)
            {
                ch.to_string()
            } else {
                record_transform_error(
                    false,
                    format!("Unknown format code 'c' for object of type '{py_type_name}'"),
                );
                raw_str
            }
        }
        Some('x') | Some('X') | Some('o') | Some('b') => {
            if precision.is_some() {
                record_transform_error(
                    false,
                    "Precision not allowed in integer format specifier".to_string(),
                );
                return raw_str;
            }
            if let Some(n) = as_i64 {
                is_numeric_rendered = true;
                let mag = n.unsigned_abs();
                let (base_digits, alt_pfx) = match ty {
                    Some('x') => (format!("{mag:x}"), "0x"),
                    Some('X') => (format!("{mag:X}"), "0X"),
                    Some('o') => (format!("{mag:o}"), "0o"),
                    _ => (format!("{mag:b}"), "0b"),
                };
                let pfx = format!(
                    "{}{}",
                    sign_prefix(n < 0),
                    if alt_form { alt_pfx } else { "" }
                );
                if grouping_char == Some('_') {
                    format_int_with_grouping_and_zero_pad(
                        &base_digits,
                        &pfx,
                        '_',
                        4,
                        if zero_pad && align.is_none() {
                            width
                        } else {
                            0
                        },
                    )
                } else {
                    format!("{pfx}{base_digits}")
                }
            } else {
                record_transform_error(
                    false,
                    format!(
                        "Unknown format code '{}' for object of type '{py_type_name}'",
                        ty.unwrap_or('?')
                    ),
                );
                raw_str
            }
        }
        Some('f') | Some('F') => {
            if let Some(f) = as_f64 {
                is_numeric_rendered = true;
                let p = precision.unwrap_or(6);
                let mut s = format!("{:.p$}", f.abs());
                if alt_form && !s.contains('.') {
                    s.push('.');
                }
                let s = apply_float_grouping(s, grouping_char);
                format!("{}{s}", sign_prefix(f.is_sign_negative()))
            } else {
                record_transform_error(
                    false,
                    format!(
                        "Unknown format code '{}' for object of type '{py_type_name}'",
                        ty.unwrap_or('f')
                    ),
                );
                raw_str
            }
        }
        Some('%') => {
            if let Some(f) = as_f64 {
                is_numeric_rendered = true;
                let p = precision.unwrap_or(6);
                let scaled = f.abs() * 100.0;
                let mut s = format!("{scaled:.p$}");
                if alt_form && !s.contains('.') {
                    s.push('.');
                }
                let s = apply_float_grouping(s, grouping_char);
                format!("{}{s}%", sign_prefix(f.is_sign_negative()))
            } else {
                record_transform_error(
                    false,
                    format!(
                        "Unknown format code '%' for object of type '{}'",
                        match val {
                            Value::Null => "NoneType",
                            Value::Bool(_) => "bool",
                            Value::Number(_) => "int",
                            Value::String(_) => "str",
                            Value::Array(_) => "list",
                            Value::Object(_) => "dict",
                        }
                    ),
                );
                raw_str
            }
        }
        Some('e') | Some('E') => {
            if let Some(f) = as_f64 {
                is_numeric_rendered = true;
                let p = precision.unwrap_or(6);
                let raw_e = format!("{:.p$e}", f.abs());
                let exp_ch = if ty == Some('E') { 'E' } else { 'e' };
                let s = if let Some((mant, ep)) = raw_e.split_once('e') {
                    let mant_s = if alt_form && !mant.contains('.') {
                        format!("{mant}.")
                    } else {
                        mant.to_string()
                    };
                    let en: i32 = ep.parse().unwrap_or(0);
                    let es = if en < 0 { '-' } else { '+' };
                    format!("{mant_s}{exp_ch}{es}{:02}", en.abs())
                } else {
                    raw_e
                };
                format!("{}{s}", sign_prefix(f.is_sign_negative()))
            } else {
                record_transform_error(
                    false,
                    format!(
                        "Unknown format code '{}' for object of type '{}'",
                        ty.unwrap_or('e'),
                        match val {
                            Value::Null => "NoneType",
                            Value::Bool(_) => "bool",
                            Value::Number(_) => "int",
                            Value::String(_) => "str",
                            Value::Array(_) => "list",
                            Value::Object(_) => "dict",
                        }
                    ),
                );
                raw_str
            }
        }
        Some('g') | Some('G') => {
            if let Some(f) = as_f64 {
                is_numeric_rendered = true;
                let p = precision.unwrap_or(6);
                let mut s = format_sig_figs(f.abs(), p);
                if alt_form && !s.contains('.') {
                    if let Some(ei) = s.find('e') {
                        s.insert(ei, '.');
                    } else {
                        s.push('.');
                    }
                }
                if ty == Some('G') {
                    s = s.replace('e', "E");
                }
                format!("{}{s}", sign_prefix(f.is_sign_negative()))
            } else {
                record_transform_error(
                    false,
                    format!(
                        "Unknown format code '{}' for object of type '{}'",
                        ty.unwrap_or('g'),
                        match val {
                            Value::Null => "NoneType",
                            Value::Bool(_) => "bool",
                            Value::Number(_) => "int",
                            Value::String(_) => "str",
                            Value::Array(_) => "list",
                            Value::Object(_) => "dict",
                        }
                    ),
                );
                raw_str
            }
        }
        Some('s') => {
            if matches!(
                val,
                Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::Array(_)
                    | Value::Object(_)
            ) {
                record_transform_error(
                    false,
                    format!("Unknown format code 's' for object of type '{py_type_name}'"),
                );
                raw_str
            } else if sign_explicit
                || alt_form
                || zero_pad
                || align == Some('=')
                || grouping_char.is_some()
            {
                record_transform_error(
                    false,
                    format!("Invalid format specifier '{fmt_spec}' for object of type 'str'"),
                );
                raw_str
            } else if let Some(p) = precision {
                raw_str.chars().take(p).collect()
            } else {
                raw_str
            }
        }
        None => match val {
            Value::Null | Value::Array(_) | Value::Object(_) => {
                record_transform_error(
                    false,
                    format!("unsupported format string passed to {py_type_name}.__format__"),
                );
                raw_str
            }
            Value::Bool(b) => {
                if precision.is_some() {
                    record_transform_error(
                        false,
                        "Precision not allowed in integer format specifier".to_string(),
                    );
                    raw_str
                } else {
                    is_numeric_rendered = true;
                    let d = if *b { "1" } else { "0" };
                    format!("{}{d}", sign_prefix(false))
                }
            }
            Value::Number(n) => {
                is_numeric_rendered = true;
                if let Some(iv) = n.as_i64() {
                    if precision.is_some() {
                        record_transform_error(
                            false,
                            "Precision not allowed in integer format specifier".to_string(),
                        );
                        raw_str
                    } else {
                        let pfx = sign_prefix(iv < 0);
                        let digits = iv.unsigned_abs().to_string();
                        if let Some(gc) = grouping_char {
                            format_int_with_grouping_and_zero_pad(
                                &digits,
                                pfx,
                                gc,
                                3,
                                if zero_pad && align.is_none() {
                                    width
                                } else {
                                    0
                                },
                            )
                        } else {
                            format!("{pfx}{digits}")
                        }
                    }
                } else if let Some(uv) = n.as_u64() {
                    if precision.is_some() {
                        record_transform_error(
                            false,
                            "Precision not allowed in integer format specifier".to_string(),
                        );
                        raw_str
                    } else {
                        let pfx = sign_prefix(false);
                        let digits = uv.to_string();
                        if let Some(gc) = grouping_char {
                            format_int_with_grouping_and_zero_pad(
                                &digits,
                                pfx,
                                gc,
                                3,
                                if zero_pad && align.is_none() {
                                    width
                                } else {
                                    0
                                },
                            )
                        } else {
                            format!("{pfx}{digits}")
                        }
                    }
                } else if let Some(f) = n.as_f64() {
                    let s = if let Some(p) = precision {
                        format_sig_figs(f.abs(), p)
                    } else {
                        f.abs().to_string()
                    };
                    let s = apply_float_grouping(s, grouping_char);
                    format!("{}{s}", sign_prefix(f.is_sign_negative()))
                } else {
                    raw_str
                }
            }
            Value::String(_) => {
                if sign_explicit
                    || alt_form
                    || zero_pad
                    || align == Some('=')
                    || grouping_char.is_some()
                {
                    record_transform_error(
                        false,
                        format!("Invalid format specifier '{fmt_spec}' for object of type 'str'"),
                    );
                    raw_str
                } else if let Some(p) = precision {
                    raw_str.chars().take(p).collect()
                } else {
                    raw_str
                }
            }
        },
        Some(other_code) => {
            record_transform_error(
                false,
                format!("Unknown format code '{other_code}' for object of type '{py_type_name}'"),
            );
            raw_str
        }
    };

    let rlen = rendered.chars().count();
    if width > rlen {
        let pad = width - rlen;
        let eff_align = align.unwrap_or(if zero_pad && is_numeric_rendered {
            '='
        } else if is_numeric_rendered || zero_pad {
            '>'
        } else {
            '<'
        });
        match eff_align {
            '=' => {
                // Sign-aware padding: sign (`-`/`+`/` `) + `#` base prefix (`0x`/`0X`/`0o`/`0b`)
                // precede the fill characters.
                let mut split_at = 0usize;
                if rendered.starts_with(['-', '+', ' ']) {
                    split_at = 1;
                }
                let rem = &rendered[split_at..];
                if rem.starts_with("0x")
                    || rem.starts_with("0X")
                    || rem.starts_with("0o")
                    || rem.starts_with("0b")
                {
                    split_at += 2;
                }
                let (pfx, body) = rendered.split_at(split_at);
                rendered = format!(
                    "{pfx}{}{body}",
                    std::iter::repeat_n(fill, pad).collect::<String>()
                );
            }
            '>' => {
                if zero_pad && rendered.starts_with(['-', '+', ' ']) {
                    let sign = rendered.remove(0);
                    rendered = format!(
                        "{sign}{}{rendered}",
                        std::iter::repeat_n(fill, pad).collect::<String>()
                    );
                } else {
                    rendered = format!(
                        "{}{rendered}",
                        std::iter::repeat_n(fill, pad).collect::<String>()
                    );
                }
            }
            '^' => {
                let left = pad / 2;
                let right = pad - left;
                rendered = format!(
                    "{}{rendered}{}",
                    std::iter::repeat_n(fill, left).collect::<String>(),
                    std::iter::repeat_n(fill, right).collect::<String>()
                );
            }
            _ => {
                rendered = format!(
                    "{rendered}{}",
                    std::iter::repeat_n(fill, pad).collect::<String>()
                );
            }
        }
    }
    rendered
}

fn format_digits_with_sep(digits: &str, sep: char, group: usize) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / group);
    for (i, ch) in digits.chars().rev().enumerate() {
        if i > 0 && i % group == 0 {
            out.push(sep);
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_int_with_grouping_and_zero_pad(
    digits: &str,
    pfx: &str,
    sep: char,
    group: usize,
    width: usize,
) -> String {
    let grouped = format_digits_with_sep(digits, sep, group);
    if width <= pfx.len() + grouped.len() {
        return format!("{pfx}{grouped}");
    }
    let mut cur_digits = digits.to_string();
    loop {
        let g = format_digits_with_sep(&cur_digits, sep, group);
        if pfx.len() + g.len() >= width {
            return format!("{pfx}{g}");
        }
        cur_digits.insert(0, '0');
    }
}

fn resolve_py_format_field_suffix(base: &Value, suffix: &str) -> Result<Value, String> {
    let mut cur = base.clone();
    let mut rem = suffix;
    while !rem.is_empty() {
        if let Some(after_b) = rem.strip_prefix('[') {
            let Some(end_b) = after_b.find(']') else {
                return Err(format!("Missing ']' in format field [{suffix}]"));
            };
            let key = &after_b[..end_b];
            rem = &after_b[end_b + 1..];
            cur = match cur {
                Value::Array(arr) => {
                    let idx: usize = key
                        .parse()
                        .map_err(|_| format!("list indices must be integers, not '{key}'"))?;
                    arr.get(idx)
                        .cloned()
                        .ok_or_else(|| format!("list index {idx} out of range"))?
                }
                Value::String(s) => {
                    let idx: usize = key
                        .parse()
                        .map_err(|_| format!("string indices must be integers, not '{key}'"))?;
                    s.chars()
                        .nth(idx)
                        .map(|c| Value::String(c.to_string()))
                        .ok_or_else(|| format!("string index {idx} out of range"))?
                }
                Value::Object(map) => map
                    .get(key)
                    .cloned()
                    .ok_or_else(|| format!("KeyError: '{key}'"))?,
                _ => return Err(format!("object is not subscriptable with [{key}]")),
            };
        } else if let Some(after_dot) = rem.strip_prefix('.') {
            let end_a = after_dot.find(['.', '[']).unwrap_or(after_dot.len());
            let attr = &after_dot[..end_a];
            rem = &after_dot[end_a..];
            cur = match cur {
                Value::Object(map) => map
                    .get(attr)
                    .cloned()
                    .ok_or_else(|| format!("AttributeError: '{attr}'"))?,
                _ => return Err(format!("AttributeError: '{attr}'")),
            };
        } else {
            return Err(format!("Invalid format field suffix [{rem}]"));
        }
    }
    Ok(cur)
}

fn apply_format_transform(root: &Value, fmt: &str, args: &[String], depth: usize) -> Value {
    let vals: Vec<Value> = if args.is_empty() {
        match root {
            Value::Array(arr) => arr.clone(),
            other => vec![if is_python_falsy_val(other) {
                Value::String(String::new())
            } else {
                other.clone()
            }],
        }
    } else {
        args.iter()
            .map(|arg| {
                let key_expr = unquote(arg.trim());
                let sub_col = parse_single_column(key_expr);
                eval_column_value_depth(root, &sub_col, depth + 1)
            })
            .collect()
    };
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    let mut auto_idx = 0usize;
    let mut used_auto = false;
    let mut used_manual = false;
    while let Some(ch) = chars.next() {
        if ch == '{' {
            if chars.peek() == Some(&'{') {
                chars.next();
                out.push('{');
                continue;
            }
            let mut spec = String::new();
            let mut closed = false;
            let mut brace_depth = 1usize;
            for nc in chars.by_ref() {
                if nc == '{' {
                    brace_depth += 1;
                    spec.push(nc);
                } else if nc == '}' {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        closed = true;
                        break;
                    }
                    spec.push(nc);
                } else {
                    spec.push(nc);
                }
            }
            if !closed {
                record_transform_error(
                    false,
                    "Single '{' encountered in format string".to_string(),
                );
                return Value::String(out);
            }
            // Split on first `:` at brace depth 0 so dynamic nested specs like `{0:>{1}}` work.
            let colon_pos = {
                let mut d = 0usize;
                let mut found = None;
                for (bi, ch_s) in spec.char_indices() {
                    match ch_s {
                        '{' => d += 1,
                        '}' => d = d.saturating_sub(1),
                        ':' if d == 0 => {
                            found = Some(bi);
                            break;
                        }
                        _ => {}
                    }
                }
                found
            };
            let (idx_and_conv, raw_fmt_spec) = match colon_pos {
                Some(ci) => (spec[..ci].trim(), &spec[ci + 1..]),
                None => (spec.trim(), ""),
            };
            let expanded_fmt_spec: String;
            let fmt_spec = if raw_fmt_spec.contains('{') {
                let mut sub_out = String::new();
                let mut sc = raw_fmt_spec.chars().peekable();
                while let Some(c2) = sc.next() {
                    if c2 == '{' {
                        let mut inner_s = String::new();
                        let mut c2_closed = false;
                        for nc2 in sc.by_ref() {
                            if nc2 == '}' {
                                c2_closed = true;
                                break;
                            }
                            inner_s.push(nc2);
                        }
                        if !c2_closed {
                            record_transform_error(
                                false,
                                "Single '{' encountered in format string".to_string(),
                            );
                            return Value::String(out);
                        }
                        let sub_idx = if inner_s.trim().is_empty() {
                            if used_manual {
                                record_transform_error(
                                    false,
                                    "cannot switch from manual field specification to automatic field numbering".to_string(),
                                );
                                return Value::String(out);
                            }
                            used_auto = true;
                            let ii = auto_idx;
                            auto_idx += 1;
                            Some(ii)
                        } else {
                            if used_auto {
                                record_transform_error(
                                    false,
                                    "cannot switch from automatic field numbering to manual field specification".to_string(),
                                );
                                return Value::String(out);
                            }
                            used_manual = true;
                            inner_s.trim().parse::<usize>().ok()
                        };
                        if let Some(ii) = sub_idx
                            && let Some(sv) = vals.get(ii)
                        {
                            sub_out.push_str(&crate::py_str_value(sv));
                        } else {
                            record_transform_error(
                                false,
                                format!("Invalid nested format field [{inner_s}]"),
                            );
                            return Value::String(out);
                        }
                    } else {
                        sub_out.push(c2);
                    }
                }
                expanded_fmt_spec = sub_out;
                expanded_fmt_spec.as_str()
            } else {
                raw_fmt_spec
            };
            let (idx_part, conv) = match idx_and_conv.split_once('!') {
                Some((a, c)) => (a.trim(), Some(c.trim())),
                None => (idx_and_conv, None),
            };
            let (base_part, suffix_part) = if let Some(pos) = idx_part.find(['[', '.']) {
                (&idx_part[..pos], &idx_part[pos..])
            } else {
                (idx_part, "")
            };
            let idx = if base_part.is_empty() {
                if used_manual {
                    record_transform_error(
                        false,
                        "cannot switch from manual field specification to automatic field numbering"
                            .to_string(),
                    );
                    return Value::String(out);
                }
                used_auto = true;
                let i = auto_idx;
                auto_idx += 1;
                Some(i)
            } else {
                if used_auto {
                    record_transform_error(
                        false,
                        "cannot switch from automatic field numbering to manual field specification"
                            .to_string(),
                    );
                    return Value::String(out);
                }
                used_manual = true;
                base_part.parse::<usize>().ok()
            };
            let Some(i) = idx else {
                record_transform_error(false, format!("Invalid format field [{idx_part}]"));
                return Value::String(out);
            };
            let Some(base_v) = vals.get(i) else {
                record_transform_error(
                    false,
                    format!("Replacement index {i} out of range for positional args tuple"),
                );
                return Value::String(out);
            };
            let resolved_owned;
            let v = if suffix_part.is_empty() {
                base_v
            } else {
                match resolve_py_format_field_suffix(base_v, suffix_part) {
                    Ok(rv) => {
                        resolved_owned = rv;
                        &resolved_owned
                    }
                    Err(e) => {
                        record_transform_error(false, e);
                        return Value::String(out);
                    }
                }
            };
            let converted_val;
            let target_v = match conv {
                Some("r") => {
                    converted_val = Value::String(crate::py_repr_value(v));
                    &converted_val
                }
                Some("a") => {
                    converted_val = Value::String(crate::py_ascii_value(v));
                    &converted_val
                }
                Some("s") => {
                    converted_val = Value::String(crate::py_str_value(v));
                    &converted_val
                }
                Some(bad) => {
                    record_transform_error(false, format!("Unknown conversion specifier {bad}"));
                    return Value::String(out);
                }
                None => v,
            };
            out.push_str(&format_py_value_with_spec(target_v, fmt_spec));
        } else if ch == '}' {
            if chars.peek() == Some(&'}') {
                chars.next();
                out.push('}');
            } else {
                record_transform_error(
                    false,
                    "Single '}' encountered in format string".to_string(),
                );
                return Value::String(out);
            }
        } else {
            out.push(ch);
        }
    }
    Value::String(out)
}

fn apply_synthesize_transform(root: &Value, schemas: &[Vec<SynthItem>]) -> Value {
    let mut out = Vec::with_capacity(schemas.len());
    for schema in schemas {
        let mut obj = serde_json::Map::new();
        for item in schema {
            match item {
                SynthItem::Literal { name, value } => {
                    obj.insert(name.clone(), Value::String(value.clone()));
                }
                SynthItem::KeyAlias { name, key } => {
                    obj.insert(
                        name.clone(),
                        lookup_single(root, key).unwrap_or(Value::Null),
                    );
                }
                SynthItem::ExpandKey(key) => {
                    if let Some(Value::Object(m)) = lookup_single(root, key) {
                        for (k, v) in m {
                            obj.insert(k, v);
                        }
                    }
                }
            }
        }
        out.push(Value::Object(obj));
    }
    Value::Array(out)
}

pub fn eval_column(res: &Value, col: &ColumnSpec) -> String {
    scalar_to_string(&eval_column_value(res, col))
}

fn apply_transform(val: Value, t: &Transform, depth: usize) -> Value {
    match t {
        Transform::Basename { undefined } => {
            let extract_base = |s: &str| -> String {
                if let Some(pos) = s.rfind('/') {
                    s[pos + 1..].to_string()
                } else if let Some(pos) = s.rfind('\\') {
                    s[pos + 1..].to_string()
                } else {
                    s.to_string()
                }
            };
            if is_python_falsy_val(&val) {
                return Value::String(undefined.clone());
            }
            match val {
                Value::Array(arr) => Value::Array(
                    arr.into_iter()
                        .map(|el| {
                            if is_python_falsy_val(&el) {
                                Value::String(String::new())
                            } else {
                                let s = scalar_to_string(&el);
                                Value::String(extract_base(&s))
                            }
                        })
                        .collect(),
                ),
                other => {
                    let s = scalar_to_string(&other);
                    if s.is_empty() {
                        Value::String(undefined.clone())
                    } else {
                        Value::String(extract_base(&s))
                    }
                }
            }
        }
        Transform::Segment {
            index,
            undefined,
            invalid_index,
        } => {
            if is_python_falsy_val(&val) {
                return Value::String(undefined.clone());
            }
            if *invalid_index {
                record_transform_error(false, "invalid literal for int() in segment()".to_string());
                return Value::String(undefined.clone());
            }
            let s = url_unquote_simple(&scalar_to_string(&val));
            if s.is_empty() {
                return Value::String(undefined.clone());
            }
            let parts: Vec<&str> = s.split('/').collect();
            let resolved = if *index < 0 {
                let pos = parts.len() as i32 + *index;
                if pos >= 0 && (pos as usize) < parts.len() {
                    Some(parts[pos as usize])
                } else {
                    None
                }
            } else {
                parts.get(*index as usize).copied()
            };
            match resolved {
                Some(seg) if !seg.is_empty() => Value::String(seg.to_string()),
                _ => Value::String(undefined.clone()),
            }
        }
        Transform::Scope(prefixes) => {
            if is_python_falsy_val(&val) {
                return Value::String(String::new());
            }
            let s = url_unquote_simple(&scalar_to_string(&val));
            for p in prefixes {
                let needle = format!("/{p}/");
                if let Some(pos) = s.rfind(&needle) {
                    return Value::String(s[pos + needle.len()..].to_string());
                }
            }
            if s.starts_with("https://") {
                Value::String(s.rsplit('/').next().unwrap_or(&s).to_string())
            } else {
                Value::String(s)
            }
        }
        Transform::YesNo { yes, no } => {
            let truthy = match &val {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(m) => !m.is_empty(),
            };
            if truthy {
                match yes {
                    Some(y) => Value::String(y.clone()),
                    None => val,
                }
            } else {
                Value::String(no.clone())
            }
        }
        Transform::List {
            separator,
            show,
            undefined,
        } => match val {
            Value::Null => Value::String(undefined.clone()),
            Value::Array(arr) => Value::String(
                arr.iter()
                    .map(crate::py_str_value)
                    .collect::<Vec<_>>()
                    .join(separator),
            ),
            Value::Object(map) => {
                let parts: Vec<String> = map
                    .iter()
                    .map(|(k, v)| {
                        let vs = crate::py_str_value(v);
                        match show.as_deref() {
                            Some("keys") => k.clone(),
                            Some("values") => vs,
                            _ => format!("{k}={vs}"),
                        }
                    })
                    .collect();
                Value::String(parts.join(separator))
            }
            other => {
                if is_python_falsy_val(&other) {
                    Value::String(undefined.clone())
                } else {
                    other
                }
            }
        },
        Transform::Len => match val {
            Value::Array(arr) => Value::Number(arr.len().into()),
            Value::Object(map) => Value::Number(map.len().into()),
            Value::String(s) => Value::Number(s.chars().count().into()),
            _ => Value::Number(0.into()),
        },
        Transform::Count => {
            let mut counts: std::collections::BTreeMap<String, u64> =
                std::collections::BTreeMap::new();
            match val {
                Value::Array(arr) => {
                    for elem in arr {
                        let k = if elem.is_null() {
                            "None".to_string()
                        } else {
                            scalar_to_string(&elem)
                        };
                        *counts.entry(k).or_insert(0) += 1;
                    }
                }
                Value::String(s) => {
                    for ch in s.chars() {
                        *counts.entry(ch.to_string()).or_insert(0) += 1;
                    }
                }
                Value::Object(map) => {
                    for k in map.keys() {
                        *counts.entry(k.clone()).or_insert(0) += 1;
                    }
                }
                _ => {}
            }
            let mut out = serde_json::Map::new();
            for (k, c) in counts {
                out.insert(k, Value::Number(c.into()));
            }
            Value::Object(out)
        }
        Transform::Date {
            format,
            tz,
            tz_default,
            unit,
            undefined,
            invalid,
        } => {
            if *invalid {
                return Value::String(undefined.clone());
            }
            format_date_value(
                &val,
                format.as_deref(),
                tz.as_deref(),
                tz_default.as_deref(),
                *unit,
                undefined,
            )
        }
        Transform::Iso { undefined } => format_date_value(
            &val,
            Some("%Y-%m-%dT%H:%M:%S.%3f%Oz"),
            None,
            None,
            1.0,
            undefined,
        ),
        Transform::Lower => match val {
            Value::String(s) => Value::String(s.to_lowercase()),
            other => other,
        },
        Transform::Upper => match val {
            Value::String(s) => Value::String(s.to_uppercase()),
            other => other,
        },
        Transform::FirstOf(keys) => {
            if depth >= MAX_PROJECTION_DEPTH {
                return Value::Null;
            }
            // Upstream `TransformFirstOf` uses plain `GetKeyValue(r, key)` (no transform execution).
            for k in keys {
                let key_expr = unquote(k.trim());
                if let Some(v) = lookup_single(&val, key_expr)
                    && !v.is_null()
                {
                    return v;
                }
            }
            Value::String(String::new())
        }
        Transform::Slice {
            start,
            end,
            step,
            single_index,
            undefined,
            invalid,
        } => {
            if *invalid {
                return Value::String(undefined.clone());
            }
            if val.is_null() {
                return Value::String(undefined.clone());
            }
            if let Some(idx) = single_index {
                return match val {
                    Value::Array(arr) => {
                        let resolved = if *idx < 0 {
                            arr.len() as isize + *idx
                        } else {
                            *idx
                        };
                        if resolved >= 0 && (resolved as usize) < arr.len() {
                            Value::Array(vec![arr[resolved as usize].clone()])
                        } else {
                            Value::String(undefined.clone())
                        }
                    }
                    Value::String(str_val) => {
                        let chars: Vec<char> = str_val.chars().collect();
                        let resolved = if *idx < 0 {
                            chars.len() as isize + *idx
                        } else {
                            *idx
                        };
                        if resolved >= 0 && (resolved as usize) < chars.len() {
                            Value::Array(vec![Value::String(chars[resolved as usize].to_string())])
                        } else {
                            Value::String(undefined.clone())
                        }
                    }
                    _ => Value::String(undefined.clone()),
                };
            }
            let step = step.unwrap_or(1);
            if step == 0 {
                return Value::String(undefined.clone());
            }
            fn slice_indices(
                len: usize,
                start: Option<isize>,
                end: Option<isize>,
                step: isize,
            ) -> Vec<usize> {
                let ilen = len as isize;
                let norm = |idx: isize| {
                    let v = if idx < 0 {
                        ilen.saturating_add(idx)
                    } else {
                        idx
                    };
                    v.clamp(0, ilen)
                };
                let mut out = Vec::new();
                if step > 0 {
                    let mut i = start.map(norm).unwrap_or(0);
                    let e = end.map(norm).unwrap_or(ilen);
                    while i < e {
                        out.push(i as usize);
                        match i.checked_add(step) {
                            Some(next) if next > i => i = next,
                            _ => break,
                        }
                    }
                } else {
                    let mut i = start
                        .map(|x| if x < 0 { ilen.saturating_add(x) } else { x })
                        .unwrap_or(ilen - 1)
                        .min(ilen - 1);
                    let e = end
                        .map(|x| if x < 0 { ilen.saturating_add(x) } else { x })
                        .unwrap_or(-1);
                    while i > e && i >= 0 {
                        out.push(i as usize);
                        match i.checked_add(step) {
                            Some(next) if next < i => i = next,
                            _ => break,
                        }
                    }
                }
                out
            }
            match val {
                Value::Array(arr) => {
                    let idxs = slice_indices(arr.len(), *start, *end, step);
                    if idxs.is_empty() {
                        Value::String(undefined.clone())
                    } else {
                        Value::Array(idxs.into_iter().map(|i| arr[i].clone()).collect())
                    }
                }
                Value::String(str_val) => {
                    let chars: Vec<char> = str_val.chars().collect();
                    let idxs = slice_indices(chars.len(), *start, *end, step);
                    if idxs.is_empty() {
                        Value::String(undefined.clone())
                    } else {
                        Value::Array(
                            idxs.into_iter()
                                .map(|i| Value::String(chars[i].to_string()))
                                .collect(),
                        )
                    }
                }
                _ => Value::String(undefined.clone()),
            }
        }
        Transform::Sub {
            pattern,
            replacement,
            count,
            ignorecase,
            invalid_count,
            missing_args,
        } => {
            if *missing_args {
                record_transform_error(
                    false,
                    "TransformSub() missing required positional arguments".to_string(),
                );
                return Value::String(String::new());
            }
            let Value::String(s) = val else {
                return val;
            };
            if *invalid_count || *count < 0 {
                return Value::String(s);
            }
            match regex::RegexBuilder::new(pattern)
                .case_insensitive(*ignorecase)
                .multi_line(true)
                .dot_matches_new_line(true)
                .build()
            {
                Ok(re) => {
                    let rust_rep = translate_py_re_replacement(replacement);
                    // Python 3.7+ `re.sub` matches zero-width empty strings immediately after a
                    // non-empty match (`re.sub(".*", "X", "alpha") == "XX"`), whereas Rust's
                    // `Regex::replace_all` skips adjacent zero-width matches.
                    let limit = if *count > 0 {
                        *count as usize
                    } else {
                        usize::MAX
                    };
                    let mut out = String::with_capacity(s.len());
                    let mut last_end = 0usize;
                    let mut search_from = 0usize;
                    let mut replaced_cnt = 0usize;
                    let mut last_was_empty = false;
                    while replaced_cnt < limit && search_from <= s.len() {
                        let Some(caps) = re.captures_at(&s, search_from) else {
                            break;
                        };
                        let m = caps.get(0).unwrap();
                        if m.start() == m.end() && last_was_empty && m.start() == search_from {
                            // Advance past one UTF-8 char after a zero-width match to avoid looping.
                            if search_from < s.len() {
                                let ch_len = s[search_from..]
                                    .chars()
                                    .next()
                                    .map(|c| c.len_utf8())
                                    .unwrap_or(1);
                                search_from += ch_len;
                                last_was_empty = false;
                                continue;
                            } else {
                                break;
                            }
                        }
                        out.push_str(&s[last_end..m.start()]);
                        caps.expand(rust_rep.as_str(), &mut out);
                        last_end = m.end();
                        replaced_cnt += 1;
                        if m.start() == m.end() {
                            last_was_empty = true;
                            if m.end() < s.len() {
                                let ch_len = s[m.end()..]
                                    .chars()
                                    .next()
                                    .map(|c| c.len_utf8())
                                    .unwrap_or(1);
                                search_from = m.end() + ch_len;
                            } else {
                                break;
                            }
                        } else {
                            last_was_empty = false;
                            search_from = m.end();
                        }
                    }
                    out.push_str(&s[last_end..]);
                    Value::String(out)
                }
                Err(_) => Value::String(s),
            }
        }
        Transform::Split { sep, undefined } => {
            let Value::String(s) = val else {
                return Value::String(undefined.clone());
            };
            if s.is_empty() || sep.is_empty() {
                return Value::String(undefined.clone());
            }
            Value::Array(
                s.split(sep.as_str())
                    .map(|p| Value::String(p.to_string()))
                    .collect(),
            )
        }
        Transform::Join { sep, undefined } => match val {
            Value::Null => Value::String(undefined.clone()),
            Value::Array(arr) => {
                if arr.is_empty() {
                    Value::String(undefined.clone())
                } else {
                    Value::String(
                        arr.iter()
                            .map(crate::py_str_value)
                            .collect::<Vec<_>>()
                            .join(sep),
                    )
                }
            }
            Value::Object(map) => {
                if map.is_empty() {
                    Value::String(undefined.clone())
                } else {
                    Value::String(map.keys().cloned().collect::<Vec<_>>().join(sep))
                }
            }
            Value::String(s) => {
                if s.is_empty() {
                    Value::String(undefined.clone())
                } else {
                    Value::String(
                        s.chars()
                            .map(|c| c.to_string())
                            .collect::<Vec<_>>()
                            .join(sep),
                    )
                }
            }
            _ => Value::String(undefined.clone()),
        },
        Transform::Sort(attr) => {
            if is_python_falsy_val(&val) {
                return Value::Array(vec![]);
            }
            match val {
                Value::Array(mut arr) => {
                    arr.sort_by(|a, b| {
                        let va = match attr {
                            Some(k) => lookup_single(a, k).unwrap_or(Value::Null),
                            None => a.clone(),
                        };
                        let vb = match attr {
                            Some(k) => lookup_single(b, k).unwrap_or(Value::Null),
                            None => b.clone(),
                        };
                        match (&va, &vb) {
                            (Value::Number(na), Value::Number(nb)) => na
                                .as_f64()
                                .unwrap_or(0.0)
                                .total_cmp(&nb.as_f64().unwrap_or(0.0)),
                            (Value::Bool(ba), Value::Bool(bb)) => ba.cmp(bb),
                            _ => scalar_to_string(&va).cmp(&scalar_to_string(&vb)),
                        }
                    });
                    Value::Array(arr)
                }
                Value::String(s) => {
                    let mut chars: Vec<String> = s.chars().map(|c| c.to_string()).collect();
                    chars.sort();
                    Value::Array(chars.into_iter().map(Value::String).collect())
                }
                Value::Object(map) => {
                    let mut keys: Vec<String> = map.keys().cloned().collect();
                    keys.sort();
                    Value::Array(keys.into_iter().map(Value::String).collect())
                }
                other => {
                    let ty = match other {
                        Value::Bool(_) => "bool",
                        Value::Number(_) => "int",
                        _ => "object",
                    };
                    record_transform_error(false, format!("'{ty}' object is not iterable"));
                    Value::Array(vec![])
                }
            }
        }
        Transform::Size {
            units_in,
            units_out,
            precision,
            zero,
            min,
            invalid_arg,
        } => {
            fn unit_mult(u: &str) -> f64 {
                let t = u.trim();
                if let Ok(num) = t.parse::<f64>()
                    && num.is_finite()
                    && num > 0.0
                {
                    return num;
                }
                match t.chars().next().map(|c| c.to_ascii_uppercase()) {
                    Some('K') => 1024.0,
                    Some('M') => 1024.0 * 1024.0,
                    Some('G') => 1024.0 * 1024.0 * 1024.0,
                    Some('T') => 1024.0 * 1024.0 * 1024.0 * 1024.0,
                    Some('P') => 1024.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0,
                    _ => 1.0,
                }
            }
            // Upstream `TransformSize`: `if not r: return zero` — Python truthiness ONLY
            // (so string `"0"` is truthy and renders `"0 bytes"`, NOT `zero`!).
            let is_falsy = match &val {
                Value::Null => true,
                Value::Bool(b) => !*b,
                Value::Number(n) => n.as_f64().is_none_or(|x| x == 0.0),
                Value::String(s) => s.is_empty(),
                Value::Array(a) => a.is_empty(),
                Value::Object(m) => m.is_empty(),
            };
            if is_falsy {
                if let Some(z) = zero {
                    return Value::String(z.clone());
                }
                return Value::String("0".to_string());
            }
            if *invalid_arg {
                record_transform_error(false, "invalid numeric argument in size()".to_string());
                return Value::String("0".to_string());
            }
            let raw_s = scalar_to_string(&val);
            // Upstream `TransformSize`: non-numeric truthy inputs fall back to `size = 0`
            // (formatting as `0 bytes`), NOT `zero`.
            let mut n = raw_s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .unwrap_or(0.0);
            let mut prefix = "";
            if let Some(min_val) = min
                && n < *min_val
            {
                n = *min_val;
                prefix = "< ";
            }
            let in_mult = units_in.as_deref().map(unit_mult).unwrap_or(1.0);
            let bytes = n * in_mult;
            // Upstream `TransformSize`: `_UnitSuffixAndSize` returns empty suffix for numeric
            // `units_out` (falling through to auto-scale); when unit suffix is truthy, omits `< ` prefix.
            if let Some(uo) = units_out.as_deref()
                && uo
                    .chars()
                    .next()
                    .is_some_and(|c| matches!(c.to_ascii_uppercase(), 'K' | 'M' | 'G' | 'T' | 'P'))
            {
                let out_val = bytes / unit_mult(uo);
                let p = precision.unwrap_or(1).min(20);
                return Value::String(format!("{out_val:.p$}"));
            }
            let units = ["bytes", "KiB", "MiB", "GiB", "TiB", "PiB"];
            let mut v = bytes;
            let mut u = 0;
            for idx in 0..units.len() {
                u = idx;
                if v < 1024.0 {
                    break;
                }
                v /= 1024.0;
            }
            // Upstream `TransformSize`: exact integers omit decimals when auto-scaling
            let num_s = if (v - v.trunc()).abs() < 1e-9 {
                format!("{}", v.trunc() as i64)
            } else {
                let p = precision.unwrap_or(1).min(20);
                format!("{v:.p$}")
            };
            Value::String(format!("{prefix}{num_s} {}", units[u]))
        }
        Transform::Duration {
            start,
            end,
            parts,
            precision,
            calendar,
            unit,
            undefined,
            invalid,
        } => {
            if *invalid {
                return Value::String(undefined.clone());
            }
            if start.is_some() {
                if !val.is_object() {
                    return Value::String(undefined.clone());
                }
                let resolve_ts =
                    |attr: &Option<String>,
                     allow_default_now: bool|
                     -> std::result::Result<chrono::DateTime<chrono::Utc>, ()> {
                        match attr {
                            None => {
                                if allow_default_now {
                                    Ok(chrono::Utc::now())
                                } else {
                                    Err(())
                                }
                            }
                            Some(a) => match lookup_single(&val, a) {
                                None | Some(Value::Null) => {
                                    if allow_default_now {
                                        Ok(chrono::Utc::now())
                                    } else {
                                        Err(())
                                    }
                                }
                                Some(v) => {
                                    let s = scalar_to_string(&v);
                                    if s.trim().is_empty() {
                                        if allow_default_now {
                                            Ok(chrono::Utc::now())
                                        } else {
                                            Err(())
                                        }
                                    } else {
                                        crate::filter::parse_filter_datetime(s.trim()).ok_or(())
                                    }
                                }
                            },
                        }
                    };
                let (Ok(start_dt), Ok(end_dt)) = (resolve_ts(start, false), resolve_ts(end, true))
                else {
                    return Value::String(undefined.clone());
                };
                let diff = end_dt.signed_duration_since(start_dt);
                let secs = diff.num_milliseconds() as f64 / 1000.0;
                return Value::String(
                    format_iso_duration(&secs.to_string(), *parts, *precision, *calendar, None)
                        .unwrap_or_else(|| undefined.clone()),
                );
            }
            let s = match &val {
                Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
                _ => scalar_to_string(&val),
            };
            if *unit == 0.0 && s.trim().parse::<f64>().is_ok_and(|x| x.is_finite()) {
                record_transform_error(false, "division by zero".to_string());
                return Value::String(undefined.clone());
            }
            if let Some(formatted) =
                format_iso_duration(&s, *parts, *precision, *calendar, Some(*unit))
            {
                return Value::String(formatted);
            }
            // Fallback: datetime string -> `Utc::now() - start_dt` (upstream `resource_transform.py:422-432`)
            let parsed_start_dt = crate::filter::parse_filter_datetime(s.trim());
            if let Some(start_dt) = parsed_start_dt {
                let diff = chrono::Utc::now().signed_duration_since(start_dt);
                let secs = diff.num_milliseconds() as f64 / 1000.0;
                if let Some(formatted) =
                    format_iso_duration(&secs.to_string(), *parts, *precision, *calendar, None)
                {
                    return Value::String(formatted);
                }
            }
            Value::String(undefined.clone())
        }
        Transform::Float {
            precision,
            spec,
            undefined,
            invalid_err,
        } => {
            let parsed_f = match &val {
                Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            };
            if let Some(f) = parsed_f {
                if let Some(msg) = invalid_err {
                    record_transform_error(false, msg.clone());
                    return Value::String(undefined.clone());
                }
                if !f.is_finite() {
                    let upper = matches!(spec, Some('F') | Some('E') | Some('G'));
                    let out = if f.is_nan() {
                        if upper { "NAN" } else { "nan" }
                    } else if f.is_sign_negative() {
                        if upper { "-INF" } else { "-inf" }
                    } else if upper {
                        "INF"
                    } else {
                        "inf"
                    };
                    return Value::String(out.to_string());
                }
                let p = (*precision).min(20);
                let out = match spec {
                    Some('f') | Some('F') => format!("{f:.p$}"),
                    Some('%') => format!("{:.p$}%", f * 100.0),
                    Some('e') | Some('E') => {
                        let exp_ch = if *spec == Some('E') { 'E' } else { 'e' };
                        let raw = format!("{f:.p$e}");
                        if let Some((mant, epart)) = raw.split_once('e') {
                            let e_num: i32 = epart.parse().unwrap_or(0);
                            let sign = if e_num < 0 { '-' } else { '+' };
                            format!("{mant}{exp_ch}{sign}{:02}", e_num.abs())
                        } else {
                            raw
                        }
                    }
                    Some('g') => format_sig_figs(f, p),
                    Some('G') => format_sig_figs(f, p).replace('e', "E"),
                    _ => {
                        if p == 0 {
                            if f == 0.0 {
                                "0.0".to_string()
                            } else if f.abs() >= 1e-4 && f.abs() < 1e9 {
                                format!("{f:.1}")
                            } else {
                                format_sig_figs(f, 1)
                            }
                        } else {
                            // Upstream `TransformFloat`: Python empty type spec `'{:.{p}}'`
                            // switches to scientific notation at `exp >= p - 1` (unlike `g` at
                            // `exp >= p`), then formats any `e+` with `exp < 9` as `'{:.1f}'`.
                            let repr = format_py_empty_float(f, p);
                            if let Some(idx) = repr.find("e+")
                                && let Ok(exp) = repr[idx + 2..].parse::<i32>()
                                && exp < 9
                            {
                                format!("{f:.1}")
                            } else if !repr.contains('.') && !repr.contains('e') {
                                format!("{repr}.0")
                            } else {
                                repr
                            }
                        }
                    }
                };
                Value::String(out)
            } else {
                Value::String(undefined.clone())
            }
        }
        Transform::NotNull(fallback) => match val {
            Value::Array(arr) => {
                let filtered: Vec<Value> = arr.into_iter().filter(|e| !e.is_null()).collect();
                if filtered.is_empty() && !fallback.is_empty() {
                    Value::String(fallback.clone())
                } else {
                    Value::Array(filtered)
                }
            }
            Value::String(s) => {
                if s.is_empty() && !fallback.is_empty() {
                    Value::String(fallback.clone())
                } else {
                    Value::Array(s.chars().map(|c| Value::String(c.to_string())).collect())
                }
            }
            Value::Object(map) => {
                let keys: Vec<Value> = map.into_iter().map(|(k, _)| Value::String(k)).collect();
                if keys.is_empty() && !fallback.is_empty() {
                    Value::String(fallback.clone())
                } else {
                    Value::Array(keys)
                }
            }
            _ => {
                if !fallback.is_empty() {
                    Value::String(fallback.clone())
                } else {
                    Value::Array(vec![])
                }
            }
        },
        Transform::Uri { undefined } => {
            if let Value::String(s) = &val
                && s.starts_with("https://")
            {
                return Value::String(s.clone());
            }
            if let Value::Object(map) = &val
                && let Some(u) = map
                    .get("selfLink")
                    .or_else(|| map.get("SelfLink"))
                    .and_then(|v| v.as_str())
            {
                return Value::String(u.to_string());
            }
            Value::String(undefined.clone())
        }
        Transform::Encode {
            encoding,
            undefined,
        } => {
            let s = if val.is_null() {
                String::new()
            } else {
                scalar_to_string(&val)
            };
            // Upstream `resource_transform.py:435-456`: `'base64'` check is case-sensitive;
            // other encodings delegate to Python codec `SafeText(r, encoding)`.
            if encoding == "base64" {
                Value::String(base64::engine::general_purpose::STANDARD.encode(s.as_bytes()))
            } else {
                let enc_low = encoding.to_ascii_lowercase();
                match enc_low.as_str() {
                    "utf-8" | "utf8" | "utf_8" | "latin-1" | "latin1" | "latin_1"
                    | "iso-8859-1" | "iso8859-1" | "cp1252" => Value::String(s),
                    "ascii" | "us-ascii" => {
                        let ascii_safe: String = s
                            .chars()
                            .map(|c| if c.is_ascii() { c } else { '?' })
                            .collect();
                        Value::String(ascii_safe)
                    }
                    _ => Value::String(undefined.clone()),
                }
            }
        }
        Transform::Decode {
            encoding,
            undefined,
        } => {
            if val.is_null() {
                return Value::String(undefined.clone());
            }
            let s = scalar_to_string(&val);
            // Upstream `resource_transform.py:291-330`: `'base64'` check is case-sensitive,
            // and returns Python `bytes` (which fails JSON serialization).
            if encoding == "base64" {
                match base64::engine::general_purpose::STANDARD
                    .decode(s.as_bytes())
                    .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(s.as_bytes()))
                {
                    Ok(decoded) => {
                        if IN_JSON_PRINTER.with(|c| c.get()) {
                            record_transform_error(
                                false,
                                "Object of type bytes is not JSON serializable".into(),
                            );
                        }
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&decoded);
                        Value::String(format!("{PY_BYTES_SENTINEL}{b64}"))
                    }
                    Err(_) => Value::String(undefined.clone()),
                }
            } else {
                Value::String(undefined.clone())
            }
        }
        Transform::Format { fmt, args } => apply_format_transform(&val, fmt, args, depth),
        Transform::Extract(keys) => {
            let mut out = Vec::new();
            for k in keys {
                if let Some(v) = lookup_single(&val, k)
                    && !is_python_falsy_val(&v)
                {
                    out.push(v);
                }
            }
            Value::Array(out)
        }
        Transform::Flatten {
            show,
            undefined,
            separator,
        } => {
            fn flatten_rec(v: &Value, show: &str, undefined: &str, separator: &str) -> String {
                match v {
                    Value::Object(map) => {
                        if map.is_empty() {
                            return undefined.to_string();
                        }
                        let mut keys: Vec<&String> = map.keys().collect();
                        keys.sort();
                        let joined = if show == "keys" {
                            keys.into_iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(separator)
                        } else if show == "values" {
                            keys.into_iter()
                                .map(|k| flatten_rec(&map[k], show, undefined, separator))
                                .collect::<Vec<_>>()
                                .join(separator)
                        } else {
                            keys.into_iter()
                                .map(|k| {
                                    format!(
                                        "{k}={}",
                                        flatten_rec(&map[k], show, undefined, separator)
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(separator)
                        };
                        if joined.is_empty() {
                            undefined.to_string()
                        } else {
                            joined
                        }
                    }
                    Value::Array(arr) => {
                        if arr.is_empty() {
                            return undefined.to_string();
                        }
                        if matches!(arr[0], Value::Object(_) | Value::Array(_)) {
                            arr.iter()
                                .map(|el| flatten_rec(el, show, undefined, separator))
                                .collect::<Vec<_>>()
                                .join(separator)
                        } else {
                            arr.iter()
                                .map(|el| {
                                    if el.is_null() {
                                        "None".to_string()
                                    } else {
                                        scalar_to_string(el)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(separator)
                        }
                    }
                    other => {
                        if is_python_falsy_val(other) {
                            undefined.to_string()
                        } else {
                            scalar_to_string(other)
                        }
                    }
                }
            }
            Value::String(flatten_rec(&val, show, undefined, separator))
        }
        Transform::Group(keys) => {
            if is_python_falsy_val(&val) {
                return Value::String("[]".to_string());
            }
            let items: Vec<Value> = match val {
                Value::Array(arr) => arr,
                Value::Object(map) => {
                    let mut mk: Vec<String> = map.keys().cloned().collect();
                    mk.sort();
                    mk.into_iter().map(Value::String).collect()
                }
                Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                other => {
                    let ty = match other {
                        Value::Bool(_) => "bool",
                        Value::Number(_) => "int",
                        _ => "object",
                    };
                    record_transform_error(false, format!("'{ty}' object is not iterable"));
                    return Value::String("[]".to_string());
                }
            };
            let mut out = String::new();
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(' ');
                }
                if keys.is_empty() {
                    let s = crate::py_str_value(item);
                    out.push('[');
                    out.push_str(&s);
                    out.push(']');
                } else {
                    out.push('[');
                    for (ki, k) in keys.iter().enumerate() {
                        if ki == 1 {
                            out.push_str(": ");
                        } else if ki > 1 {
                            out.push_str(", ");
                        }
                        if let Some(v) = lookup_single(item, k)
                            && !v.is_null()
                        {
                            out.push_str(&crate::py_str_value(&v));
                        }
                    }
                    out.push(']');
                }
            }
            Value::String(out)
        }
        Transform::Map(_) => val,
        Transform::Regex {
            pattern,
            match_val,
            nomatch_val,
            missing_pattern,
        } => {
            if *missing_pattern {
                record_transform_error(
                    false,
                    "TransformRegex() missing 1 required positional argument: 'expression'"
                        .to_string(),
                );
                return Value::String(nomatch_val.clone());
            }
            let Value::String(s) = val else {
                return Value::String(nomatch_val.clone());
            };
            if s.is_empty() || pattern.is_empty() {
                return Value::String(nomatch_val.clone());
            }
            // Upstream `TransformRegex` uses Python `re.match(r)` (start-anchored) and returns
            // `does_match or r` when matched.
            let anchored = format!("\\A(?:{pattern})");
            let matched = match regex::Regex::new(&anchored) {
                Ok(re) => re.is_match(&s),
                Err(e) => {
                    record_transform_error(false, format!("re.error: {e}"));
                    return Value::String(nomatch_val.clone());
                }
            };
            if matched {
                match match_val.as_deref() {
                    Some(m) if !m.is_empty() => Value::String(m.to_string()),
                    _ => Value::String(s),
                }
            } else {
                Value::String(nomatch_val.clone())
            }
        }
        Transform::Trailoff {
            limit,
            undefined,
            missing_limit,
            invalid_limit,
        } => {
            if *missing_limit {
                record_transform_error(
                    false,
                    "TransformTrailoff() missing 1 required positional argument: 'character_limit'"
                        .to_string(),
                );
                return Value::String(undefined.clone());
            }
            if *invalid_limit {
                return Value::String(undefined.clone());
            }
            match limit {
                Some(lim) if *lim > 3 => {
                    if val.is_null() {
                        record_transform_error(
                            false,
                            "object of type 'NoneType' has no len()".to_string(),
                        );
                        return Value::String(undefined.clone());
                    }
                    let s = scalar_to_string(&val);
                    let chars: Vec<char> = s.chars().collect();
                    let lim_u = *lim as usize;
                    if chars.len() < lim_u {
                        Value::String(s)
                    } else {
                        let prefix: String = chars[..lim_u - 3].iter().collect();
                        Value::String(format!("{prefix}..."))
                    }
                }
                _ => Value::String(undefined.clone()),
            }
        }
        Transform::Filter(expr) => {
            if is_python_falsy_val(&val) {
                return val;
            }
            match val {
                Value::Array(arr) => Value::Array(
                    arr.into_iter()
                        .filter(|el| crate::filter::matches_filter(el, expr))
                        .collect(),
                ),
                other => {
                    if crate::filter::matches_filter(&other, expr) {
                        other
                    } else {
                        Value::String(String::new())
                    }
                }
            }
        }
        Transform::Resolution {
            undefined,
            transpose,
        } => {
            if let Value::Object(map) = &val {
                let lower_map: Vec<(String, &String)> =
                    map.keys().map(|k| (k.to_ascii_lowercase(), k)).collect();
                let find_dim = |d: &str| -> Option<&Value> {
                    lower_map
                        .iter()
                        .find(|(lk, _)| lk == d)
                        .or_else(|| lower_map.iter().find(|(lk, _)| lk.contains(d)))
                        .and_then(|(_, orig)| map.get(*orig))
                        .filter(|v| !v.is_null())
                };
                const PAIRS: &[(&str, &str)] = &[
                    ("width", "height"),
                    ("screenx", "screeny"),
                    ("col", "row"),
                    ("col", "line"),
                    ("x", "y"),
                ];
                for &(nx, ny) in PAIRS {
                    if let (Some(vx), Some(vy)) = (find_dim(nx), find_dim(ny)) {
                        let sx = scalar_to_string(vx);
                        let sy = scalar_to_string(vy);
                        return Value::String(if *transpose {
                            format!("{sy} x {sx}")
                        } else {
                            format!("{sx} x {sy}")
                        });
                    }
                }
            }
            Value::String(undefined.clone())
        }
        Transform::Collection { undefined } => Value::String(undefined.clone()),
        Transform::Synthesize(schemas) => apply_synthesize_transform(&val, schemas),
        Transform::Color(patterns) => {
            for pat in patterns {
                if let Err(e) = regex::Regex::new(pat) {
                    record_transform_error(false, format!("re.error: {e}"));
                    break;
                }
            }
            Value::String(crate::py_str_value(&val))
        }
        Transform::Always | Transform::If(_) => val,
        Transform::Error(msg) => {
            let eff = msg.clone().unwrap_or_else(|| scalar_to_string(&val));
            record_transform_error(false, eff);
            Value::Null
        }
        Transform::Fatal(msg) => {
            let eff = msg.clone().unwrap_or_else(|| scalar_to_string(&val));
            record_transform_error(true, eff);
            Value::Null
        }
        Transform::Enum { undefined } => Value::String(undefined.clone()),
        Transform::Quota => {
            let usage = val.get("usage").and_then(|v| v.as_f64());
            let limit = val.get("limit").and_then(|v| v.as_f64());
            match (usage, limit) {
                (Some(u), Some(l)) => {
                    if u == (u as i64 as f64) && l == (l as i64 as f64) {
                        Value::String(format!("{}/{}", u as i64, l as i64))
                    } else {
                        Value::String(format!("{u:.2}/{l:.2}"))
                    }
                }
                _ => Value::String(String::new()),
            }
        }
    }
}

fn find_matching_paren(after_open: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in after_open.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn split_path_segments(path: &str) -> Vec<String> {
    split_path_segments_tagged(path)
        .into_iter()
        .map(|(s, _)| s)
        .collect()
}

fn split_path_segments_tagged(path: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_quoted = false;
    let mut in_quote: Option<char> = None;
    let mut bracket_depth = 0usize;
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = in_quote {
            if ch == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if ch == q {
                in_quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '\\' {
            if let Some(n) = chars.next() {
                cur.push(n);
            }
            continue;
        }
        match ch {
            '\'' | '"' if bracket_depth == 0 => {
                in_quote = Some(ch);
                cur_quoted = true;
            }
            '\'' | '"' => {
                cur.push(ch);
                let q = ch;
                while let Some(inner_ch) = chars.next() {
                    cur.push(inner_ch);
                    if inner_ch == '\\'
                        && let Some(esc) = chars.next()
                    {
                        cur.push(esc);
                    } else if inner_ch == q {
                        break;
                    }
                }
            }
            '[' => {
                bracket_depth += 1;
                cur.push(ch);
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                cur.push(ch);
            }
            '.' if bracket_depth == 0 => {
                out.push((std::mem::take(&mut cur), cur_quoted));
                cur_quoted = false;
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push((cur, cur_quoted));
    }
    out
}

pub fn lookup_single(res: &Value, path: &str) -> Option<Value> {
    if path.is_empty() || path == "." {
        return Some(res.clone());
    }
    let owned = split_path_segments_tagged(path);
    let segs: Vec<(&str, bool)> = owned.iter().map(|(s, q)| (s.as_str(), *q)).collect();
    lookup_segments(res, &segs)
}

fn extract_bracket_ops(seg: &str) -> (&str, Vec<&str>) {
    let Some(first_b) = seg.find('[') else {
        return (seg, Vec::new());
    };
    let field = &seg[..first_b];
    let mut ops = Vec::new();
    let mut rest = &seg[first_b..];
    while let Some(after_open) = rest.strip_prefix('[') {
        let mut in_q: Option<char> = None;
        let mut esc = false;
        let mut close_pos = None;
        for (i, c) in after_open.char_indices() {
            if let Some(q) = in_q {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == q {
                    in_q = None;
                }
                continue;
            }
            if c == '\'' || c == '"' {
                in_q = Some(c);
            } else if c == ']' {
                close_pos = Some(i);
                break;
            }
        }
        if let Some(cp) = close_pos {
            ops.push(&after_open[..cp]);
            rest = &after_open[cp + 1..];
        } else {
            ops.push(after_open);
            break;
        }
    }
    (field, ops)
}

pub(crate) fn get_matching_key<'a>(
    map: &'a serde_json::Map<String, Value>,
    seg: &str,
) -> Option<&'a str> {
    if let Some((k, _)) = map.get_key_value(seg) {
        return Some(k.as_str());
    }
    // Upstream `resource_property.ConvertToCamelCase` / `ConvertToSnakeCase`:
    // allow `snake_case` queries to match `camelCase` keys and vice versa.
    if seg.contains('_') {
        let mut camel = String::with_capacity(seg.len());
        let mut upper = false;
        for ch in seg.chars() {
            if ch == '_' {
                upper = !camel.is_empty();
            } else if upper {
                camel.push(ch.to_ascii_uppercase());
                upper = false;
            } else {
                camel.push(ch);
            }
        }
        if let Some((k, _)) = map.get_key_value(&camel) {
            return Some(k.as_str());
        }
    } else if seg.chars().any(|c| c.is_ascii_uppercase()) {
        let mut snake = String::with_capacity(seg.len() + 4);
        let chars: Vec<char> = seg.chars().collect();
        for (i, &ch) in chars.iter().enumerate() {
            if ch.is_ascii_uppercase() && i > 0 {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_lower)
                {
                    snake.push('_');
                }
            }
            snake.push(ch.to_ascii_lowercase());
        }
        if let Some((k, _)) = map.get_key_value(&snake) {
            return Some(k.as_str());
        }
    }
    None
}

fn apply_bracket_ops(target: &Value, ops: &[&str], rest: &[(&str, bool)]) -> Option<Value> {
    if ops.is_empty() {
        return lookup_segments(target, rest);
    }
    let idx_raw = ops[0].trim();
    let next_ops = &ops[1..];
    if idx_raw.is_empty() {
        match target {
            Value::Array(arr) => {
                if next_ops.is_empty() && rest.is_empty() {
                    return Some(Value::Array(arr.clone()));
                }
                let collected: Vec<Value> = arr
                    .iter()
                    .filter_map(|elem| apply_bracket_ops(elem, next_ops, rest))
                    .collect();
                return if collected.is_empty() {
                    None
                } else {
                    Some(Value::Array(collected))
                };
            }
            Value::Object(map) => {
                if next_ops.is_empty() && rest.is_empty() {
                    return Some(Value::Object(map.clone()));
                }
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let collected: Vec<Value> = keys
                    .into_iter()
                    .filter_map(|k| apply_bracket_ops(&map[k], next_ops, rest))
                    .collect();
                return if collected.is_empty() {
                    None
                } else {
                    Some(Value::Array(collected))
                };
            }
            _ => return None,
        }
    }
    let is_quoted_key =
        (idx_raw.starts_with('\'') && idx_raw.ends_with('\'') && idx_raw.len() >= 2)
            || (idx_raw.starts_with('"') && idx_raw.ends_with('"') && idx_raw.len() >= 2);
    if !is_quoted_key && let Ok(idx) = idx_raw.parse::<isize>() {
        // Unquoted integer index `[0]` indexes arrays and strings (never object key `"0"`).
        match target {
            Value::Array(arr) => {
                let resolved = if idx < 0 {
                    let p = arr.len() as isize + idx;
                    if p < 0 {
                        return None;
                    }
                    p as usize
                } else {
                    idx as usize
                };
                let elem = arr.get(resolved)?;
                return apply_bracket_ops(elem, next_ops, rest);
            }
            Value::String(s) => {
                let chars: Vec<char> = s.chars().collect();
                let resolved = if idx < 0 {
                    let p = chars.len() as isize + idx;
                    if p < 0 {
                        return None;
                    }
                    p as usize
                } else {
                    idx as usize
                };
                let ch = *chars.get(resolved)?;
                return apply_bracket_ops(&Value::String(ch.to_string()), next_ops, rest);
            }
            _ => return None,
        }
    }
    let map_key = unquote_unescape(idx_raw);
    if let Value::Object(map) = target {
        let matched_k = get_matching_key(map, &map_key)?;
        let val = map.get(matched_k)?;
        return apply_bracket_ops(val, next_ops, rest);
    }
    None
}

fn lookup_segments(current: &Value, segs: &[(&str, bool)]) -> Option<Value> {
    if segs.is_empty() {
        return Some(current.clone());
    }
    let (seg, was_quoted) = segs[0];
    let rest = &segs[1..];
    if !was_quoted && seg.contains('[') {
        let (field, ops) = extract_bracket_ops(seg);
        let target = if !field.is_empty() {
            match current {
                Value::Object(map) => {
                    let matched_k = get_matching_key(map, field)?;
                    map.get(matched_k)?
                }
                Value::Array(arr) => {
                    let mut collected = Vec::new();
                    for item in arr {
                        if let Some(v) = lookup_segments(item, segs) {
                            collected.push(v);
                        }
                    }
                    return if collected.is_empty() {
                        None
                    } else {
                        Some(Value::Array(collected))
                    };
                }
                _ => return None,
            }
        } else {
            current
        };
        return apply_bracket_ops(target, &ops, rest);
    }

    match current {
        Value::Object(map) => {
            let matched_k = get_matching_key(map, seg)?;
            let next = map.get(matched_k)?;
            lookup_segments(next, rest)
        }
        Value::Array(arr) => {
            // Support keyed lookup like `quotas.metric.CPUS` where an array of objects
            // is indexed by matching `item[seg] == segs[1]`.
            if segs.len() >= 2
                && let Some(matched) = arr.iter().find(|item| {
                    item.as_object()
                        .and_then(|m| get_matching_key(m, seg).and_then(|k| m.get(k)))
                        .and_then(|v| v.as_str())
                        == Some(segs[1].0)
                })
            {
                return lookup_segments(matched, &segs[2..]);
            }
            // Recursively map ALL remaining segments over every element of the array!
            let collected: Vec<Value> = arr
                .iter()
                .filter_map(|item| lookup_segments(item, segs))
                .collect();
            if collected.is_empty() {
                None
            } else {
                Some(Value::Array(collected))
            }
        }
        _ => None,
    }
}

fn flatten_nested_values(val: Value, out: &mut Vec<Value>) {
    match val {
        Value::Array(arr) => {
            for elem in arr {
                flatten_nested_values(elem, out);
            }
        }
        other => out.push(other),
    }
}

pub fn lookup_values(res: &Value, path: &str) -> Vec<Value> {
    match lookup_single(res, path) {
        None => vec![],
        Some(v) => {
            let mut out = Vec::new();
            flatten_nested_values(v, &mut out);
            out
        }
    }
}

/// Format a floating-point number identically to upstream `resource_transform.TransformFloat`
/// (default `precision=6, spec=None`), used by `yaml`, `value`, `csv`, `table`, and `flattened`.
pub fn format_default_float(f: f64) -> String {
    if !f.is_finite() {
        return f.to_string();
    }
    let repr = format_sig_figs(f, 6);
    if let Some(idx) = repr.find("e+")
        && let Ok(exp) = repr[idx + 2..].parse::<i32>()
        && exp < 9
    {
        format!("{f:.1}")
    } else if !repr.contains('.') && !repr.contains('e') {
        format!("{repr}.0")
    } else {
        repr
    }
}

pub fn scalar_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                n.to_string()
            } else if let Some(f) = n.as_f64() {
                format_default_float(f)
            } else {
                n.to_string()
            }
        }
        Value::String(s) => {
            if let Some((_, bytes)) = decode_py_bytes_sentinel(s) {
                String::from_utf8_lossy(&bytes).into_owned()
            } else {
                s.clone()
            }
        }
        Value::Array(arr) => arr
            .iter()
            .map(scalar_to_string)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| format!("{k}={}", scalar_to_string(v)))
            .collect::<Vec<_>>()
            .join(";"),
    }
}

pub fn key_to_header(key: &str) -> String {
    let segs = split_path_segments(key);
    let last_owned = segs.last().cloned().unwrap_or_else(|| key.to_string());
    let clean = last_owned.split('[').next().unwrap_or(&last_owned);
    // Convert camelCase and acronym transitions (e.g. `HTTPServer` -> `HTTP_SERVER`) to UPPER_SNAKE_CASE
    let chars: Vec<char> = clean.chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                out.push('_');
            }
        }
        out.push(ch.to_ascii_uppercase());
    }
    out
}

pub fn split_top_level(input: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;

    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = in_quote {
            cur.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            if let Some(&nc) = chars.peek()
                && matches!(nc, '\\' | '"' | '\'')
            {
                cur.push(chars.next().unwrap());
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                in_quote = Some(ch);
                cur.push(ch);
            }
            '(' | '[' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            c if c == delim && depth == 0 => {
                out.push(cur);
                cur = String::new();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub(crate) fn unquote(s: &str) -> &str {
    let s = s.trim();
    if (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
        || (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Strip quotes (including mid-token/adjacent quotes like `a"b"c`) and unescape `\\`, `\"`, `\'`
/// while preserving regex backreferences (`\1`, `\2`, `\d`) verbatim, matching upstream
/// `resource_lex.py:440-459`.
pub(crate) fn unquote_unescape(s: &str) -> String {
    let s = s.trim();
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    let mut in_quote: Option<char> = None;
    while let Some(c) = chars.next() {
        if let Some(q) = in_quote {
            if c == '\\' {
                if let Some(next_c) = chars.next() {
                    if next_c == q || next_c == '\\' {
                        out.push(next_c);
                    } else {
                        out.push('\\');
                        out.push(next_c);
                    }
                } else {
                    out.push('\\');
                }
            } else if c == q {
                in_quote = None;
            } else {
                out.push(c);
            }
        } else if c == '"' || c == '\'' {
            in_quote = Some(c);
        } else if c == '\\' {
            if let Some(next_c) = chars.next() {
                if matches!(next_c, '\\' | '"' | '\'') {
                    out.push(next_c);
                } else {
                    out.push('\\');
                    out.push(next_c);
                }
            } else {
                out.push('\\');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Translate Python `re.sub` replacement syntax (`\1`..`\9`, `\g<1>`, `\\`) into Rust `regex`
/// replacement syntax (`${1}`, `${name}`, literal `$` escaped as `$$`).
fn translate_py_re_replacement(rep: &str) -> String {
    let mut out = String::with_capacity(rep.len() + 8);
    let mut chars = rep.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            out.push_str("$$");
        } else if ch == '\\' {
            match chars.peek().copied() {
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('0') => {
                    // Python `re.sub`: `\0` (and octal `\000`) is a NUL / octal character escape,
                    // NOT group 0 (which is `\g<0>`).
                    let mut oct = String::new();
                    while let Some(nd) = chars.peek().copied() {
                        if ('0'..='7').contains(&nd) && oct.len() < 3 {
                            oct.push(nd);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if let Ok(code) = u32::from_str_radix(&oct, 8)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                Some(d) if d.is_ascii_digit() => {
                    let mut num = String::new();
                    while let Some(nd) = chars.peek().copied() {
                        if nd.is_ascii_digit() && num.len() < 2 {
                            num.push(nd);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    out.push_str(&format!("${{{num}}}"));
                }
                Some('g') => {
                    chars.next();
                    if chars.peek() == Some(&'<') {
                        chars.next();
                        let mut grp = String::new();
                        for gc in chars.by_ref() {
                            if gc == '>' {
                                break;
                            }
                            grp.push(gc);
                        }
                        out.push_str(&format!("${{{grp}}}"));
                    } else {
                        out.push_str("\\g");
                    }
                }
                Some(other) => {
                    chars.next();
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Format a finite float using Python's exact `%.<p>g` general significant-figures notation
/// (rounding to `p` sig-figs BEFORE selecting fixed vs scientific notation so exponent-boundary
/// rounding like `999999.9` and `0.00009999999` matches C/Python `printf("%.6g")` identically).
/// Python empty float format spec `'{:.{sig}}'` (used by `TransformFloat`): switches to
/// scientific notation at `exp >= sig - 1` or `exp < -4` (whereas `g` switches at `exp >= sig`).
fn format_py_empty_float(f: f64, sig: usize) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let p = sig.max(1);
    let frac_sci = p - 1;
    let raw_sci = format!("{f:.frac_sci$e}");
    let Some((mant, epart)) = raw_sci.split_once('e') else {
        return raw_sci;
    };
    let e_num: i32 = epart.parse().unwrap_or(0);
    if e_num >= -4 && e_num < (p as i32) - 1 {
        let frac = ((p as i32) - 1 - e_num).max(0) as usize;
        let s = format!("{f:.frac$}");
        if s.contains('.') {
            let trimmed = s.trim_end_matches('0');
            if trimmed.ends_with('.') {
                format!("{trimmed}0")
            } else {
                trimmed.to_string()
            }
        } else {
            format!("{s}.0")
        }
    } else {
        let clean_mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        let sign = if e_num < 0 { '-' } else { '+' };
        format!("{clean_mant}e{sign}{:02}", e_num.abs())
    }
}

fn format_sig_figs(f: f64, sig: usize) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let p = sig.max(1);
    let frac_sci = p - 1;
    let raw_sci = format!("{f:.frac_sci$e}");
    let Some((mant, epart)) = raw_sci.split_once('e') else {
        return raw_sci;
    };
    let e_num: i32 = epart.parse().unwrap_or(0);
    if e_num >= -4 && e_num < (p as i32) {
        let frac = ((p as i32) - 1 - e_num).max(0) as usize;
        let s = format!("{f:.frac$}");
        if s.contains('.') {
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            if trimmed == "-0" && !f.is_sign_negative() {
                "0".to_string()
            } else {
                trimmed.to_string()
            }
        } else if s == "-0" && !f.is_sign_negative() {
            "0".to_string()
        } else {
            s
        }
    } else {
        let mant_clean = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        let sign = if e_num < 0 { '-' } else { '+' };
        format!("{mant_clean}e{sign}{:02}", e_num.abs())
    }
}

fn parse_tz_offset(s: &str) -> Option<chrono::FixedOffset> {
    let sign: i32 = if s.starts_with('-') { -1 } else { 1 };
    let rest = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    if !rest.is_ascii() {
        return None;
    }
    let (h, m): (i32, i32) = if let Some((hs, ms)) = rest.split_once(':') {
        if hs.is_empty()
            || ms.is_empty()
            || !hs.bytes().all(|b| b.is_ascii_digit())
            || !ms.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        (hs.parse::<i32>().ok()?, ms.parse::<i32>().ok()?)
    } else if rest.len() == 4 && rest.bytes().all(|b| b.is_ascii_digit()) {
        (
            rest[..2].parse::<i32>().ok()?,
            rest[2..].parse::<i32>().ok()?,
        )
    } else if !rest.is_empty() && rest.len() <= 2 && rest.bytes().all(|b| b.is_ascii_digit()) {
        (rest.parse::<i32>().ok()?, 0)
    } else {
        return None;
    };
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) {
        return None;
    }
    let secs = h
        .checked_mul(3600)?
        .checked_add(m.checked_mul(60)?)?
        .checked_mul(sign)?;
    chrono::FixedOffset::east_opt(secs)
}

fn url_unquote_simple(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve an IANA timezone name (e.g. `America/New_York`) at a given Unix timestamp
/// by parsing the standard TZif file under `$TZDIR`, `/etc/zoneinfo`, or `/usr/share/zoneinfo`.
fn resolve_local_tz_abbr(unix_secs: i64) -> Option<String> {
    if let Ok(tz_env) = std::env::var("TZ") {
        let tz_clean = tz_env.trim().trim_start_matches(':');
        if !tz_clean.is_empty() {
            if tz_clean.eq_ignore_ascii_case("UTC") || tz_clean.eq_ignore_ascii_case("GMT") {
                return Some(tz_clean.to_ascii_uppercase());
            }
            if tz_clean.starts_with('/') {
                if let Ok(data) = std::fs::read(tz_clean)
                    && let Some((_, abbr)) = parse_tzif_offset_and_abbr(&data, unix_secs)
                {
                    return abbr;
                }
            } else if let Some((_, abbr)) = resolve_iana_tz_offset_and_abbr(tz_clean, unix_secs) {
                return abbr;
            }
        }
    }
    if let Ok(data) = std::fs::read("/etc/localtime")
        && let Some((_, abbr)) = parse_tzif_offset_and_abbr(&data, unix_secs)
    {
        return abbr;
    }
    None
}

fn resolve_iana_tz_offset_and_abbr(
    tz_name: &str,
    unix_secs: i64,
) -> Option<(chrono::FixedOffset, Option<String>)> {
    if tz_name.is_empty() || tz_name.contains("..") || tz_name.starts_with('/') {
        return None;
    }
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(tzdir) = std::env::var("TZDIR")
        && !tzdir.is_empty()
    {
        dirs.push(std::path::PathBuf::from(tzdir));
    }
    dirs.push(std::path::PathBuf::from("/etc/zoneinfo"));
    dirs.push(std::path::PathBuf::from("/usr/share/zoneinfo"));
    let data = dirs
        .into_iter()
        .find_map(|d| std::fs::read(d.join(tz_name)).ok())?;
    parse_tzif_offset_and_abbr(&data, unix_secs)
}

fn parse_tzif_offset_and_abbr(
    data: &[u8],
    unix_secs: i64,
) -> Option<(chrono::FixedOffset, Option<String>)> {
    if data.len() < 44 || &data[0..4] != b"TZif" {
        return None;
    }
    let version = data[4];
    let read_u32 = |off: usize| -> Option<usize> {
        let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(b) as usize)
    };
    let read_i32 = |off: usize| -> Option<i32> {
        let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
        Some(i32::from_be_bytes(b))
    };
    let read_i64 = |off: usize| -> Option<i64> {
        let b: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
        Some(i64::from_be_bytes(b))
    };

    let (hdr_off, is_64) = if version == b'2' || version == b'3' {
        let isutcnt = read_u32(20)?;
        let isstdcnt = read_u32(24)?;
        let leapcnt = read_u32(28)?;
        let timecnt = read_u32(32)?;
        let typecnt = read_u32(36)?;
        let charcnt = read_u32(40)?;
        let v1_body = timecnt * 5 + typecnt * 6 + charcnt + leapcnt * 8 + isstdcnt + isutcnt;
        let v2_off = 44 + v1_body;
        if data.get(v2_off..v2_off + 4) == Some(b"TZif") {
            (v2_off, true)
        } else {
            (0, false)
        }
    } else {
        (0, false)
    };

    let timecnt = read_u32(hdr_off + 32)?;
    let typecnt = read_u32(hdr_off + 36)?;
    let charcnt = read_u32(hdr_off + 40)?;
    let body = hdr_off + 44;
    let t_size = if is_64 { 8 } else { 4 };
    let times_end = body + timecnt * t_size;
    let indices_end = times_end + timecnt;
    let ttinfos_start = indices_end;
    let abbrs_start = ttinfos_start + typecnt * 6;
    if abbrs_start + charcnt > data.len() || typecnt == 0 {
        return None;
    }

    let mut chosen_type: usize = 0;
    if timecnt > 0 {
        // Binary search for largest transition time <= unix_secs
        let mut lo = 0usize;
        let mut hi = timecnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let t = if is_64 {
                read_i64(body + mid * 8)?
            } else {
                read_i32(body + mid * 4)? as i64
            };
            if t <= unix_secs {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo > 0 {
            chosen_type = *data.get(times_end + lo - 1)? as usize;
        }
    }
    if chosen_type >= typecnt {
        chosen_type = 0;
    }
    let utoff = read_i32(ttinfos_start + chosen_type * 6)?;
    let abbr_idx = *data.get(ttinfos_start + chosen_type * 6 + 5)? as usize;
    let abbr = if abbr_idx < charcnt {
        let slice = &data[abbrs_start + abbr_idx..abbrs_start + charcnt];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let s = String::from_utf8_lossy(&slice[..end]).into_owned();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };
    Some((chrono::FixedOffset::east_opt(utoff)?, abbr))
}

fn format_date_value(
    val: &Value,
    format: Option<&str>,
    tz: Option<&str>,
    tz_default: Option<&str>,
    unit: f64,
    undefined: &str,
) -> Value {
    // Support structured datetime dicts: `{datetime: ...}` or any >=3 fields among
    // `(year, month, day, hour/hours, minute/minutes, second/seconds)` (upstream `_FormatFromParts`).
    let owned_dict_str: Option<String> = if let Value::Object(map) = val {
        if let Some(ds) = map.get("datetime").and_then(|v| v.as_str()) {
            Some(ds.to_string())
        } else {
            let y_opt = map.get("year").and_then(|v| v.as_i64());
            let m_opt = map.get("month").and_then(|v| v.as_u64());
            let d_opt = map.get("day").and_then(|v| v.as_u64());
            let hh_opt = map
                .get("hours")
                .or_else(|| map.get("hour"))
                .and_then(|v| v.as_u64());
            let mm_opt = map
                .get("minutes")
                .or_else(|| map.get("minute"))
                .and_then(|v| v.as_u64());
            let ss_opt = map
                .get("seconds")
                .or_else(|| map.get("second"))
                .and_then(|v| v.as_u64());
            let present_count = [
                y_opt.is_some(),
                m_opt.is_some(),
                d_opt.is_some(),
                hh_opt.is_some(),
                mm_opt.is_some(),
                ss_opt.is_some(),
            ]
            .into_iter()
            .filter(|&b| b)
            .count();
            if present_count >= 3 {
                use chrono::{Datelike, Timelike};
                let now_local = chrono::Local::now();
                let y = y_opt.unwrap_or_else(|| now_local.year() as i64);
                let m = m_opt.unwrap_or_else(|| now_local.month() as u64);
                let d = d_opt.unwrap_or_else(|| now_local.day() as u64);
                let hh = hh_opt.unwrap_or_else(|| now_local.hour() as u64);
                let mm = mm_opt.unwrap_or_else(|| now_local.minute() as u64);
                let ss = ss_opt.unwrap_or_else(|| now_local.second() as u64);
                let ms = map
                    .get("milliseconds")
                    .or_else(|| map.get("millisecond"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let us = map
                    .get("microseconds")
                    .or_else(|| map.get("microsecond"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let ns = map
                    .get("nanoseconds")
                    .or_else(|| map.get("nanosecond"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let total_us = ms * 1000 + us + ns / 1000;
                let base = if total_us > 0 {
                    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{total_us:06}")
                } else {
                    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
                };
                if let Some(tz_off) = map
                    .get("utcOffset")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    Some(format!("{base}{tz_off}"))
                } else {
                    Some(base)
                }
            } else {
                None
            }
        }
    } else {
        None
    };
    let s = owned_dict_str.unwrap_or_else(|| match val {
        Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
        _ => scalar_to_string(val),
    });
    if s.is_empty() {
        return Value::String(undefined.to_string());
    }
    let mut parsed_tz_abbr: Option<String> = None;
    let (parsed_dt, is_numeric): (Option<chrono::DateTime<chrono::FixedOffset>>, bool) =
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s) {
            if dt.offset().local_minus_utc() == 0 && (s.ends_with('Z') || s.ends_with('z')) {
                parsed_tz_abbr = Some("UTC".to_string());
            }
            (Some(dt), false)
        } else if let Some(dt) = [
            "%Y-%m-%dT%H:%M:%S%.f%z",
            "%Y-%m-%d %H:%M:%S%.f%z",
            "%Y-%m-%dT%H:%M:%S%z",
            "%Y-%m-%d %H:%M:%S%z",
        ]
        .iter()
        .find_map(|f| chrono::DateTime::parse_from_str(s.trim(), f).ok())
        {
            (Some(dt), false)
        } else if let Some(ndt) = [
            "%Y-%m-%dT%H:%M:%S%.f",
            "%Y-%m-%d %H:%M:%S%.f",
            "%Y-%m-%dT%H:%M:%S",
            "%Y-%m-%d %H:%M:%S",
            "%Y-%m-%dT%H:%M",
            "%Y-%m-%d %H:%M",
        ]
        .iter()
        .find_map(|f| chrono::NaiveDateTime::parse_from_str(s.trim(), f).ok())
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        }) {
            use chrono::TimeZone;
            let dt = match tz_default.map(str::trim) {
                Some(z)
                    if z.eq_ignore_ascii_case("UTC")
                        || z.eq_ignore_ascii_case("Z")
                        || z.eq_ignore_ascii_case("GMT") =>
                {
                    parsed_tz_abbr = Some(if z.eq_ignore_ascii_case("GMT") {
                        "GMT".to_string()
                    } else {
                        "UTC".to_string()
                    });
                    Some(ndt.and_utc().fixed_offset())
                }
                Some(z) if z.starts_with('+') || z.starts_with('-') => parse_tz_offset(z)
                    .and_then(|off| off.from_local_datetime(&ndt).earliest())
                    .or_else(|| Some(ndt.and_utc().fixed_offset())),
                Some(z) if !z.is_empty() && !z.eq_ignore_ascii_case("LOCAL") => {
                    resolve_iana_tz_offset_and_abbr(z, ndt.and_utc().timestamp())
                        .and_then(|(off, abbr)| {
                            parsed_tz_abbr = abbr;
                            off.from_local_datetime(&ndt).earliest()
                        })
                        .or_else(|| {
                            chrono::Local
                                .from_local_datetime(&ndt)
                                .earliest()
                                .map(|l| l.fixed_offset())
                        })
                        .or_else(|| Some(ndt.and_utc().fixed_offset()))
                }
                _ => {
                    let loc = chrono::Local.from_local_datetime(&ndt).earliest();
                    if let Some(l) = loc {
                        parsed_tz_abbr = resolve_local_tz_abbr(l.timestamp());
                        Some(l.fixed_offset())
                    } else {
                        Some(ndt.and_utc().fixed_offset())
                    }
                }
            };
            (dt, false)
        } else if let Some(raw_num) = s.trim().parse::<f64>().ok().filter(|x| x.is_finite()) {
            if unit == 0.0 {
                record_transform_error(false, "float division by zero".to_string());
                return Value::String(undefined.to_string());
            }
            let epoch_f = raw_num / unit;
            let mut secs = epoch_f.floor() as i64;
            let mut nanos = ((epoch_f - epoch_f.floor()) * 1e9).round() as u32;
            if nanos >= 1_000_000_000 {
                secs = secs.saturating_add(1);
                nanos = 0;
            }
            let dt = chrono::DateTime::from_timestamp(secs, nanos).map(|utc| utc.fixed_offset());
            (dt, true)
        } else {
            (None, false)
        };
    if let Some(dt) = parsed_dt {
        // Upstream `TransformDate`: numeric timestamps use ONLY `tz_default` (and are naive local
        // with empty `%Oz`/`%Ez`/`%z` when `tz_default` is None).
        let is_naive = is_numeric && tz_default.is_none();
        let effective_tz = if is_numeric {
            tz_default.or(Some("LOCAL"))
        } else {
            tz
        };
        let mut tz_abbr = parsed_tz_abbr;
        let dt_fixed = match effective_tz.map(str::trim) {
            Some(z)
                if z.eq_ignore_ascii_case("UTC")
                    || z.eq_ignore_ascii_case("Z")
                    || z.eq_ignore_ascii_case("GMT") =>
            {
                tz_abbr = Some(if z.eq_ignore_ascii_case("GMT") {
                    "GMT".to_string()
                } else {
                    "UTC".to_string()
                });
                dt.with_timezone(&chrono::FixedOffset::east_opt(0).unwrap())
            }
            Some(z) if z.eq_ignore_ascii_case("LOCAL") => {
                let loc = dt.with_timezone(&chrono::Local);
                tz_abbr = resolve_local_tz_abbr(loc.timestamp())
                    .or_else(|| Some(loc.format("%Z").to_string()));
                loc.fixed_offset()
            }
            Some(z) if z.starts_with('+') || z.starts_with('-') => {
                tz_abbr = None;
                parse_tz_offset(z)
                    .map(|off| dt.with_timezone(&off))
                    .unwrap_or(dt)
            }
            Some(z) if !z.is_empty() => resolve_iana_tz_offset_and_abbr(z, dt.timestamp())
                .map(|(off, abbr)| {
                    tz_abbr = abbr;
                    dt.with_timezone(&off)
                })
                .unwrap_or(dt),
            _ => dt,
        };
        let raw_fmt = format.unwrap_or("%Y-%m-%dT%H:%M:%S");
        let expanded_base = if is_naive {
            raw_fmt
                .replace("%Ez", "")
                .replace("%Oz", "")
                .replace("%:z", "")
                .replace("%z", "")
                .replace("%Z", "")
        } else {
            let offset_secs = dt_fixed.offset().local_minus_utc();
            let ez_repl = if offset_secs == 0 { "Z" } else { "%:z" };
            let mut f = raw_fmt.replace("%Ez", ez_repl).replace("%Oz", "%:z");
            if let Some(ref abbr) = tz_abbr {
                f = f.replace("%Z", &abbr.replace('%', "%%"));
            }
            f
        };
        // Upstream `times.FormatDateTime`: `%f` is 6-digit microseconds, and `%[1-9]f` rounds
        // microseconds half-up (clamping all-9 overflow to `10^d - 1`).
        let expanded_fmt = {
            use chrono::Timelike;
            let micros = (dt_fixed.nanosecond() / 1_000).min(999_999);
            let mut out = String::with_capacity(expanded_base.len() + 8);
            let mut it = expanded_base.chars().peekable();
            while let Some(c) = it.next() {
                if c != '%' {
                    out.push(c);
                    continue;
                }
                match it.peek().copied() {
                    Some('%') => {
                        it.next();
                        out.push_str("%%");
                    }
                    Some('f') => {
                        it.next();
                        out.push_str(&format!("{micros:06}"));
                    }
                    Some(d) if ('1'..='9').contains(&d) => {
                        let mut clone_it = it.clone();
                        clone_it.next();
                        if clone_it.peek() == Some(&'f') {
                            it.next();
                            it.next();
                            let width = (d as u32 - '0' as u32) as usize;
                            let frac = if width < 6 {
                                let div = 10u32.pow((6 - width) as u32);
                                let max_v = 10u32.pow(width as u32) - 1;
                                let rounded = ((micros + div / 2) / div).min(max_v);
                                format!("{rounded:0width$}")
                            } else if width == 6 {
                                format!("{micros:06}")
                            } else {
                                let pad = width - 6;
                                format!("{micros:06}{}", "0".repeat(pad))
                            };
                            out.push_str(&frac);
                        } else {
                            out.push('%');
                        }
                    }
                    _ => out.push('%'),
                }
            }
            out
        };
        let mut formatted = String::new();
        if std::fmt::Write::write_fmt(
            &mut formatted,
            format_args!("{}", dt_fixed.format(&expanded_fmt)),
        )
        .is_ok()
        {
            Value::String(formatted)
        } else {
            // Python `strftime` renders unknown `%X` directives and trailing `%` literally
            // instead of failing the entire format string.
            let mut safe = String::new();
            let mut chars = expanded_fmt.chars().peekable();
            while let Some(c) = chars.next() {
                if c != '%' {
                    safe.push(c);
                    continue;
                }
                let Some(next) = chars.next() else {
                    safe.push('%');
                    break;
                };
                if next == '%' {
                    safe.push('%');
                    continue;
                }
                let mut spec = format!("%{next}");
                if matches!(next, '-' | '_' | '0' | ':' | '#' | 'E' | 'O')
                    && let Some(n2) = chars.next()
                {
                    spec.push(n2);
                }
                let mut piece = String::new();
                if std::fmt::Write::write_fmt(
                    &mut piece,
                    format_args!("{}", dt_fixed.format(&spec)),
                )
                .is_ok()
                {
                    safe.push_str(&piece);
                } else {
                    safe.push_str(&spec);
                }
            }
            Value::String(safe)
        }
    } else {
        Value::String(undefined.to_string())
    }
}

/// Parse a gcloud duration (numeric seconds, suffixed `1h30m5s`, or ISO-8601 `PT1H30M`)
/// and format as canonical ISO-8601 duration (e.g. `PT1H1M1S`, `P1D`, `P0`).
fn format_iso_duration(
    raw: &str,
    max_parts: usize,
    precision: usize,
    calendar: bool,
    unit_divisor: Option<f64>,
) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let (mut neg, body) = if let Some(rest) = t.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = t.strip_prefix('+') {
        (false, rest)
    } else {
        (false, t)
    };
    let mut iso_direct_years: u64 = 0;
    let mut iso_direct_months: u64 = 0;
    let mut iso_direct_days: u64 = 0;
    let mut use_iso_calendar = false;
    let (total_secs, is_numeric_input, mut has_calendar_days): (f64, bool, bool) = if let Ok(v) =
        body.parse::<f64>()
        && v.is_finite()
        && v >= 0.0
    {
        match unit_divisor {
            None => (v, true, true),
            Some(u) => {
                if u == 0.0 {
                    return None;
                }
                // Match upstream `resource_transform.py:404-420`:
                // `seconds = float(r) / float(unit)`; then `ParseDuration(f'PT{seconds}S', calendar=calendar)`.
                // Negative `seconds` fails `PT-..S`, and `ParseDuration(r, default_suffix=None)`
                // rejects bare numbers, so return `None` to fall through to `ParseDateTime(r)`.
                let signed_v = if neg { -v } else { v };
                let scaled = signed_v / u;
                if scaled >= 0.0 {
                    neg = false;
                    (scaled, true, true)
                } else {
                    return None;
                }
            }
        }
    } else {
        let s_up = body.to_ascii_uppercase();
        let mut rem = s_up.as_str();
        let is_iso = if let Some(after_p) = rem.strip_prefix('P') {
            rem = after_p;
            true
        } else {
            false
        };
        let mut in_time = !is_iso;
        let mut secs = 0.0f64;
        let mut c_years = 0.0f64;
        let mut c_months = 0.0f64;
        let mut c_days = 0.0f64;
        let mut time_secs = 0.0f64;
        let mut saw_part = false;
        let mut saw_calendar = false;
        while !rem.is_empty() {
            if is_iso
                && !in_time
                && let Some(after_t) = rem.strip_prefix('T')
            {
                in_time = true;
                rem = after_t;
                continue;
            }
            let num_end = rem
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rem.len());
            if num_end == 0 || num_end == rem.len() {
                return None;
            }
            let num: f64 = rem[..num_end].parse().ok()?;
            if !num.is_finite() || num < 0.0 {
                return None;
            }
            rem = &rem[num_end..];
            let (unit_secs, advance) = if rem.starts_with("MS") {
                time_secs += num * 0.001;
                (0.001, 2)
            } else {
                let ch = rem.chars().next()?;
                let mult = match ch {
                    'Y' => {
                        saw_calendar = true;
                        c_years += num;
                        365.2422 * 86_400.0
                    }
                    'W' => {
                        saw_calendar = true;
                        c_days += num * 7.0;
                        7.0 * 86_400.0
                    }
                    'D' => {
                        saw_calendar = true;
                        c_days += num;
                        86_400.0
                    }
                    'H' => {
                        time_secs += num * 3600.0;
                        3600.0
                    }
                    'M' if in_time => {
                        time_secs += num * 60.0;
                        60.0
                    }
                    'M' => {
                        saw_calendar = true;
                        c_months += num;
                        30.43685 * 86_400.0
                    }
                    'S' => {
                        time_secs += num;
                        1.0
                    }
                    _ => return None,
                };
                (mult, 1)
            };
            secs += num * unit_secs;
            rem = &rem[advance..];
            saw_part = true;
        }
        if !saw_part {
            return None;
        }
        if is_iso && (c_years > 0.0 || c_months > 0.0) {
            use_iso_calendar = true;
            let whole_y = c_years.trunc();
            let frac_y_months = (c_years - whole_y) * 12.0;
            let tot_m = c_months + frac_y_months;
            let whole_m = tot_m.trunc();
            let extra_y = (whole_m / 12.0).floor();
            iso_direct_years = (whole_y + extra_y) as u64;
            iso_direct_months = (whole_m - extra_y * 12.0) as u64;
            let rem_days = c_days + (tot_m - whole_m) * 30.43685;
            let whole_d = rem_days.floor();
            iso_direct_days = whole_d as u64;
            let rem_time = time_secs + (rem_days - whole_d) * 86_400.0;
            (rem_time, false, true)
        } else {
            (secs, false, saw_calendar)
        }
    };
    if use_iso_calendar {
        let whole_t = total_secs.floor() as u64;
        let frac_t = total_secs - (whole_t as f64);
        let mut yrs = iso_direct_years;
        let mut mos = iso_direct_months;
        let mut days = iso_direct_days + (whole_t / 86_400);
        let rem_d = whole_t % 86_400;
        let mut hours = rem_d / 3600;
        let rem_h = rem_d % 3600;
        let mut mins = rem_h / 60;
        let mut secs = rem_h % 60;
        let mut frac = frac_t;
        let zero_rounded_secs = {
            let s_val = (secs as f64) + frac;
            let f_str = format!("{s_val:.precision$}");
            let t = f_str.trim_end_matches('0').trim_end_matches('.');
            t.is_empty() || t == "0"
        };
        if yrs == 0 && mos == 0 && days == 0 && hours == 0 && mins == 0 && zero_rounded_secs {
            return Some("P0".to_string());
        }
        // Match `iso_duration.py:340-409`: once any component is shown, EVERY subsequent slot
        // in `[years, months, days, hours, mins, secs]` increments `count` (even if 0).
        // Upstream adds remaining fractional time into the last shown unit and formats with
        // IEEE-754 round-half-to-even WITHOUT carrying into higher units.
        if max_parts > 0 {
            let present_flags: [bool; 6] = [
                yrs > 0,
                mos > 0,
                days > 0,
                hours > 0,
                mins > 0,
                !zero_rounded_secs,
            ];
            if let Some(first_nz) = present_flags.iter().position(|&p| p) {
                let last_idx = (first_nz + max_parts - 1).min(5);
                let tail_secs = |from: usize| -> f64 {
                    let mut s = 0.0;
                    if from <= 1 {
                        s += (mos as f64) * 30.43685 * 86_400.0;
                    }
                    if from <= 2 {
                        s += (days as f64) * 86_400.0;
                    }
                    if from <= 3 {
                        s += (hours as f64) * 3600.0;
                    }
                    if from <= 4 {
                        s += (mins as f64) * 60.0;
                    }
                    if from <= 5 {
                        s += (secs as f64) + frac;
                    }
                    s
                };
                let round_half_even_add = |cur: u64, rem: f64, unit_s: f64| -> u64 {
                    let v = (cur as f64) + rem / unit_s;
                    format!("{v:.0}").parse::<u64>().unwrap_or(cur)
                };
                match last_idx {
                    0 => {
                        yrs = round_half_even_add(yrs, tail_secs(1), 365.2422 * 86_400.0);
                        mos = 0;
                        days = 0;
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        frac = 0.0;
                    }
                    1 => {
                        if mos > 0 {
                            mos = round_half_even_add(mos, tail_secs(2), 30.43685 * 86_400.0);
                        }
                        days = 0;
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        frac = 0.0;
                    }
                    2 => {
                        if days > 0 {
                            days = round_half_even_add(days, tail_secs(3), 86_400.0);
                        }
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        frac = 0.0;
                    }
                    3 => {
                        if hours > 0 {
                            hours = round_half_even_add(hours, tail_secs(4), 3600.0);
                        }
                        mins = 0;
                        secs = 0;
                        frac = 0.0;
                    }
                    4 => {
                        if mins > 0 {
                            mins = round_half_even_add(mins, tail_secs(5), 60.0);
                        }
                        secs = 0;
                        frac = 0.0;
                    }
                    _ => {}
                }
            }
        }
        let mut out = String::new();
        if neg {
            out.push('-');
        }
        out.push('P');
        let mut remaining_parts = if max_parts == 0 {
            usize::MAX
        } else {
            max_parts
        };
        if yrs > 0 && remaining_parts > 0 {
            out.push_str(&format!("{yrs}Y"));
            remaining_parts -= 1;
        }
        if mos > 0 && remaining_parts > 0 {
            out.push_str(&format!("{mos}M"));
            remaining_parts -= 1;
        }
        if days > 0 && remaining_parts > 0 {
            out.push_str(&format!("{days}D"));
            remaining_parts -= 1;
        }
        let mut time_str = String::new();
        if hours > 0 && remaining_parts > 0 {
            time_str.push_str(&format!("{hours}H"));
            remaining_parts -= 1;
        }
        if mins > 0 && remaining_parts > 0 {
            time_str.push_str(&format!("{mins}M"));
            remaining_parts -= 1;
        }
        if remaining_parts > 0 {
            let s_val = (secs as f64) + frac;
            let formatted = format!("{s_val:.precision$}");
            let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
            if !trimmed.is_empty() && trimmed != "0" {
                time_str.push_str(&format!("{trimmed}S"));
            }
        }
        if !time_str.is_empty() {
            out.push('T');
            out.push_str(&time_str);
        }
        return Some(out);
    }
    // Upstream `times.FormatDuration(calendar=False)`: numeric durations omit days/years,
    // while ISO/suffixed durations with explicit days retain `D` (without synthesizing years/months).
    if !calendar && is_numeric_input {
        has_calendar_days = false;
    }

    if !total_secs.is_finite() || total_secs > u64::MAX as f64 {
        return None;
    }
    {
        let f_str = format!("{total_secs:.precision$}");
        let t = f_str.trim_end_matches('0').trim_end_matches('.');
        if t.is_empty() || t == "0" {
            return Some("P0".to_string());
        }
    }
    let whole = total_secs.floor() as u64;
    let frac = total_secs - (whole as f64);
    let (mut years, mut days, rem_d) = if has_calendar_days {
        let mut total_days = whole / 86_400;
        let rem_s = whole % 86_400;
        let eff_calendar = if is_numeric_input { calendar } else { true };
        if eff_calendar && total_days >= 366 {
            let mut yrs = 1u64;
            total_days -= 366;
            let carry = ((total_days as f64) / 365.2422).floor() as u64;
            let sub = ((carry as f64) * 365.2422).floor() as u64;
            total_days = total_days.saturating_sub(sub);
            yrs += carry;
            (yrs, total_days, rem_s)
        } else {
            (0, total_days, rem_s)
        }
    } else {
        (0, 0, whole)
    };
    let mut hours = rem_d / 3600;
    let rem_h = rem_d % 3600;
    let mut mins = rem_h / 60;
    let mut secs = rem_h % 60;
    let mut eff_frac = frac;

    // Match `iso_duration.py:340-409`: once any component is shown, EVERY subsequent slot in
    // `[years, months(=0), days, hours, mins, secs]` increments `count` (even when 0).
    // Round the last displayed unit independently with IEEE-754 half-to-even (no carry upward).
    if max_parts > 0 {
        let unit_vals = [
            years as f64,
            0.0, // months slot
            days as f64,
            hours as f64,
            mins as f64,
            (secs as f64) + eff_frac,
        ];
        if let Some(first_nz) = unit_vals.iter().position(|&v| v > 0.0) {
            let last_idx = (first_nz + max_parts - 1).min(5);
            if last_idx < 5 {
                let rem_secs: f64 = match last_idx {
                    0 | 1 => {
                        (days as f64) * 86_400.0
                            + (hours as f64) * 3600.0
                            + (mins as f64) * 60.0
                            + (secs as f64)
                            + eff_frac
                    }
                    2 => (hours as f64) * 3600.0 + (mins as f64) * 60.0 + (secs as f64) + eff_frac,
                    3 => (mins as f64) * 60.0 + (secs as f64) + eff_frac,
                    4 => (secs as f64) + eff_frac,
                    _ => 0.0,
                };
                let round_half_even_add = |cur: u64, rem: f64, unit_s: f64| -> u64 {
                    let v = (cur as f64) + rem / unit_s;
                    format!("{v:.0}").parse::<u64>().unwrap_or(cur)
                };
                match last_idx {
                    0 => {
                        years = round_half_even_add(years, rem_secs, 365.2422 * 86_400.0);
                        days = 0;
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        eff_frac = 0.0;
                    }
                    1 => {
                        days = 0;
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        eff_frac = 0.0;
                    }
                    2 => {
                        if days > 0 {
                            days = round_half_even_add(days, rem_secs, 86_400.0);
                        }
                        hours = 0;
                        mins = 0;
                        secs = 0;
                        eff_frac = 0.0;
                    }
                    3 => {
                        if hours > 0 {
                            hours = round_half_even_add(hours, rem_secs, 3600.0);
                        }
                        mins = 0;
                        secs = 0;
                        eff_frac = 0.0;
                    }
                    4 => {
                        if mins > 0 {
                            mins = round_half_even_add(mins, rem_secs, 60.0);
                        }
                        secs = 0;
                        eff_frac = 0.0;
                    }
                    _ => {}
                }
            }
        }
    }

    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push('P');
    let eff_parts = if max_parts == 0 { 7 } else { max_parts };
    let mut count = 0usize;
    let mut shown = false;
    if count < eff_parts && years > 0 {
        out.push_str(&format!("{years}Y"));
        shown = true;
    }
    if shown {
        count += 1;
    }
    // Months slot (0) still advances count once years was shown
    if shown {
        count += 1;
    }
    if count < eff_parts && days > 0 {
        out.push_str(&format!("{days}D"));
        shown = true;
    }
    if shown {
        count += 1;
    }
    let mut time_str = String::new();
    if count < eff_parts && hours > 0 {
        time_str.push_str(&format!("{hours}H"));
        shown = true;
    }
    if shown {
        count += 1;
    }
    if count < eff_parts && mins > 0 {
        time_str.push_str(&format!("{mins}M"));
        shown = true;
    }
    if shown {
        count += 1;
    }
    if count < eff_parts {
        let s_val = (secs as f64) + eff_frac;
        let formatted = format!("{s_val:.precision$}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        if !trimmed.is_empty() && trimmed != "0" {
            time_str.push_str(&format!("{trimmed}S"));
        }
    }
    if !time_str.is_empty() {
        out.push('T');
        out.push_str(&time_str);
    }
    Some(out)
}

pub mod filter;
pub mod projection;

pub use projection::{set_active_flag_symbols, take_transform_error};

use std::cell::Cell;

thread_local! {
    static SCREEN_READER_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Set the effective `accessibility/screen_reader` mode for table formatting.
pub fn set_screen_reader(enabled: bool) {
    SCREEN_READER_OVERRIDE.with(|c| c.set(Some(enabled)));
}

fn is_screen_reader_enabled() -> bool {
    SCREEN_READER_OVERRIDE.with(|c| {
        c.get().unwrap_or_else(|| {
            std::env::var("CLOUDSDK_ACCESSIBILITY_SCREEN_READER")
                .map(|v| matches!(v.as_str(), "1" | "true" | "True" | "TRUE"))
                .unwrap_or(false)
        })
    })
}

std::thread_local! {
    static CORE_DEFAULT_FORMAT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Set the active `core/default_format` property for `--format=default` substitution
/// (matching upstream `resource_printer.py:231-237`).
pub fn set_core_default_format(fmt: Option<String>) {
    CORE_DEFAULT_FORMAT.with(|cell| {
        *cell.borrow_mut() = fmt.filter(|s| !s.trim().is_empty());
    });
}

fn active_core_default_format() -> Option<String> {
    CORE_DEFAULT_FORMAT
        .with(|cell| cell.borrow().clone())
        .or_else(|| {
            std::env::var("CLOUDSDK_CORE_DEFAULT_FORMAT")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
}

fn validate_key_attributes(raw_col: &str, trimmed_fmt: &str) -> Result<(), String> {
    let parts = projection::split_top_level(raw_col, ':');
    for raw_attr in parts.into_iter().skip(1) {
        let attr = raw_attr.trim();
        if attr.is_empty() {
            return Err(format!("Empty key attribute in format [{trimmed_fmt}]."));
        }
        if let Some((k, v)) = attr.split_once('=') {
            let k = k.trim();
            let v_unq = projection::unquote(v.trim());
            match k {
                "alias" => {
                    if v_unq.is_empty() {
                        return Err(format!(
                            "Non-empty value expected for key attribute [{k}] in format [{trimmed_fmt}]."
                        ));
                    }
                }
                "format" | "label" => {}
                "align" => {
                    if !matches!(v_unq, "left" | "center" | "right") {
                        return Err(format!(
                            "Invalid value [{v_unq}] for key attribute [align] in format [{trimmed_fmt}]."
                        ));
                    }
                }
                "sort" | "width" | "wrap" => {}
                _ => {
                    return Err(format!(
                        "Unknown key attribute [{k}] in format [{trimmed_fmt}]."
                    ));
                }
            }
        } else {
            match attr {
                "optional" | "no-optional" | "reverse" | "no-reverse" | "wrap" | "no-wrap" => {}
                _ => {
                    return Err(format!(
                        "Unknown key attribute [{attr}] in format [{trimmed_fmt}]."
                    ));
                }
            }
        }
    }
    Ok(())
}

use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct DisplayOptions {
    pub format: Option<String>,
    pub default_format: String,
    pub filter: Option<String>,
    pub flatten: Vec<String>,
    pub sort_by: Vec<String>,
    pub limit: Option<usize>,
    pub page_size: Option<usize>,
    pub uri: bool,
}

const MAX_FORMAT_DEPTH: usize = 64;

/// Validate a `--format` specification string, rejecting unknown format names, unbalanced brackets,
/// invalid `multi(...)` sub-formats, and excessive nesting depth.
pub fn validate_format(fmt: &str) -> Result<(), String> {
    validate_format_depth(fmt, 0)
}

fn validate_format_depth(fmt: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_FORMAT_DEPTH {
        return Err(format!(
            "Format expression nesting depth exceeded maximum ({MAX_FORMAT_DEPTH})."
        ));
    }
    let trimmed = fmt.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let mut paren_depth: i32 = 0;
    let mut bracket_depth: i32 = 0;
    let mut in_quote: Option<char> = None;
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = in_quote {
            if c == '\\' {
                let _ = chars.next();
            } else if c == q {
                in_quote = None;
            }
            continue;
        }
        if c == '\\' {
            if let Some(&nc) = chars.peek()
                && matches!(nc, '\\' | '"' | '\'')
            {
                let _ = chars.next();
            }
            continue;
        }
        match c {
            '"' | '\'' => in_quote = Some(c),
            '(' => {
                paren_depth += 1;
                if paren_depth > MAX_FORMAT_DEPTH as i32 {
                    return Err(format!(
                        "Format expression nesting depth exceeded maximum ({MAX_FORMAT_DEPTH})."
                    ));
                }
            }
            ')' => {
                paren_depth -= 1;
                if paren_depth < 0 {
                    return Err(format!("Unexpected ')' in format [{trimmed}]."));
                }
            }
            '[' => {
                bracket_depth += 1;
                if bracket_depth > MAX_FORMAT_DEPTH as i32 {
                    return Err(format!(
                        "Format expression nesting depth exceeded maximum ({MAX_FORMAT_DEPTH})."
                    ));
                }
            }
            ']' => {
                bracket_depth -= 1;
                if bracket_depth < 0 {
                    return Err(format!("Unexpected ']' in format [{trimmed}]."));
                }
            }
            _ => {}
        }
    }
    if in_quote.is_some() || paren_depth != 0 || bracket_depth != 0 {
        return Err(format!("More tokens expected [{trimmed}]."));
    }
    // Support composed format expressions like `table(name:alias=n) value(n)` and key-only
    // modifiers like `json:(name:sort=1:reverse)` or `table[box]:(id:sort=1)(name)`.
    let segments = split_composed_formats(trimmed);
    if segments.len() > 1 {
        for seg in segments {
            validate_format_depth(&seg, depth + 1)?;
        }
        return Ok(());
    }
    let split_idx = trimmed.find(['[', '(', ':']).unwrap_or(trimmed.len());
    let name = trimmed[..split_idx].trim();
    if !matches!(
        name,
        "table"
            | "json"
            | "yaml"
            | "csv"
            | "value"
            | "list"
            | "text"
            | "flattened"
            | "get"
            | "none"
            | "disable"
            | "default"
            | "config"
            | "multi"
            | "object"
            | "diff"
            | ""
    ) {
        return Err(format!("Name expected [{trimmed}]."));
    }
    let (parsed_name, parsed_attrs, parsed_inner, parsed_key_only, trailing) =
        parse_format_expr_with_key_only(trimmed);
    if !trailing.trim().is_empty() {
        return Err(format!(
            "Unexpected trailing characters [{trailing}] in format [{trimmed}]."
        ));
    }
    if !parsed_key_only.trim().is_empty() {
        let ko_cols = split_top_level_preserving_empty(&parsed_key_only, ',');
        if ko_cols.is_empty() || ko_cols.iter().any(|c| c.trim().is_empty()) {
            return Err(format!("Non-empty key name expected [{trimmed}]."));
        }
        for raw_col in &ko_cols {
            validate_key_attributes(raw_col, trimmed)?;
            let expr_part = projection::split_top_level(raw_col, ':')
                .into_iter()
                .next()
                .unwrap_or_default();
            projection::validate_transform_calls_in_expr(&expr_part)
                .map_err(|e| format!("{e} in format [{trimmed}]."))?;
        }
    }
    for attr in &parsed_attrs {
        if let Some((k, v)) = attr.split_once('=') {
            let kt = k.trim();
            let vt = v.trim();
            if matches!(kt, "terminator" | "separator" | "delimiter")
                && vt.is_empty()
                && parsed_name != "flattened"
            {
                return Err(format!(
                    "Empty value for format attribute [{k}] in [{trimmed}] (quote literal commas like {k}=',')."
                ));
            }
            if parsed_name == "yaml" && kt == "version" {
                let ver = projection::unquote(vt);
                // Upstream vendored `ruamel.yaml` only supports YAML 1.1 and 1.2.
                if !matches!(ver, "1.1" | "1.2") {
                    return Err(format!(
                        "Invalid YAML version [{ver}] in format [{trimmed}]: supported versions are 1.1 and 1.2."
                    ));
                }
            }
            if parsed_name == "table" && kt == "pad" {
                let raw_pad = projection::unquote(vt);
                if raw_pad.parse::<i64>().is_err()
                    && raw_pad.parse::<f64>().ok().is_none_or(|f| !f.is_finite())
                {
                    return Err(format!(
                        "Invalid integer value [{raw_pad}] for table attribute [pad] in format [{trimmed}]."
                    ));
                }
            }
            if parsed_name == "diff" && kt == "format" {
                let sub_fmt = unescape_format_attr(vt);
                if sub_fmt.trim().is_empty() {
                    return Err(format!(
                        "Empty format attribute value in diff format [{trimmed}]."
                    ));
                }
                validate_format_depth(&sub_fmt, depth + 1)?;
            }
        }
    }
    if matches!(
        parsed_name.as_str(),
        "table" | "csv" | "value" | "get" | "multi" | "diff"
    ) && parsed_inner.trim().is_empty()
    {
        return Err(format!(
            "Format [{parsed_name}] requires a non-empty projection [{trimmed}]."
        ));
    }
    if !parsed_inner.trim().is_empty()
        && matches!(
            parsed_name.as_str(),
            "table"
                | "csv"
                | "value"
                | "get"
                | "multi"
                | "json"
                | "yaml"
                | "flattened"
                | "list"
                | "config"
                | "text"
                | "object"
        )
    {
        let raw_cols = split_top_level_preserving_empty(&parsed_inner, ',');
        if raw_cols.is_empty() || raw_cols.iter().any(|c| c.trim().is_empty()) {
            return Err(format!("Non-empty key name expected [{trimmed}]."));
        }
        if parsed_name == "multi" {
            for raw_col in &raw_cols {
                let segs = projection::split_top_level(raw_col, ':');
                let expr_part = segs.first().cloned().unwrap_or_default();
                projection::validate_transform_calls_in_expr(&expr_part)
                    .map_err(|e| format!("{e} in format [{trimmed}]."))?;
                for s in segs.iter().skip(1) {
                    let st = s.trim();
                    if let Some(raw_fmt) = st.strip_prefix("format=") {
                        let rf = raw_fmt.trim();
                        let is_quoted = rf.len() >= 2
                            && ((rf.starts_with('"') && rf.ends_with('"'))
                                || (rf.starts_with('\'') && rf.ends_with('\'')));
                        if !is_quoted && rf.contains(['(', ')', ',', ':']) {
                            return Err(format!("Name expected [{trimmed}]."));
                        }
                    }
                }
                // Validate any key attributes other than `format=...` on multi() columns.
                let non_fmt_segs: Vec<String> = segs
                    .into_iter()
                    .enumerate()
                    .filter(|(idx, s)| *idx == 0 || !s.trim().starts_with("format="))
                    .map(|(_, s)| s)
                    .collect();
                if non_fmt_segs.len() > 1 {
                    validate_key_attributes(&non_fmt_segs.join(":"), trimmed)?;
                }
            }
        } else {
            for raw_col in &raw_cols {
                validate_key_attributes(raw_col, trimmed)?;
                let expr_part = projection::split_top_level(raw_col, ':')
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                projection::validate_transform_calls_in_expr(&expr_part)
                    .map_err(|e| format!("{e} in format [{trimmed}]."))?;
            }
            if matches!(parsed_name.as_str(), "table" | "csv" | "value" | "get") {
                let cols = projection::parse_columns(&parsed_inner);
                if !cols.is_empty() && cols.iter().all(|c| !projection::column_enabled_by_if(c)) {
                    return Err(format!(
                        "Format [{parsed_name}] requires a non-empty projection [{trimmed}]."
                    ));
                }
            }
        }
    }
    if parsed_name == "multi" {
        for raw_spec in projection::split_top_level(&parsed_inner, ',') {
            let s = raw_spec.trim();
            if s.is_empty() {
                continue;
            }
            if let Some((_, sub_fmt)) = parse_multi_column(s) {
                if sub_fmt.trim().is_empty() {
                    return Err(format!("Empty sub-format in multi expression [{trimmed}]."));
                }
                validate_format_depth(&sub_fmt, depth + 1)?;
            } else {
                return Err(format!("{s} requires format attribute."));
            }
        }
    }
    if !parsed_inner.trim().is_empty() && matches!(parsed_name.as_str(), "json" | "yaml") {
        for col in projection::parse_columns(&parsed_inner) {
            if projection::split_path_segments(&col.key).len() > MAX_FORMAT_DEPTH {
                return Err(format!(
                    "Projection path depth exceeded maximum ({MAX_FORMAT_DEPTH})."
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum SortNum {
    Int(i128),
    UInt(u128),
    Float(f64),
}

impl SortNum {
    fn parse(s: &str) -> Option<Self> {
        if let Ok(i) = s.parse::<i128>() {
            return Some(Self::Int(i));
        }
        if let Ok(u) = s.parse::<u128>() {
            return Some(Self::UInt(u));
        }
        if let Ok(f) = s.parse::<f64>()
            && f.is_finite()
        {
            return Some(Self::Float(if f == 0.0 { 0.0 } else { f }));
        }
        None
    }

    fn cmp_exact(self, other: Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        fn cmp_i128_f64(i: i128, f: f64) -> Ordering {
            // 2^127 and -2^127 are exact IEEE-754 f64 values.
            const TWO_POW_127: f64 = 170141183460469231731687303715884105728.0;
            if f >= TWO_POW_127 {
                return Ordering::Less;
            }
            if f < -TWO_POW_127 {
                return Ordering::Greater;
            }
            let trunc = f.trunc();
            let fi = trunc as i128;
            match i.cmp(&fi) {
                Ordering::Equal => 0.0f64.total_cmp(&(f - trunc)),
                ord => ord,
            }
        }
        fn cmp_u128_f64(u: u128, f: f64) -> Ordering {
            const TWO_POW_128: f64 = 340282366920938463463374607431768211456.0;
            if f < 0.0 {
                return Ordering::Greater;
            }
            if f >= TWO_POW_128 {
                return Ordering::Less;
            }
            let trunc = f.trunc();
            let fu = trunc as u128;
            match u.cmp(&fu) {
                Ordering::Equal => 0.0f64.total_cmp(&(f - trunc)),
                ord => ord,
            }
        }
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::UInt(a), Self::UInt(b)) => a.cmp(&b),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(&b),
            (Self::Int(a), Self::UInt(b)) => {
                if a < 0 {
                    Ordering::Less
                } else {
                    (a as u128).cmp(&b)
                }
            }
            (Self::UInt(a), Self::Int(b)) => {
                if b < 0 {
                    Ordering::Greater
                } else {
                    a.cmp(&(b as u128))
                }
            }
            (Self::Int(a), Self::Float(b)) => cmp_i128_f64(a, b),
            (Self::Float(a), Self::Int(b)) => cmp_i128_f64(b, a).reverse(),
            (Self::UInt(a), Self::Float(b)) => cmp_u128_f64(a, b),
            (Self::Float(a), Self::UInt(b)) => cmp_u128_f64(b, a).reverse(),
        }
    }
}

/// Strict total order over gcloud sort keys (guarantees transitivity across integers,
/// floats, and non-numeric strings: finite numbers < non-numeric strings).
pub(crate) fn compare_gcloud_sort_values(a: &str, b: &str) -> std::cmp::Ordering {
    match (SortNum::parse(a), SortNum::parse(b)) {
        (Some(x), Some(y)) => x.cmp_exact(y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

/// Merge format modifier expressions like `[box]` or `(id)` onto the command's `default_format`.
fn resolve_effective_format(fmt: &str, default_format: &str) -> String {
    let f = fmt.trim();
    if f.is_empty() {
        return default_format.trim().to_string();
    }
    // Upstream `resource_printer.py:231-237`: `if print_format.endswith('default') and default_format_property:`
    // Substitute `core/default_format` for bare `default` AND composed formats ending in `default`
    // (e.g. `table(name:alias=N) default`), but NOT `default[...]` or `default(...)`.
    if (f == "default"
        || f.ends_with(" default")
        || f.ends_with(")default")
        || f.ends_with("]default"))
        && let Some(core_def) = active_core_default_format()
    {
        if f == "default" {
            return core_def;
        }
        let prefix = &f[..f.len() - "default".len()];
        return format!("{prefix}{core_def}");
    }
    // In upstream Python gcloud, `--format=default` explicitly selects YAML (not the command's
    // table/config default); `[...]`, `(...)`, and `:(...)` modifier expressions merge onto `default_format`.
    if f.starts_with('[') || f.starts_with('(') || f.starts_with(':') {
        let (def_name, mut def_attrs, def_inner, def_key_only, _) =
            parse_format_expr_with_key_only(default_format.trim());
        let (_, add_attrs, add_inner, add_key_only, _) = parse_format_expr_with_key_only(f);
        let base_name = if def_name.is_empty() {
            "yaml".to_string()
        } else {
            def_name
        };
        def_attrs.extend(add_attrs);
        let final_inner = if !add_inner.is_empty() {
            inherit_default_labels(&add_inner, &def_inner)
        } else {
            def_inner
        };
        let final_key_only = match (def_key_only.is_empty(), add_key_only.is_empty()) {
            (true, true) => String::new(),
            (false, true) => def_key_only,
            (true, false) => add_key_only,
            (false, false) => format!("{def_key_only}, {add_key_only}"),
        };
        let mut merged = base_name;
        if !def_attrs.is_empty() {
            merged.push('[');
            merged.push_str(&def_attrs.join(","));
            merged.push(']');
        }
        if !final_inner.is_empty() {
            merged.push('(');
            merged.push_str(&final_inner);
            merged.push(')');
        }
        if !final_key_only.is_empty() {
            merged.push_str(":(");
            merged.push_str(&final_key_only);
            merged.push(')');
        }
        return merged;
    }
    // Also inherit explicit `:label=` from `default_format` on table, csv, flattened, and text
    let (user_name, user_attrs, user_inner, user_key_only, user_trailing) =
        parse_format_expr_with_key_only(f);
    let (_, _, def_inner) = parse_format_expr(default_format.trim());
    if user_trailing.trim().is_empty()
        && matches!(user_name.as_str(), "table" | "csv" | "flattened" | "text")
        && !user_inner.is_empty()
        && !def_inner.is_empty()
    {
        let inherited = inherit_default_labels(&user_inner, &def_inner);
        if inherited != user_inner {
            let mut merged = user_name;
            if !user_attrs.is_empty() {
                merged.push('[');
                merged.push_str(&user_attrs.join(","));
                merged.push(']');
            }
            if !user_key_only.is_empty() {
                merged.push_str(":(");
                merged.push_str(&user_key_only);
                merged.push(')');
            }
            merged.push('(');
            merged.push_str(&inherited);
            merged.push(')');
            return merged;
        }
    }
    f.to_string()
}

#[derive(Debug, Clone)]
struct DefaultAlias {
    /// Raw expression before `:` attributes (may include transforms like `status.yesno(yes='*', no='')`).
    expr: String,
    /// Bare key path (for `--sort-by` and `--filter` without transforms).
    key: String,
    /// Display label to inherit when the alias is referenced without an explicit `:label=`.
    label: Option<String>,
}

/// Extract label/alias -> full column spec mappings from a default format specification
/// (e.g. `status.yesno(yes='*', no=''):label=ACTIVE` -> `ACTIVE => (expr, key, label)`).
fn extract_default_aliases(
    default_format: &str,
) -> std::collections::HashMap<String, DefaultAlias> {
    let mut map = std::collections::HashMap::new();
    let (_, _, def_inner) = parse_format_expr(default_format.trim());
    if def_inner.is_empty() {
        return map;
    }
    for raw in projection::split_top_level(&def_inner, ',') {
        let raw_t = raw.trim();
        if raw_t.is_empty() {
            continue;
        }
        let expr_part = projection::split_top_level(raw_t, ':')
            .into_iter()
            .next()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if expr_part.is_empty() {
            continue;
        }
        let parsed = projection::parse_columns(raw_t);
        let Some(col) = parsed.first() else {
            continue;
        };
        let base_key = if col.key.is_empty() {
            expr_part.clone()
        } else {
            col.key.clone()
        };
        let entry = DefaultAlias {
            expr: expr_part,
            key: base_key,
            label: if col.explicit_label {
                Some(col.label.clone())
            } else {
                None
            },
        };
        if col.explicit_label && !col.label.is_empty() {
            map.insert(col.label.clone(), entry.clone());
        }
        if let Some(ref a) = col.alias {
            map.insert(a.clone(), entry);
        }
    }
    map
}

fn expand_aliases_in_key(
    key: &str,
    aliases: &std::collections::HashMap<String, DefaultAlias>,
) -> String {
    if aliases.is_empty() {
        return key.to_string();
    }
    if let Some(mapped) = aliases.get(key) {
        return mapped.key.clone();
    }
    if let Some((head, tail)) = key.split_once('.')
        && let Some(mapped) = aliases.get(head)
    {
        return format!("{}.{tail}", mapped.key);
    }
    key.to_string()
}

fn expand_aliases_in_filter(
    expr: &str,
    aliases: &std::collections::HashMap<String, DefaultAlias>,
) -> String {
    if aliases.is_empty() {
        return expr.to_string();
    }
    let mut out = expr.to_string();
    for (alias, entry) in aliases {
        let real_expr = &entry.key;
        // Replace bare alias identifiers followed by optional whitespace + filter operator, or `.`
        let mut rebuilt = String::with_capacity(out.len());
        let bytes = out.as_bytes();
        let abytes = alias.as_bytes();
        let mut i = 0usize;
        let mut in_quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    rebuilt.push('\\');
                    i += 1;
                    let ch = out[i..].chars().next().unwrap();
                    rebuilt.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
                let ch = out[i..].chars().next().unwrap();
                rebuilt.push(ch);
                if b == q {
                    in_quote = None;
                }
                i += ch.len_utf8();
                continue;
            }
            if b == b'"' || b == b'\'' {
                in_quote = Some(b);
                rebuilt.push(b as char);
                i += 1;
                continue;
            }
            let boundary_ok = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'(' | b'-');
            if boundary_ok && out[i..].starts_with(alias.as_str()) {
                let after = i + abytes.len();
                let rest = &out[after..];
                let rest_trimmed = rest.trim_start_matches([' ', '\t']);
                let is_op_follow = rest.starts_with('.')
                    || rest_trimmed.starts_with("!=")
                    || rest_trimmed.starts_with("!~")
                    || rest_trimmed.starts_with("<=")
                    || rest_trimmed.starts_with(">=")
                    || rest_trimmed.starts_with('=')
                    || rest_trimmed.starts_with(':')
                    || rest_trimmed.starts_with('~')
                    || rest_trimmed.starts_with('<')
                    || rest_trimmed.starts_with('>');
                if is_op_follow {
                    rebuilt.push_str(real_expr);
                    i = after;
                    continue;
                }
            }
            let ch = out[i..].chars().next().unwrap();
            rebuilt.push(ch);
            i += ch.len_utf8();
        }
        out = rebuilt;
    }
    out
}

fn expand_aliases_in_format(
    fmt: &str,
    aliases: &std::collections::HashMap<String, DefaultAlias>,
) -> String {
    let (name, attrs, inner, key_only, trailing) = parse_format_expr_with_key_only(fmt);
    if !trailing.trim().is_empty() || (inner.is_empty() && key_only.is_empty()) {
        return fmt.to_string();
    }
    let has_inline_alias = inner.contains(":alias=") || key_only.contains(":alias=");
    if aliases.is_empty() && !has_inline_alias {
        return fmt.to_string();
    }
    let is_structured_fmt = matches!(name.as_str(), "json" | "yaml");
    // Maintain a running alias table seeded from default/prior formats and extended in-order
    // by `:alias=` definitions inside `:(...)` and earlier columns of `(...)` so same-format
    // and transitive aliases (`value:(name:alias=N, N:alias=M)(M)`, `value(name:alias=N, N)`)
    // resolve identically to upstream `resource_projector.py`.
    let mut local_aliases = aliases.clone();
    let mut rewrite_cols = |cols_str: &str| -> String {
        projection::split_top_level(cols_str, ',')
            .into_iter()
            .map(|raw| {
                let segs = projection::split_top_level(&raw, ':');
                let Some(first) = segs.first() else {
                    return raw;
                };
                let trimmed_first = first.trim();
                let has_explicit_label =
                    segs.iter().skip(1).any(|s| s.trim().starts_with("label="));
                let pick_alias_expr = |mapped: &DefaultAlias| -> String {
                    if is_structured_fmt && !mapped.expr.contains(".always()") {
                        mapped.key.clone()
                    } else {
                        mapped.expr.clone()
                    }
                };
                let expand_arg_expr =
                    |arg_expr: &str,
                     aliases_map: &std::collections::HashMap<String, DefaultAlias>|
                     -> String {
                        let t = arg_expr.trim();
                        if let Some(mapped) = aliases_map.get(t) {
                            if is_structured_fmt && !mapped.expr.contains(".always()") {
                                mapped.key.clone()
                            } else {
                                mapped.expr.clone()
                            }
                        } else if let Some((head, tail)) = t.split_once('.')
                            && let Some(mapped) = aliases_map.get(head)
                        {
                            let base = if is_structured_fmt && !mapped.expr.contains(".always()") {
                                mapped.key.as_str()
                            } else {
                                mapped.expr.as_str()
                            };
                            format!("{base}.{tail}")
                        } else {
                            t.to_string()
                        }
                    };
                // Also expand aliases inside top-level `format("...", key1, key2)` and `firstof(k1, k2)`.
                let (rebuilt_expr, inherited_label, expanded_any) =
                    if let Some(mapped) = local_aliases.get(trimmed_first) {
                        (pick_alias_expr(mapped), mapped.label.clone(), true)
                    } else if let Some((head, tail)) = trimmed_first.split_once('.')
                        && let Some(mapped) = local_aliases.get(head)
                    {
                        (format!("{}.{tail}", pick_alias_expr(mapped)), None, true)
                    } else if trimmed_first.starts_with("format(")
                        && trimmed_first.ends_with(')')
                        && !local_aliases.is_empty()
                    {
                        let open = trimmed_first.find('(').unwrap();
                        let fname = &trimmed_first[..open];
                        let inner_args = &trimmed_first[open + 1..trimmed_first.len() - 1];
                        let parts = projection::split_top_level(inner_args, ',');
                        let mut changed = false;
                        let new_parts: Vec<String> = parts
                            .into_iter()
                            .enumerate()
                            .map(|(pi, p)| {
                                if pi == 0 {
                                    p
                                } else {
                                    let exp = expand_arg_expr(&p, &local_aliases);
                                    if exp != p.trim() {
                                        changed = true;
                                    }
                                    exp
                                }
                            })
                            .collect();
                        if changed {
                            (format!("{fname}({})", new_parts.join(", ")), None, true)
                        } else {
                            (trimmed_first.to_string(), None, false)
                        }
                    } else {
                        (trimmed_first.to_string(), None, false)
                    };
                let mut rebuilt = if !expanded_any {
                    raw.clone()
                } else if segs.len() == 1 {
                    rebuilt_expr.clone()
                } else {
                    format!("{rebuilt_expr}:{}", segs[1..].join(":"))
                };
                if expanded_any
                    && !has_explicit_label
                    && let Some(lbl) = inherited_label
                    && !lbl.is_empty()
                {
                    if lbl.contains([' ', ',', ':', ')', '(', '\'', '"']) {
                        rebuilt.push_str(&format!(":label='{}'", lbl.replace('\'', "\\'")));
                    } else {
                        rebuilt.push_str(&format!(":label={lbl}"));
                    }
                }
                // Record any `:alias=` declared on this column (using the already-expanded expr
                // so transitive aliases like `N:alias=M` expand to the underlying expression!).
                if let Some(col) = projection::parse_columns(&rebuilt).first()
                    && let Some(ref a) = col.alias
                {
                    let base_key = if col.key.is_empty() {
                        rebuilt_expr.clone()
                    } else {
                        col.key.clone()
                    };
                    local_aliases.insert(
                        a.clone(),
                        DefaultAlias {
                            expr: rebuilt_expr,
                            key: base_key,
                            label: if col.explicit_label {
                                Some(col.label.clone())
                            } else {
                                None
                            },
                        },
                    );
                }
                rebuilt
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let new_ko = if key_only.is_empty() {
        key_only
    } else {
        rewrite_cols(&key_only)
    };
    let new_inner = if inner.is_empty() {
        inner
    } else {
        rewrite_cols(&inner)
    };
    let mut out = name;
    if !attrs.is_empty() {
        out.push('[');
        out.push_str(&attrs.join(","));
        out.push(']');
    }
    if !new_ko.is_empty() {
        out.push_str(":(");
        out.push_str(&new_ko);
        out.push(')');
    }
    if !new_inner.is_empty() {
        out.push('(');
        out.push_str(&new_inner);
        out.push(')');
    }
    out
}

fn inherit_default_labels(user_inner: &str, def_inner: &str) -> String {
    if def_inner.is_empty() {
        return user_inner.to_string();
    }
    let def_cols = projection::parse_columns(def_inner);
    let mut def_labels: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for dc in &def_cols {
        if dc.explicit_label && !dc.key.is_empty() {
            def_labels.insert(dc.key.clone(), dc.label.clone());
        }
    }
    if def_labels.is_empty() {
        return user_inner.to_string();
    }
    let raw_cols = projection::split_top_level(user_inner, ',');
    let mut changed = false;
    let mut out_cols = Vec::with_capacity(raw_cols.len());
    for raw in raw_cols {
        let parsed = projection::parse_columns(&raw);
        if let Some(c) = parsed.first()
            && !c.explicit_label
            && !c.key.is_empty()
            && let Some(lbl) = def_labels.get(&c.key)
        {
            changed = true;
            if lbl.contains([' ', ',', ':', ')', '(', '\'', '"']) {
                out_cols.push(format!("{raw}:label='{}'", lbl.replace('\'', "\\'")));
            } else {
                out_cols.push(format!("{raw}:label={lbl}"));
            }
        } else {
            out_cols.push(raw);
        }
    }
    if changed {
        out_cols.join(",")
    } else {
        user_inner.to_string()
    }
}

/// Apply `--flatten`, `--filter`, `--sort-by`, `--limit`, and `--format` to a list of resources.
pub fn format_list(mut items: Vec<Value>, opts: &DisplayOptions) -> String {
    // Upstream `display_taps.py:141`: `Flattener.Tap` runs `MakeSerializable`
    // (`resource_projector.py:_ProjectDict` / `_ProjectList`) before flattening:
    // empty containers stay empty, non-empty dicts drop `None` entries and collapse
    // to `None` when all entries are pruned.
    fn prune_null_dict_entries(v: Value) -> Value {
        match v {
            Value::Object(map) => {
                if map.is_empty() {
                    return Value::Object(map);
                }
                let mut out = serde_json::Map::new();
                for (k, val) in map {
                    if !val.is_null() {
                        let pv = prune_null_dict_entries(val);
                        if !pv.is_null() {
                            out.insert(k, pv);
                        }
                    }
                }
                if out.is_empty() {
                    Value::Null
                } else {
                    Value::Object(out)
                }
            }
            Value::Array(arr) => {
                if arr.is_empty() {
                    return Value::Array(arr);
                }
                let mut out: Vec<Value> = arr
                    .into_iter()
                    .map(|val| {
                        if val.is_null() {
                            Value::Null
                        } else {
                            prune_null_dict_entries(val)
                        }
                    })
                    .collect();
                while out.last().is_some_and(Value::is_null) {
                    out.pop();
                }
                if out.is_empty() {
                    Value::Null
                } else {
                    Value::Array(out)
                }
            }
            other => other,
        }
    }
    if !opts.flatten.is_empty() {
        items = items.into_iter().map(prune_null_dict_entries).collect();
    }
    // 1. Flatten (supports nested array paths like `bindings[].members[]` and consecutive `matrix[][]`)
    for flat_key in &opts.flatten {
        let mut stages: Vec<String> = Vec::new();
        let mut prefix = String::new();
        let parts: Vec<&str> = flat_key.split("[]").collect();
        let bracket_count = parts.len().saturating_sub(1);
        if bracket_count > 0 {
            for part in &parts[..bracket_count] {
                let trimmed = part.trim_start_matches('.');
                if !trimmed.is_empty() {
                    if !prefix.is_empty() {
                        prefix.push('.');
                    }
                    prefix.push_str(trimmed);
                }
                if !prefix.is_empty() {
                    stages.push(prefix.clone());
                }
            }
        } else {
            let clean = flat_key.trim();
            if !clean.is_empty() {
                stages.push(clean.to_string());
            }
        }
        for stage_key in stages {
            let mut next = Vec::new();
            for item in items {
                match projection::lookup_single(&item, &stage_key) {
                    Some(Value::Array(arr)) => {
                        for elem in arr {
                            let mut cloned = item.clone();
                            set_nested(&mut cloned, &stage_key, elem);
                            next.push(cloned);
                        }
                    }
                    Some(other) => {
                        next.push(other);
                    }
                    None => {
                        next.push(Value::Null);
                    }
                }
            }
            items = next;
        }
    }

    let def_aliases = extract_default_aliases(&opts.default_format);

    // 2. Filter
    if let Some(ref f) = opts.filter {
        let expanded_f = expand_aliases_in_filter(f, &def_aliases);
        filter::filter_items(&mut items, &expanded_f);
    }

    // 3. Sort
    // Match upstream `calliope/display.py:216-227` (`str(val)` lexicographic ordering with `Null -> "None"`
    // on non-table formats; keep numeric-first `_Numify` sort inside `render_table`).
    let raw_fmt_preview = opts
        .format
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(opts.default_format.as_str());
    let eff_fmt_preview = expand_aliases_in_format(
        &resolve_effective_format(raw_fmt_preview, &opts.default_format),
        &def_aliases,
    );
    let is_table_fmt = eff_fmt_preview.starts_with("table");
    let resolved_sort_by: Vec<String> = opts
        .sort_by
        .iter()
        .map(|k| {
            let desc = k.starts_with('~');
            let base = k.trim_start_matches('~').replace("[]", "[0]");
            let expanded = if is_table_fmt {
                expand_aliases_in_key(&base, &def_aliases)
            } else {
                base
            };
            if desc {
                format!("~{expanded}")
            } else {
                expanded
            }
        })
        .collect();
    if !resolved_sort_by.is_empty() {
        items.sort_by(|a, b| {
            for key in &resolved_sort_by {
                let (desc, field) = if let Some(k) = key.strip_prefix('~') {
                    (true, k)
                } else {
                    (false, key.as_str())
                };
                let opt_a = projection::lookup_single(a, field);
                let opt_b = projection::lookup_single(b, field);
                let ord = if is_table_fmt {
                    let va = opt_a
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let vb = opt_b
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    compare_gcloud_sort_values(&va, &vb)
                } else {
                    let va = match opt_a {
                        Some(Value::Null) | None => "None".to_string(),
                        Some(v) => projection::scalar_to_string(&v),
                    };
                    let vb = match opt_b {
                        Some(Value::Null) | None => "None".to_string(),
                        Some(v) => projection::scalar_to_string(&v),
                    };
                    va.cmp(&vb)
                };
                let ord = if desc { ord.reverse() } else { ord };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            std::cmp::Ordering::Equal
        });
    }

    // 4. Limit
    if let Some(limit) = opts.limit {
        items.truncate(limit);
    }

    // 5. URI mode
    if opts.uri {
        let uris: Vec<Value> = items
            .iter()
            .filter_map(|item| {
                item.get("selfLink")
                    .or_else(|| item.get("uri"))
                    .and_then(|v| v.as_str())
                    .map(|s| Value::String(s.to_string()))
            })
            .collect();
        if let Some(fmt) = opts
            .format
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let eff = resolve_effective_format(fmt, "value(.)");
            return render_items(&uris, &eff, true, &resolved_sort_by);
        }
        let mut out = String::new();
        for u in uris {
            if let Some(s) = u.as_str() {
                out.push_str(s);
                out.push('\n');
            }
        }
        return out;
    }

    let fmt_owned = eff_fmt_preview;
    let fmt = fmt_owned.as_str();
    let _headings_guard = opts
        .format
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        .then(|| projection::enter_default_snake_headings(&opts.default_format));

    if let Some(ps) = opts.page_size
        && ps > 0
        && items.len() > ps
        && fmt.starts_with("table")
    {
        let mut chunks_out = Vec::new();
        for (idx, chunk) in items.chunks(ps).enumerate() {
            let chunk_fmt = if idx > 0 {
                strip_table_title_attr(fmt)
            } else {
                fmt.to_string()
            };
            chunks_out.push(render_items(chunk, &chunk_fmt, true, &resolved_sort_by));
        }
        return chunks_out.join("\n");
    }

    render_items(&items, fmt, true, &resolved_sort_by)
}

fn strip_table_title_attr(fmt: &str) -> String {
    let (name, attrs, inner) = parse_format_expr(fmt);
    let kept: Vec<String> = attrs
        .into_iter()
        .filter(|a| !a.starts_with("title="))
        .collect();
    let mut out = name;
    if !kept.is_empty() {
        out.push('[');
        out.push_str(&kept.join(","));
        out.push(']');
    }
    if !inner.is_empty() {
        out.push('(');
        out.push_str(&inner);
        out.push(')');
    }
    out
}

/// Format a single resource (e.g. `describe` command).
pub fn format_single(item: &Value, opts: &DisplayOptions) -> String {
    if !opts.flatten.is_empty() {
        return format_list(vec![item.clone()], opts);
    }
    if opts.filter.is_some() || !opts.sort_by.is_empty() || opts.limit.is_some() {
        let mut items = vec![item.clone()];
        if let Some(ref f) = opts.filter {
            filter::filter_items(&mut items, f);
        }
        if let Some(limit) = opts.limit {
            items.truncate(limit);
        }
        if items.is_empty() {
            let raw_fmt = opts
                .format
                .as_deref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(opts.default_format.as_str());
            let fmt_owned = resolve_effective_format(raw_fmt, &opts.default_format);
            let fmt = fmt_owned.as_str();
            if fmt == "json" || fmt.starts_with("json[") || fmt.starts_with("json(") {
                return render_items(&[], fmt, true, &opts.sort_by);
            }
            return String::new();
        }
        let sorted = sort_json_keys(&items[0]);
        let raw_fmt = opts
            .format
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(opts.default_format.as_str());
        let fmt_owned = resolve_effective_format(raw_fmt, &opts.default_format);
        let fmt = fmt_owned.as_str();
        if fmt == "json" {
            return format!(
                "{}\n",
                serde_json::to_string_pretty(&sorted).unwrap_or_default()
            );
        }
        if fmt == "yaml" || fmt == "default" || fmt.is_empty() {
            return format_yaml_single(&sorted);
        }
        return render_items(&[sorted], fmt, false, &opts.sort_by);
    }
    let sorted = sort_json_keys(item);
    let raw_fmt = opts
        .format
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(opts.default_format.as_str());
    let def_aliases = extract_default_aliases(&opts.default_format);
    let fmt_owned = expand_aliases_in_format(
        &resolve_effective_format(raw_fmt, &opts.default_format),
        &def_aliases,
    );
    let fmt = fmt_owned.as_str();
    let _headings_guard = opts
        .format
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        .then(|| projection::enter_default_snake_headings(&opts.default_format));
    if fmt == "json" {
        return format!(
            "{}\n",
            serde_json::to_string_pretty(&sorted).unwrap_or_default()
        );
    }
    if fmt == "yaml" || fmt == "default" || fmt.is_empty() {
        return format_yaml_single(&sorted);
    }
    render_items(&[sorted], fmt, false, &[])
}

fn json_decode_value(v: &Value) -> Value {
    match v {
        Value::String(s) => {
            // Upstream `resource_projector.py:409-413`: strict `startswith('{"') and endswith('}')`
            // or `startswith('[') and endswith(']')` without trimming, so `{}` and `{ "a": 1 }` stay strings.
            if ((s.starts_with("{\"") && s.ends_with('}'))
                || (s.starts_with('[') && s.ends_with(']')))
                && let Ok(parsed) = serde_json::from_str::<Value>(s)
            {
                return json_decode_value(&parsed);
            }
            v.clone()
        }
        Value::Array(arr) => Value::Array(arr.iter().map(json_decode_value).collect()),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, val) in map {
                out.insert(k.clone(), json_decode_value(val));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn split_composed_formats(fmt: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut paren = 0usize;
    let mut brack = 0usize;
    let mut in_q: Option<char> = None;
    let mut esc = false;
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = in_q {
            cur.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == q {
                in_q = None;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                in_q = Some(ch);
                cur.push(ch);
            }
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                cur.push(ch);
            }
            '[' => {
                brack += 1;
                cur.push(ch);
            }
            ']' => {
                brack = brack.saturating_sub(1);
                cur.push(ch);
            }
            c if c.is_whitespace() && paren == 0 && brack == 0 => {
                // Only split into a composed format when the next non-whitespace token starts a
                // new format name (not a `(` projection, `[` attribute, or `:` key-only modifier
                // belonging to the current format, e.g. `table[no-heading] (a, b)`).
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && matches!(chars[j], '(' | '[' | ':') {
                    cur.push(ch);
                } else if !cur.trim().is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    parts
}

fn render_items(items: &[Value], fmt: &str, is_list: bool, sort_by: &[String]) -> String {
    render_items_depth(items, fmt, is_list, sort_by, 0)
}

fn render_items_depth(
    items: &[Value],
    fmt: &str,
    is_list: bool,
    sort_by: &[String],
    depth: usize,
) -> String {
    if depth > MAX_FORMAT_DEPTH {
        return String::new();
    }
    // Composed format expressions (e.g. `table(name:alias=n) value(n)`): evaluate aliases and
    // key-only modifiers from earlier expressions and merge them onto the final format!
    let composed = split_composed_formats(fmt.trim());
    if composed.len() > 1 {
        let mut alias_map: std::collections::HashMap<String, DefaultAlias> =
            std::collections::HashMap::new();
        let extra_sort: Vec<String> = sort_by.to_vec();
        let mut cur_items: Vec<Value> = items.to_vec();
        for seg in &composed[..composed.len() - 1] {
            let expanded_seg = if alias_map.is_empty() {
                seg.clone()
            } else {
                expand_aliases_in_format(seg, &alias_map)
            };
            let (_, seg_attrs, seg_inner, seg_ko, _) =
                parse_format_expr_with_key_only(&expanded_seg);
            let do_json_decode = seg_attrs
                .iter()
                .rev()
                .find_map(|a| match a.as_str() {
                    "json-decode" => Some(true),
                    "no-json-decode" => Some(false),
                    _ => None,
                })
                .unwrap_or(false);
            if do_json_decode {
                cur_items = cur_items.iter().map(json_decode_value).collect();
            }
            for col_str in [&seg_inner, &seg_ko] {
                if !col_str.is_empty() {
                    for raw_col in projection::split_top_level(col_str, ',') {
                        let raw_t = raw_col.trim();
                        if raw_t.is_empty() {
                            continue;
                        }
                        let expr_part = projection::split_top_level(raw_t, ':')
                            .into_iter()
                            .next()
                            .map(|s| s.trim().to_string())
                            .unwrap_or_default();
                        for col in projection::parse_columns(raw_t) {
                            let base_key = if col.key.is_empty() {
                                expr_part.clone()
                            } else {
                                col.key.clone()
                            };
                            let alias_entry = DefaultAlias {
                                expr: expr_part.clone(),
                                key: base_key.clone(),
                                label: if col.explicit_label {
                                    Some(col.label.clone())
                                } else {
                                    None
                                },
                            };
                            if col.explicit_label && !col.label.is_empty() && !expr_part.is_empty()
                            {
                                alias_map.insert(col.label.clone(), alias_entry.clone());
                            }
                            if let Some(a) = col.alias
                                && !expr_part.is_empty()
                            {
                                alias_map.insert(a, alias_entry);
                            }
                            // R28-S3-8: Do NOT promote earlier composed-segment `:sort=N` into
                            // `extra_sort` (`--sort-by`); upstream only sorts by keys projected in
                            // the final table (`self.column_attributes.Order()`).
                        }
                    }
                }
            }
        }
        let last_seg = expand_aliases_in_format(composed.last().unwrap(), &alias_map);
        return render_items_depth(&cur_items, &last_seg, is_list, &extra_sort, depth + 1);
    }
    if fmt == "none" || fmt == "disable" {
        return String::new();
    }
    if fmt == "json" {
        let sorted_items: Vec<Value> = items.iter().map(sort_json_keys).collect();
        if is_list {
            return format!(
                "{}\n",
                serde_json::to_string_pretty(&sorted_items).unwrap_or_default()
            );
        } else if let Some(first) = sorted_items.first() {
            return format!(
                "{}\n",
                serde_json::to_string_pretty(first).unwrap_or_default()
            );
        } else {
            return "null\n".to_string();
        }
    }
    if fmt == "yaml" {
        if !is_list {
            return items
                .first()
                .map(|v| {
                    let is_empty_container = match v {
                        Value::Null => true,
                        Value::Array(a) => a.is_empty(),
                        Value::Object(m) => m.is_empty(),
                        _ => false,
                    };
                    if is_empty_container {
                        String::new()
                    } else {
                        format_yaml_single(&sort_json_keys(v))
                    }
                })
                .unwrap_or_default();
        }
        let mut out = String::new();
        for item in items {
            match item {
                Value::Null => out.push_str("---\n  null\n"),
                Value::Object(m) if m.is_empty() => out.push_str("--- {}\n"),
                Value::Array(a) if a.is_empty() => out.push_str("--- []\n"),
                Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                    let rendered = format_yaml_single(item);
                    let trimmed_r = rendered.trim_end_matches('\n');
                    out.push_str("---\n");
                    if trimmed_r.contains('\n') {
                        out.push_str(&rendered);
                    } else {
                        out.push_str(&format!("  {trimmed_r}\n"));
                    }
                }
                _ => {
                    out.push_str("---\n");
                    out.push_str(&format_yaml_single(&sort_json_keys(item)));
                }
            }
        }
        return out;
    }
    if fmt == "text" || fmt == "flattened" {
        return render_flattened_unprojected(items, is_list);
    }

    let (kind, attrs, inner, key_only, _) = parse_format_expr_with_key_only(fmt);
    let is_disabled = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "disable" => Some(true),
            "no-disable" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    if is_disabled {
        return String::new();
    }
    let no_transforms = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-transforms" => Some(true),
            "transforms" => Some(false),
            _ => None,
        })
        .unwrap_or(kind == "get");
    let json_decode = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "json-decode" => Some(true),
            "no-json-decode" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let _no_tr_guard = projection::enter_no_transforms(no_transforms);
    let _ko_guard = projection::enter_key_only_modifiers(&key_only);
    let mut working_owned: Option<Vec<Value>> = if json_decode {
        Some(items.iter().map(json_decode_value).collect())
    } else {
        None
    };
    // Apply key-only `:sort=N:reverse` modifiers (`table:(key:sort=1:reverse)`).
    // Match upstream Calliope: key-only sort attributes only take effect on `table`
    // formats and only for keys projected in the table.
    let mut eff_sort_by: Vec<String> = sort_by.to_vec();
    if kind == "table" && !key_only.is_empty() && !inner.is_empty() {
        let projected_cols = projection::parse_columns(&inner);
        let mut ko_sorts: Vec<(i64, usize, String, bool)> = projection::parse_columns(&key_only)
            .into_iter()
            .enumerate()
            .filter_map(|(idx, c)| {
                if c.key.is_empty() {
                    return None;
                }
                let is_projected = projected_cols
                    .iter()
                    .any(|pc| pc.key == c.key || pc.alias.as_deref() == Some(c.key.as_str()));
                if !is_projected {
                    return None;
                }
                if let Some(ord) = c.sort_order {
                    Some((ord, idx, c.key, c.reverse))
                } else if c.reverse {
                    Some((i64::MAX, idx, c.key, true))
                } else {
                    None
                }
            })
            .collect();
        ko_sorts.sort_by_key(|x| (x.0, x.1));
        if !ko_sorts.is_empty() {
            let mut sorted_vec = working_owned.take().unwrap_or_else(|| items.to_vec());
            sorted_vec.sort_by(|a, b| {
                // `--sort-by` takes precedence over key-only `:sort=N`
                for key in sort_by {
                    let (desc, field) = if let Some(k) = key.strip_prefix('~') {
                        (true, k)
                    } else {
                        (false, key.as_str())
                    };
                    let va = projection::lookup_single(a, field)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let vb = projection::lookup_single(b, field)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let ord = compare_gcloud_sort_values(&va, &vb);
                    let ord = if desc { ord.reverse() } else { ord };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                for (_, _, k, rev) in &ko_sorts {
                    let va = projection::lookup_single(a, k)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let vb = projection::lookup_single(b, k)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let ord = compare_gcloud_sort_values(&va, &vb);
                    let ord = if *rev { ord.reverse() } else { ord };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                std::cmp::Ordering::Equal
            });
            working_owned = Some(sorted_vec);
            for (_, _, k, rev) in ko_sorts {
                let sk = if rev { format!("~{k}") } else { k };
                if !eff_sort_by.contains(&sk) {
                    eff_sort_by.push(sk);
                }
            }
        }
    }
    let eff_items: &[Value] = working_owned.as_deref().unwrap_or(items);

    match kind.as_str() {
        "none" | "disable" => String::new(),
        "table" => render_table(eff_items, &attrs, &inner, &eff_sort_by, depth),
        "value" => render_value(eff_items, &attrs, &inner),
        "csv" => render_csv(eff_items, &attrs, &inner),
        "list" => render_bullet_list(eff_items, &attrs, &inner),
        "get" => render_value(eff_items, &attrs, &inner),
        "object" => render_python_object(eff_items, &attrs, is_list),
        "diff" => render_diff(eff_items, &attrs, &inner, depth),
        "config" => {
            if inner.is_empty() {
                render_config(eff_items, &attrs)
            } else {
                let projected: Vec<Value> = eff_items
                    .iter()
                    .map(|it| project_object(it, &inner))
                    .collect();
                render_config(&projected, &attrs)
            }
        }
        "multi" => render_multi(eff_items, &attrs, &inner, is_list, depth),
        "text" | "flattened" => render_flattened_projected(eff_items, &attrs, &inner, is_list),
        "json" => {
            let _json_guard = projection::enter_json_printer(true);
            let has_proj = !inner.is_empty();
            let base_items: Vec<Value> = if !has_proj {
                eff_items.to_vec()
            } else {
                eff_items
                    .iter()
                    .map(|it| project_object_ctx(it, &inner, is_list))
                    .collect()
            };
            let transformed = apply_json_yaml_attrs(base_items, &attrs, true, has_proj);
            render_items(&transformed, "json", is_list, &eff_sort_by)
        }
        "yaml" | "default" | "" => {
            let has_proj = !inner.is_empty();
            let base_items: Vec<Value> = if !has_proj {
                eff_items.to_vec()
            } else {
                eff_items
                    .iter()
                    .map(|it| project_object_ctx(it, &inner, is_list))
                    .collect()
            };
            let transformed = apply_json_yaml_attrs(base_items, &attrs, false, has_proj);
            let yaml_ver = extract_attr_value(&attrs, "version");
            // Upstream `yaml_printer.py:77-78, 149-165`: single-resource `yaml(...)` projecting to
            // `None` emits `\n  null\n` (or `%YAML <ver>\n---\n  null\n` with `version=`).
            if !is_list && has_proj && transformed.first() == Some(&Value::Null) {
                if let Some(ver) = yaml_ver.filter(|s| !s.is_empty()) {
                    return format!("%YAML {ver}\n---\n  null\n");
                }
                return "\n  null\n".to_string();
            }
            let body = if yaml_ver.as_deref() == Some("1.1") {
                YAML_VERSION_1_1.with(|c| c.set(true));
                let res = render_items(&transformed, "yaml", is_list, &eff_sort_by);
                YAML_VERSION_1_1.with(|c| c.set(false));
                res
            } else {
                render_items(&transformed, "yaml", is_list, &eff_sort_by)
            };
            if let Some(ver) = yaml_ver
                && !ver.is_empty()
                && !body.is_empty()
            {
                if body.starts_with("---\n") {
                    let mut out = String::new();
                    for (idx, line) in body.split_inclusive('\n').enumerate() {
                        if line == "---\n" || (idx == 0 && line.starts_with("---")) {
                            out.push_str(&format!("%YAML {ver}\n"));
                        }
                        out.push_str(line);
                    }
                    out
                } else {
                    format!("%YAML {ver}\n---\n{body}")
                }
            } else {
                body
            }
        }
        _ => render_items(eff_items, "yaml", is_list, &eff_sort_by),
    }
}

fn apply_json_yaml_attrs(
    items: Vec<Value>,
    attrs: &[String],
    is_json: bool,
    has_projection: bool,
) -> Vec<Value> {
    let no_undefined = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-undefined" => Some(true),
            "undefined" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    // `null=` is a YAML-only printer attribute; JSON ignores it.
    let null_str = if is_json {
        None
    } else {
        attrs
            .iter()
            .rev()
            .find_map(|a| a.strip_prefix("null="))
            .map(unescape_format_attr)
    };
    let prune_nulls = no_undefined && !has_projection;
    if !prune_nulls && null_str.is_none() {
        return items;
    }
    fn transform_val(v: Value, prune_nulls: bool, null_str: Option<&str>) -> Option<Value> {
        match v {
            Value::Null => {
                if prune_nulls {
                    None
                } else if let Some(ns) = null_str {
                    // `yaml[null=null]` keeps YAML null unquoted (`null`, not `'null'`).
                    if ns == "null" {
                        Some(Value::Null)
                    } else {
                        Some(Value::String(ns.to_string()))
                    }
                } else {
                    Some(Value::Null)
                }
            }
            Value::Array(arr) => Some(Value::Array(
                arr.into_iter()
                    .filter_map(|e| transform_val(e, prune_nulls, null_str))
                    .collect(),
            )),
            Value::Object(map) => {
                let was_empty = map.is_empty();
                let mut out = serde_json::Map::new();
                for (k, val) in map {
                    if let Some(tv) = transform_val(val, prune_nulls, null_str) {
                        out.insert(k, tv);
                    }
                }
                if prune_nulls && !was_empty && out.is_empty() {
                    None
                } else {
                    Some(Value::Object(out))
                }
            }
            other => Some(other),
        }
    }
    items
        .into_iter()
        .map(|v| transform_val(v, prune_nulls, null_str.as_deref()).unwrap_or(Value::Null))
        .collect()
}

/// Project a resource JSON object down to only the keys requested in `json(...)` / `yaml(...)`,
/// applying any projection transforms (e.g. `.lower()`, `.yesno(...)`).
fn project_object(item: &Value, inner: &str) -> Value {
    project_object_ctx(item, inner, false)
}

fn project_object_ctx(item: &Value, inner: &str, is_list: bool) -> Value {
    let cols: Vec<projection::ColumnSpec> = projection::parse_columns(inner)
        .into_iter()
        .filter(projection::column_enabled_by_if)
        .collect();
    if cols.is_empty() {
        return Value::Null;
    }
    if cols.len() == 1 && (cols[0].key == "." || cols[0].key.is_empty()) {
        return if cols[0].transforms.is_empty() {
            // Upstream `ResourceProjector`: on list commands, `json(.)` / `yaml(.)` produces `null`
            // per element, whereas on single-resource commands (`config list`) it returns the object.
            if is_list && inner.trim() == "." {
                Value::Null
            } else {
                item.clone()
            }
        } else if cols[0].key == "." {
            projection::eval_column_value(item, &cols[0])
        } else {
            // Upstream `ResourceProjector`: top-level empty-key transforms (e.g. `json(firstof(...))`)
            // cannot attach to a projected dict key and produce `null`.
            let _ = projection::eval_column_value(item, &cols[0]);
            Value::Null
        };
    }
    let mut root = serde_json::Map::new();
    // Apply untransformed projections first, then transformed projections so a later ancestor
    // projection (`json(properties.core.account.upper(), properties.core)`) never overwrites
    // an earlier transformed descendant (matching upstream projection-tree evaluation).
    for c in cols.iter().filter(|c| c.transforms.is_empty()) {
        if let Some(val) = projection::lookup_single(item, &c.key) {
            if c.key.is_empty() || c.key == "." {
                return val;
            }
            insert_projected_path(&mut root, &c.key, val, Some(item));
        }
    }
    for c in cols.iter().filter(|c| !c.transforms.is_empty()) {
        let val = projection::eval_column_value(item, c);
        if !val.is_null() && !c.key.is_empty() {
            insert_projected_path(&mut root, &c.key, val, Some(item));
        }
    }
    if root.is_empty() {
        return Value::Null;
    }
    Value::Object(root)
}

fn shell_quote_config_value(s: &str) -> String {
    if !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'-' | b'.' | b'/' | b':' | b'@' | b'+' | b'%' | b',' | b'='
                )
        })
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

fn format_config_env_name(section_prefix: &str, key: &str) -> String {
    if section_prefix.is_empty() {
        key.to_string()
    } else {
        format!("{}_{key}", section_prefix.replace('.', "_"))
    }
}

fn render_config(items: &[Value], attrs: &[String]) -> String {
    // Python gcloud ConfigPrinter evaluates `export`/`no-export` and `unset`/`no-unset`
    // as independent last-wins boolean attributes, with `if export:` taking precedence over `elif unset:`.
    let is_export = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "export" => Some(true),
            "no-export" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let is_unset = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "unset" => Some(true),
            "no-unset" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    fn emit_config_array(
        arr: &[Value],
        section_prefix: &str,
        is_export: bool,
        is_unset: bool,
        out: &mut String,
    ) {
        if arr.is_empty() {
            return;
        }
        let has_scalars = arr
            .iter()
            .any(|v| !matches!(v, Value::Object(_) | Value::Array(_)));
        if has_scalars && !is_export && !is_unset && !section_prefix.is_empty() {
            out.push_str(&format!("[{section_prefix}]\n"));
        }
        for (idx, elem) in arr.iter().enumerate() {
            let env_name = format_config_env_name(section_prefix, &format!("I{idx}"));
            match elem {
                Value::Object(sub) => {
                    // Upstream `config_printer.py:128-133, 151-156`: `export`/`unset` emit dict
                    // elements directly under `section_prefix` without a numeric index.
                    let next = if is_export || is_unset {
                        section_prefix.to_string()
                    } else if section_prefix.is_empty() {
                        format!("{idx}")
                    } else {
                        format!("{section_prefix}.{idx}")
                    };
                    emit_config_map(sub, &next, is_export, is_unset, out);
                }
                Value::Array(sub_arr) => {
                    let seg = if is_export || is_unset {
                        format!("I{idx}")
                    } else {
                        format!("{idx}")
                    };
                    let next = if section_prefix.is_empty() {
                        seg
                    } else {
                        format!("{section_prefix}.{seg}")
                    };
                    emit_config_array(sub_arr, &next, is_export, is_unset, out);
                }
                Value::Null => {
                    if is_export {
                        out.push_str(&format!("{env_name} (unset)\n"));
                    } else if is_unset {
                        out.push_str(&format!("unset {env_name}\n"));
                    } else {
                        out.push_str(&format!("{idx} (unset)\n"));
                    }
                }
                other => {
                    if is_export {
                        let val = shell_quote_config_value(&projection::scalar_to_string(other));
                        out.push_str(&format!("export {env_name}={val}\n"));
                    } else if is_unset {
                        out.push_str(&format!("unset {env_name}\n"));
                    } else {
                        out.push_str(&format!(
                            "{idx} = {}\n",
                            projection::scalar_to_string(other)
                        ));
                    }
                }
            }
        }
    }

    fn emit_config_map(
        map: &serde_json::Map<String, Value>,
        section_prefix: &str,
        is_export: bool,
        is_unset: bool,
        out: &mut String,
    ) {
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort();
        if is_export || is_unset {
            // Upstream `config_printer.py`: `export` and `unset` emit keys in unified sorted order.
            for k in keys {
                let v = &map[k];
                match v {
                    Value::Object(sub) => {
                        let next_prefix = if section_prefix.is_empty() {
                            k.clone()
                        } else {
                            format!("{section_prefix}.{k}")
                        };
                        emit_config_map(sub, &next_prefix, is_export, is_unset, out);
                    }
                    Value::Array(arr) => {
                        let next_prefix = if section_prefix.is_empty() {
                            k.clone()
                        } else {
                            format!("{section_prefix}.{k}")
                        };
                        emit_config_array(arr, &next_prefix, is_export, is_unset, out);
                    }
                    Value::Null => {
                        let env_name = format_config_env_name(section_prefix, k);
                        if is_export {
                            out.push_str(&format!("{env_name} (unset)\n"));
                        } else {
                            out.push_str(&format!("unset {env_name}\n"));
                        }
                    }
                    other => {
                        let env_name = format_config_env_name(section_prefix, k);
                        if is_export {
                            let val =
                                shell_quote_config_value(&projection::scalar_to_string(other));
                            out.push_str(&format!("export {env_name}={val}\n"));
                        } else {
                            out.push_str(&format!("unset {env_name}\n"));
                        }
                    }
                }
            }
            return;
        }
        let mut scalar_keys = Vec::new();
        let mut sub_keys = Vec::new();
        for k in keys {
            if matches!(map[k], Value::Object(_) | Value::Array(_)) {
                sub_keys.push(k);
            } else {
                scalar_keys.push(k);
            }
        }
        if !scalar_keys.is_empty() {
            if !is_export && !is_unset && !section_prefix.is_empty() {
                out.push_str(&format!("[{section_prefix}]\n"));
            }
            for k in scalar_keys {
                let v = &map[k];
                let env_name = format_config_env_name(section_prefix, k);
                match v {
                    Value::Null => {
                        if is_export {
                            out.push_str(&format!("{env_name} (unset)\n"));
                        } else if is_unset {
                            out.push_str(&format!("unset {env_name}\n"));
                        } else {
                            out.push_str(&format!("{k} (unset)\n"));
                        }
                    }
                    other => {
                        if is_export {
                            let val =
                                shell_quote_config_value(&projection::scalar_to_string(other));
                            out.push_str(&format!("export {env_name}={val}\n"));
                        } else if is_unset {
                            out.push_str(&format!("unset {env_name}\n"));
                        } else {
                            out.push_str(&format!(
                                "{k} = {}\n",
                                projection::scalar_to_string(other)
                            ));
                        }
                    }
                }
            }
        }
        for k in sub_keys {
            let next_prefix = if section_prefix.is_empty() {
                k.clone()
            } else {
                format!("{section_prefix}.{k}")
            };
            match &map[k] {
                Value::Object(sub) => {
                    emit_config_map(sub, &next_prefix, is_export, is_unset, out);
                }
                Value::Array(arr) => {
                    emit_config_array(arr, &next_prefix, is_export, is_unset, out);
                }
                _ => {}
            }
        }
    }
    let title = extract_attr_value(attrs, "title");
    let mut body = String::new();
    for item in items {
        if let Value::Object(map) = item {
            emit_config_map(map, "", is_export, is_unset, &mut body);
        }
    }
    if let Some(t) = title {
        format!("{t}\n{body}")
    } else {
        body
    }
}

pub(crate) fn py_str_value(v: &Value) -> String {
    match v {
        Value::String(s) => {
            if let Some((_, bytes)) = projection::decode_py_bytes_sentinel(s) {
                projection::format_py_bytes_repr(&bytes)
            } else {
                s.clone()
            }
        }
        other => py_repr_value(other),
    }
}

pub(crate) fn py_ascii_value(v: &Value) -> String {
    let repr = py_repr_value(v);
    let mut out = String::with_capacity(repr.len());
    for ch in repr.chars() {
        let code = ch as u32;
        if code < 0x80 {
            out.push(ch);
        } else if code <= 0xFF {
            out.push_str(&format!("\\x{code:02x}"));
        } else if code <= 0xFFFF {
            out.push_str(&format!("\\u{code:04x}"));
        } else {
            out.push_str(&format!("\\U{code:08x}"));
        }
    }
    out
}

fn py_repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if s.contains('\'') && !s.contains('"') {
                let escaped = s
                    .replace('\\', "\\\\")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r")
                    .replace('\t', "\\t");
                format!("\"{escaped}\"")
            } else {
                let escaped = s
                    .replace('\\', "\\\\")
                    .replace('\'', "\\'")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r")
                    .replace('\t', "\\t");
                format!("'{escaped}'")
            }
        }
        Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(py_repr_value).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    let ks = py_repr_value(&Value::String(k.clone()));
                    format!("{ks}: {}", py_repr_value(&map[k]))
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn py_cell_repr(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                n.to_string()
            } else if let Some(f) = n.as_f64() {
                projection::format_default_float(f)
            } else {
                n.to_string()
            }
        }
        Value::String(s) => {
            if let Some((_, bytes)) = projection::decode_py_bytes_sentinel(s) {
                projection::format_py_bytes_repr(&bytes)
            } else {
                s.clone()
            }
        }
        Value::Array(_) | Value::Object(_) => py_repr_value(v),
    }
}

fn render_python_object(items: &[Value], attrs: &[String], is_list: bool) -> String {
    let format_top = |v: &Value| -> String {
        match v {
            Value::String(s) => {
                if let Some((_, bytes)) = projection::decode_py_bytes_sentinel(s) {
                    projection::format_py_bytes_repr(&bytes)
                } else {
                    s.clone()
                }
            }
            other => py_repr_value(other),
        }
    };
    let sep = extract_attr_value(attrs, "separator");
    let term = extract_attr_value(attrs, "terminator");
    if is_list {
        let mut out = String::new();
        for (i, item) in items.iter().enumerate() {
            if i > 0
                && let Some(ref s) = sep
            {
                out.push_str(s);
                out.push('\n');
            }
            out.push_str(&format_top(item));
            if let Some(ref t) = term {
                out.push_str(t);
                out.push('\n');
            }
        }
        out
    } else if let Some(first) = items.first() {
        let mut out = format_top(first);
        if let Some(ref t) = term {
            out.push_str(t);
            out.push('\n');
        }
        out
    } else {
        String::new()
    }
}

fn strip_one_quote_pair(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn extract_attr_value(attrs: &[String], key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    let neg = format!("no-{key}");
    for a in attrs.iter().rev() {
        if a == &neg {
            return None;
        }
        if let Some(rest) = a.strip_prefix(&prefix) {
            return Some(unescape_format_attr(rest));
        }
    }
    None
}

fn parse_multi_column(spec: &str) -> Option<(String, String)> {
    let parts = projection::split_top_level(spec, ':');
    let key = parts.first()?.trim();
    if key.is_empty() {
        return None;
    }
    for attr in parts.iter().skip(1) {
        let a = attr.trim();
        if let Some(rest) = a.strip_prefix("format=") {
            return Some((key.to_string(), strip_one_quote_pair(rest).to_string()));
        }
    }
    None
}

fn render_multi(
    items: &[Value],
    attrs: &[String],
    inner: &str,
    is_list: bool,
    depth: usize,
) -> String {
    if depth >= MAX_FORMAT_DEPTH {
        return String::new();
    }
    let separator = extract_attr_value(attrs, "separator");
    let terminator = extract_attr_value(attrs, "terminator");
    let mut out = String::new();
    let cols: Vec<projection::ColumnSpec> = projection::parse_columns(inner)
        .into_iter()
        .filter(|c| c.subformat.is_some() && projection::column_enabled_by_if(c))
        .collect();
    for item in items {
        for (col_idx, col) in cols.iter().enumerate() {
            let Some(ref sub_fmt) = col.subformat else {
                continue;
            };
            if (col_idx != 0 || is_list)
                && let Some(ref sep) = separator
            {
                out.push_str(sep);
            }
            let val = projection::eval_column_value(item, col);
            // Upstream `MultiPrinter._AddRecord` always invokes `printer.Print(val)`, which calls
            // `Finish()` even when `val` is falsy (e.g. `json` emits `[]\n`).
            let rendered = if is_python_falsy(&val) {
                render_items_depth(&[], sub_fmt, true, &[], depth + 1)
            } else if let Value::Array(arr) = val {
                render_items_depth(&arr, sub_fmt, true, &[], depth + 1)
            } else {
                render_items_depth(&[val], sub_fmt, false, &[], depth + 1)
            };
            out.push_str(&rendered);
        }
        if let Some(ref term) = terminator {
            out.push_str(term);
        }
    }
    out
}

fn insert_projected_path(
    map: &mut serde_json::Map<String, Value>,
    path: &str,
    val: Value,
    source_root: Option<&Value>,
) {
    let raw_parts_initial = projection::split_path_segments(path);
    // R26-S3-24: Expand bracket string keys (`properties['core']`, `properties[core]`) into
    // consecutive object path segments while keeping `[]` and integer `[0]` / `[-1]` subscripts.
    let mut raw_parts: Vec<String> = Vec::with_capacity(raw_parts_initial.len());
    for seg in raw_parts_initial {
        let mut rem = seg.as_str();
        while let Some(open) = rem.find('[') {
            if let Some(close_rel) = rem[open + 1..].find(']') {
                let head = &rem[..open];
                let inside = rem[open + 1..open + 1 + close_rel].trim();
                let after = &rem[open + 1 + close_rel + 1..];
                if inside.is_empty() || inside.parse::<isize>().is_ok() {
                    raw_parts.push(rem[..open + 1 + close_rel + 1].to_string());
                    rem = after;
                } else {
                    if !head.is_empty() {
                        raw_parts.push(head.to_string());
                    }
                    let unq = projection::unquote_unescape(inside);
                    raw_parts.push(unq);
                    rem = after;
                }
            } else {
                break;
            }
        }
        if !rem.is_empty() {
            raw_parts.push(rem.to_string());
        }
    }
    if raw_parts.len() > MAX_FORMAT_DEPTH {
        return;
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ArrKind {
        None,
        Whole,
        Index(isize),
    }
    fn segment_arr_kind(seg: &str) -> ArrKind {
        if let Some(open) = seg.find('[')
            && let Some(close) = seg[open + 1..].find(']')
        {
            let inside = seg[open + 1..open + 1 + close].trim();
            if inside.is_empty() {
                return ArrKind::Whole;
            }
            if let Ok(idx) = inside.parse::<isize>() {
                return ArrKind::Index(idx);
            }
        }
        ArrKind::None
    }
    fn resolve_arr_index(raw_idx: isize, src_arr_len: Option<usize>) -> Option<usize> {
        let len = src_arr_len?;
        let resolved = if raw_idx >= 0 {
            raw_idx as usize
        } else {
            let p = (len as isize).checked_add(raw_idx)?;
            if p < 0 {
                return None;
            }
            p as usize
        };
        if resolved < len { Some(resolved) } else { None }
    }
    fn insert_segs(
        map: &mut serde_json::Map<String, Value>,
        segs: &[String],
        val: Value,
        src: Option<&Value>,
    ) {
        if segs.is_empty() {
            return;
        }
        let arr_kind = segment_arr_kind(&segs[0]);
        let clean_key = match segs[0].find('[') {
            Some(idx) => &segs[0][..idx],
            None => segs[0].as_str(),
        };
        let src_field = src
            .and_then(|v| v.as_object())
            .and_then(|o| o.get(clean_key));
        let src_arr = src_field.and_then(|v| v.as_array());
        if segs.len() == 1 {
            match arr_kind {
                ArrKind::Index(raw_idx) => {
                    if let Some(idx) = resolve_arr_index(raw_idx, src_arr.map(|a| a.len())) {
                        let entry = map
                            .entry(clean_key.to_string())
                            .or_insert_with(|| Value::Array(Vec::new()));
                        if !entry.is_array() {
                            *entry = Value::Array(Vec::new());
                        }
                        if let Value::Array(arr) = entry {
                            if idx >= arr.len() {
                                arr.resize(idx + 1, Value::Null);
                            }
                            arr[idx] = val;
                        }
                    }
                }
                ArrKind::Whole | ArrKind::None => {
                    map.insert(clean_key.to_string(), val);
                }
            }
            return;
        }
        match arr_kind {
            ArrKind::Whole => {
                // Upstream `resource_projector.py:_ProjectDict`: `[]` only projects arrays,
                // never dict values (e.g. `json(properties[].zone)` -> `[null]`).
                if src_arr.is_none() {
                    return;
                }
                let entry = map
                    .entry(clean_key.to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if !entry.is_array() {
                    *entry = Value::Array(Vec::new());
                }
                if let Value::Array(arr) = entry {
                    let vals = match val {
                        Value::Array(v) => v,
                        other => vec![other],
                    };
                    for (i, item_val) in vals.into_iter().enumerate() {
                        if i >= arr.len() {
                            arr.resize_with(i + 1, || Value::Object(serde_json::Map::new()));
                        }
                        if !arr[i].is_object() {
                            arr[i] = Value::Object(serde_json::Map::new());
                        }
                        let src_elem = src_arr.and_then(|a| a.get(i));
                        if let Value::Object(sub) = &mut arr[i] {
                            insert_segs(sub, &segs[1..], item_val, src_elem);
                        }
                    }
                }
            }
            ArrKind::Index(raw_idx) => {
                if let Some(idx) = resolve_arr_index(raw_idx, src_arr.map(|a| a.len())) {
                    let entry = map
                        .entry(clean_key.to_string())
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if !entry.is_array() {
                        *entry = Value::Array(Vec::new());
                    }
                    if let Value::Array(arr) = entry {
                        if idx >= arr.len() {
                            arr.resize(idx + 1, Value::Null);
                        }
                        if !arr[idx].is_object() {
                            arr[idx] = Value::Object(serde_json::Map::new());
                        }
                        let src_elem = src_arr.and_then(|a| a.get(idx));
                        if let Value::Object(sub) = &mut arr[idx] {
                            insert_segs(sub, &segs[1..], val, src_elem);
                        }
                    }
                }
            }
            ArrKind::None => {
                let entry = map
                    .entry(clean_key.to_string())
                    .or_insert_with(|| Value::Object(serde_json::Map::new()));
                if let Value::Object(sub) = entry {
                    insert_segs(sub, &segs[1..], val, src_field);
                }
            }
        }
    }
    insert_segs(map, &raw_parts, val, source_root);
}

fn split_top_level_preserving_empty(input: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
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
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            escaped = true;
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
    out.push(cur);
    out
}

fn camel_to_snake_key(k: &str) -> String {
    let mut out = String::with_capacity(k.len() + 4);
    for (i, ch) in k.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('.') && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn collect_flattened_triples(val: &Value, prefix: &str, out: &mut Vec<(String, String, String)>) {
    match val {
        Value::Object(map) => {
            if map.is_empty() {
                if !prefix.is_empty() {
                    out.push((camel_to_snake_key(prefix), prefix.to_string(), "{}".into()));
                }
                return;
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                collect_flattened_triples(&map[k], &next, out);
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                if !prefix.is_empty() {
                    out.push((camel_to_snake_key(prefix), prefix.to_string(), "[]".into()));
                }
                return;
            }
            for (idx, elem) in arr.iter().enumerate() {
                let next = format!("{prefix}[{idx}]");
                collect_flattened_triples(elem, &next, out);
            }
        }
        Value::Null => {
            if !prefix.is_empty() {
                out.push((
                    camel_to_snake_key(prefix),
                    prefix.to_string(),
                    "None".into(),
                ));
            }
        }
        other => {
            let s = projection::scalar_to_string(other);
            out.push((camel_to_snake_key(prefix), prefix.to_string(), s));
        }
    }
}

fn render_flattened_projected(
    items: &[Value],
    attrs: &[String],
    inner: &str,
    is_list: bool,
) -> String {
    let no_pad = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-pad" => Some(true),
            "pad" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let sep = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("separator="))
        .map(|raw| {
            if raw.trim().is_empty() {
                "None".to_string()
            } else {
                unescape_format_attr(raw)
            }
        })
        .unwrap_or_else(|| ": ".to_string());
    let cols = projection::parse_columns(inner);
    if cols.is_empty() {
        let mut out = String::new();
        for item in items {
            let mut pairs: Vec<(String, String)> = Vec::new();
            collect_flattened_pairs(item, "", &mut pairs);
            pairs.sort_by(|a, b| compare_flattened_keys(&a.0, &b.0));
            if pairs.is_empty() {
                continue;
            }
            if is_list {
                out.push_str("---\n");
            }
            let max_k = pairs
                .iter()
                .map(|(k, _)| console_display_width(k))
                .max()
                .unwrap_or(0);
            for (k, v) in pairs {
                let k_w = console_display_width(&k);
                let pad = if no_pad { 0 } else { max_k.saturating_sub(k_w) };
                let v_escaped = escape_flattened_value(&v);
                out.push_str(&format!("{k}{sep}{}{v_escaped}\n", " ".repeat(pad)));
            }
        }
        return out;
    }
    let mut out = String::new();
    for item in items {
        let mut triples: Vec<(String, String, String)> = Vec::new();
        for c in &cols {
            if !projection::column_enabled_by_if(c) {
                continue;
            }
            let val = projection::eval_column_value(item, c);
            match val {
                Value::Object(ref map) if map.is_empty() => {
                    let display_key = c.label.to_ascii_lowercase();
                    let sort_key = camel_to_snake_key(&c.key);
                    triples.push((sort_key, display_key, "{}".to_string()));
                }
                Value::Array(ref arr) if arr.is_empty() => {
                    let display_key = c.label.to_ascii_lowercase();
                    let sort_key = camel_to_snake_key(&c.key);
                    triples.push((sort_key, display_key, "[]".to_string()));
                }
                Value::Object(_) | Value::Array(_) => {
                    // Upstream `flattened_printer.py:60-64`: nested keys retain their full dotted
                    // key path (parent dict `:label=` does not rewrite child key prefixes).
                    collect_flattened_triples(&val, &c.key, &mut triples);
                }
                Value::Null => {
                    // Omit missing/undefined keys (matching upstream resource_projector + flattened_printer),
                    // while emitting explicit JSON null values as `None`.
                    if c.transforms.is_empty() && projection::lookup_single(item, &c.key).is_none()
                    {
                        continue;
                    }
                    let display_key = c.label.to_ascii_lowercase();
                    let sort_key = camel_to_snake_key(&c.key);
                    triples.push((sort_key, display_key, "None".to_string()));
                }
                _ => {
                    let v = projection::scalar_to_string(&val);
                    let display_key = c.label.to_ascii_lowercase();
                    let sort_key = camel_to_snake_key(&c.key);
                    triples.push((sort_key, display_key, v));
                }
            }
        }
        triples.sort_by(|a, b| compare_flattened_keys(&a.0, &b.0));
        if triples.is_empty() {
            if is_list {
                out.push_str("---\n");
            }
            out.push_str(&format!("{sep}None\n"));
            continue;
        }
        if is_list {
            out.push_str("---\n");
        }
        let max_k = triples
            .iter()
            .map(|(_, k, _)| console_display_width(k))
            .max()
            .unwrap_or(0);
        for (_, k, v) in triples {
            let k_w = console_display_width(&k);
            let pad = if no_pad { 0 } else { max_k.saturating_sub(k_w) };
            let v_escaped = escape_flattened_value(&v);
            out.push_str(&format!("{k}{sep}{}{v_escaped}\n", " ".repeat(pad)));
        }
    }
    out
}

fn parse_format_expr(fmt: &str) -> (String, Vec<String>, String) {
    let (n, a, i, _) = parse_format_expr_full(fmt);
    (n, a, i)
}

fn find_matching_paren_delim(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, c) in s.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                in_quote = None;
            }
            continue;
        }
        if c == '\'' || c == '"' {
            in_quote = Some(c);
        } else if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn parse_format_expr_with_key_only(fmt: &str) -> (String, Vec<String>, String, String, String) {
    let mut name = String::new();
    let mut attrs = Vec::new();
    let mut inner = String::new();
    let mut key_only = String::new();

    let mut rest = fmt.trim();
    // Extract format name up to '[', '(', ':', or whitespace
    let split_idx = rest
        .find(|c: char| c == '[' || c == '(' || c == ':' || c.is_whitespace())
        .unwrap_or(rest.len());
    name.push_str(rest[..split_idx].trim());
    rest = rest[split_idx..].trim_start();

    let mut accumulated_aliases: std::collections::HashMap<String, DefaultAlias> =
        std::collections::HashMap::new();
    let expand_col_aliases =
        |raw_cols: &str, aliases: &mut std::collections::HashMap<String, DefaultAlias>| -> String {
            let mut expanded_parts: Vec<String> = Vec::new();
            for part in projection::split_top_level(raw_cols, ',') {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    expanded_parts.push(String::new());
                    continue;
                }
                let replaced = if !aliases.is_empty() {
                    let segs = projection::split_top_level(trimmed, ':');
                    if let Some(first) = segs.first() {
                        let fk = first.trim();
                        if let Some(entry) = aliases.get(fk) {
                            let mut rebuilt = entry.key.clone();
                            for s in &segs[1..] {
                                rebuilt.push(':');
                                rebuilt.push_str(s);
                            }
                            rebuilt
                        } else {
                            trimmed.to_string()
                        }
                    } else {
                        trimmed.to_string()
                    }
                } else {
                    trimmed.to_string()
                };
                // Harvest any `:alias=NAME` defined in this column for subsequent blocks
                let segs = projection::split_top_level(&replaced, ':');
                if let Some(expr_part) = segs.first() {
                    for seg in &segs[1..] {
                        if let Some(a) = seg.trim().strip_prefix("alias=") {
                            let a_clean = a.trim().trim_matches(|c| c == '\'' || c == '"');
                            if !a_clean.is_empty() {
                                aliases.insert(
                                    a_clean.to_string(),
                                    DefaultAlias {
                                        expr: expr_part.trim().to_string(),
                                        key: expr_part.trim().to_string(),
                                        label: None,
                                    },
                                );
                            }
                        }
                    }
                }
                expanded_parts.push(replaced);
            }
            if raw_cols.trim_end().ends_with(',') {
                expanded_parts.push(String::new());
            }
            expanded_parts.join(", ")
        };

    loop {
        if rest.starts_with('[')
            && let Some(close) = find_matching_bracket(rest)
        {
            let attr_str = &rest[1..close];
            attrs.extend(
                projection::split_top_level(attr_str, ',')
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            );
            rest = rest[close + 1..].trim();
        } else if let Some(after_colon) = rest.strip_prefix(':')
            && after_colon.starts_with('(')
            && let Some(close) = find_matching_paren_delim(after_colon)
        {
            let chunk = expand_col_aliases(&after_colon[1..close], &mut accumulated_aliases);
            if !chunk.is_empty() {
                if !key_only.is_empty() {
                    key_only.push_str(", ");
                }
                key_only.push_str(&chunk);
            }
            rest = after_colon[close + 1..].trim();
        } else if rest.starts_with('(')
            && let Some(close) = find_matching_paren_delim(rest)
        {
            if !inner.is_empty() {
                if !key_only.is_empty() {
                    key_only.push_str(", ");
                }
                key_only.push_str(&inner);
            }
            inner = expand_col_aliases(&rest[1..close], &mut accumulated_aliases);
            rest = rest[close + 1..].trim();
        } else {
            break;
        }
    }

    (name, attrs, inner, key_only, rest.to_string())
}

fn parse_format_expr_full(fmt: &str) -> (String, Vec<String>, String, String) {
    let (n, a, i, _, t) = parse_format_expr_with_key_only(fmt);
    (n, a, i, t)
}

fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, c) in s.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                in_quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => in_quote = Some(c),
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_python_falsy(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Number(n) => n.as_f64().is_none_or(|x| x == 0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
    }
}

/// Upstream `core/console/console_attr.py:492-527, 709-741` (`DisplayWidth` / `GetCharacterDisplayWidth`):
/// strip ANSI CSI sequences, count combining/format characters as 0, East Asian Wide/Fullwidth
/// characters (including CJK and wide emoji) as 2, and all other printable scalars as 1.
fn char_display_width(ch: char) -> usize {
    if ch.is_ascii() {
        return if ch.is_ascii_control() { 0 } else { 1 };
    }
    let ccc =
        icu_properties::CodePointMapData::<icu_properties::props::CanonicalCombiningClass>::new();
    if ccc.get(ch) != icu_properties::props::CanonicalCombiningClass::NotReordered {
        return 0;
    }
    let gc = icu_properties::CodePointMapData::<icu_properties::props::GeneralCategory>::new();
    if matches!(
        gc.get(ch),
        icu_properties::props::GeneralCategory::Format
            | icu_properties::props::GeneralCategory::Control
            | icu_properties::props::GeneralCategory::NonspacingMark
    ) {
        return 0;
    }
    let eaw = icu_properties::CodePointMapData::<icu_properties::props::EastAsianWidth>::new();
    if matches!(
        eaw.get(ch),
        icu_properties::props::EastAsianWidth::Fullwidth
            | icu_properties::props::EastAsianWidth::Wide
    ) {
        2
    } else {
        1
    }
}

fn line_display_width(line: &str) -> usize {
    let mut width = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
            continue;
        }
        width += char_display_width(c);
    }
    width
}

fn console_display_width(s: &str) -> usize {
    s.split('\n').map(line_display_width).max().unwrap_or(0)
}

fn py_center_pads(width: usize, text_len: usize) -> (usize, usize) {
    let pad = width.saturating_sub(text_len);
    let left = if !pad.is_multiple_of(2) && text_len.is_multiple_of(2) {
        pad / 2 + 1
    } else {
        pad / 2
    };
    (left, pad - left)
}

fn render_diff(items: &[Value], attrs: &[String], inner: &str, depth: usize) -> String {
    if depth >= MAX_FORMAT_DEPTH {
        return String::new();
    }
    let cols = projection::parse_columns(inner);
    let sub_fmt = extract_attr_value(attrs, "format").unwrap_or_else(|| "flattened".to_string());
    let title = extract_attr_value(attrs, "title");
    let mut out = String::new();
    for item in items {
        if let Some(ref t) = title {
            out.push_str(t);
            out.push('\n');
        }
        if cols.len() < 2 {
            continue;
        }
        let v_old = projection::eval_column_value(item, &cols[0]);
        let v_new = projection::eval_column_value(item, &cols[1]);
        let render_one = |v: &Value| -> String {
            if (sub_fmt == "flattened" || sub_fmt == "text")
                && !matches!(v, Value::Object(_) | Value::Array(_))
            {
                let s = if v.is_null() {
                    "None".to_string()
                } else {
                    projection::scalar_to_string(v)
                };
                format!(": {s}\n")
            } else if sub_fmt == "yaml" && !matches!(v, Value::Object(_) | Value::Array(_)) {
                let raw_y = format_yaml_single(v);
                let line = raw_y.trim_end_matches('\n');
                format!("\n  {line}\n")
            } else {
                render_items_depth(std::slice::from_ref(v), &sub_fmt, false, &[], depth + 1)
            }
        };
        let old_text = render_one(&v_old);
        let new_text = render_one(&v_new);
        let old_lines: Vec<&str> = old_text.split('\n').collect();
        let new_lines: Vec<&str> = new_text.split('\n').collect();
        if old_lines == new_lines {
            continue;
        }
        // Emit Python `difflib.unified_diff(old_lines, new_lines, n=3)` format (3-line context hunks;
        // header lines have trailing `\n` and `self._out.Print(line)` appends `\n`).
        out.push_str("--- \n\n+++ \n\n");
        let old_len = old_lines.len();
        let new_len = new_lines.len();
        let mut lcs = vec![vec![0usize; new_len + 1]; old_len + 1];
        for i in (0..old_len).rev() {
            for j in (0..new_len).rev() {
                if old_lines[i] == new_lines[j] {
                    lcs[i][j] = lcs[i + 1][j + 1] + 1;
                } else {
                    lcs[i][j] = lcs[i + 1][j].max(lcs[i][j + 1]);
                }
            }
        }
        // Build flat edit ops: (tag, old_idx, new_idx, line)
        let mut ops: Vec<(char, usize, usize, &str)> = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while i < old_len && j < new_len {
            if old_lines[i] == new_lines[j] {
                ops.push((' ', i, j, old_lines[i]));
                i += 1;
                j += 1;
            } else if lcs[i + 1][j] >= lcs[i][j + 1] {
                ops.push(('-', i, j, old_lines[i]));
                i += 1;
            } else {
                ops.push(('+', i, j, new_lines[j]));
                j += 1;
            }
        }
        while i < old_len {
            ops.push(('-', i, j, old_lines[i]));
            i += 1;
        }
        while j < new_len {
            ops.push(('+', i, j, new_lines[j]));
            j += 1;
        }
        // Group edit ops into 3-line-context unified hunks
        const CTX: usize = 3;
        let change_idxs: Vec<usize> = ops
            .iter()
            .enumerate()
            .filter_map(|(k, op)| if op.0 != ' ' { Some(k) } else { None })
            .collect();
        let mut hunks: Vec<(usize, usize)> = Vec::new();
        for ci in change_idxs {
            let start = ci.saturating_sub(CTX);
            let end = (ci + CTX + 1).min(ops.len());
            if let Some(last) = hunks.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else {
                hunks.push((start, end));
            }
        }
        for (h_start, h_end) in hunks {
            let slice = &ops[h_start..h_end];
            let old_start = slice.first().map(|o| o.1 + 1).unwrap_or(1);
            let new_start = slice.first().map(|o| o.2 + 1).unwrap_or(1);
            let old_count = slice.iter().filter(|o| o.0 != '+').count();
            let new_count = slice.iter().filter(|o| o.0 != '-').count();
            let fmt_range = |start: usize, count: usize| -> String {
                if count == 1 {
                    format!("{start}")
                } else if count == 0 {
                    format!("{},0", start.saturating_sub(1))
                } else {
                    format!("{start},{count}")
                }
            };
            out.push_str(&format!(
                "@@ -{} +{} @@\n\n",
                fmt_range(old_start, old_count),
                fmt_range(new_start, new_count)
            ));
            for &(tag, _, _, line) in slice {
                out.push(tag);
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

fn render_table(
    items: &[Value],
    attrs: &[String],
    inner: &str,
    sort_by: &[String],
    depth: usize,
) -> String {
    if items.is_empty() {
        return String::new();
    }
    let all_cols: Vec<projection::ColumnSpec> = projection::parse_columns(inner)
        .into_iter()
        .filter(projection::column_enabled_by_if)
        .collect();
    if all_cols.is_empty() {
        return String::new();
    }
    let subformat_cols: Vec<(usize, projection::ColumnSpec)> = all_cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.subformat.is_some())
        .map(|(i, c)| (i, c.clone()))
        .collect();
    let mut cols: Vec<projection::ColumnSpec> = all_cols
        .into_iter()
        .filter(|c| c.subformat.is_none())
        .collect();
    // Aggregate subformat mode: when ALL columns have `:format=` (no plain columns),
    // aggregate all items' subformat values into one list and render once without indentation!
    if cols.is_empty() && !subformat_cols.is_empty() {
        let mut out = String::new();
        for (_, sc) in &subformat_cols {
            if let Some(ref sf) = sc.subformat {
                let mut agg: Vec<Value> = Vec::new();
                for item in items {
                    let v = projection::eval_column_value(item, sc);
                    if is_python_falsy(&v) {
                        continue;
                    }
                    match v {
                        Value::Array(arr) => agg.extend(arr),
                        other => agg.push(other),
                    }
                }
                if !agg.is_empty() {
                    out.push_str(&render_items_depth(&agg, sf, true, sort_by, depth + 1));
                }
            }
        }
        return out;
    }
    let no_heading = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-heading" => Some(true),
            "heading" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let all_box = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "all-box" => Some(true),
            "no-all-box" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let boxed = all_box
        || attrs
            .iter()
            .rev()
            .find_map(|a| match a.as_str() {
                "box" => Some(true),
                "no-box" => Some(false),
                _ => None,
            })
            .unwrap_or(false);
    let pad: i64 = attrs
        .iter()
        .rev()
        .find_map(|a| {
            let raw = projection::unquote(a.strip_prefix("pad=")?);
            raw.parse::<i64>().ok().or_else(|| {
                raw.parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .map(|f| f.trunc() as i64)
            })
        })
        .unwrap_or(2)
        .clamp(-256, 256);
    let title = attrs
        .iter()
        .rev()
        .find_map(|a| {
            if a == "no-title" {
                Some(None)
            } else {
                a.strip_prefix("title=")
                    .map(|s| Some(unescape_format_attr(s)))
            }
        })
        .flatten();

    let mut rows: Vec<(usize, Vec<String>)> = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        rows.push((
            idx,
            cols.iter()
                .map(|c| {
                    let v = projection::eval_column_value(item, c);
                    py_cell_repr(&v)
                })
                .collect(),
        ));
    }

    // Drop `:optional` columns that are completely empty across all rows (matches Python gcloud)
    let keep_indices: Vec<usize> = cols
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.optional || rows.iter().any(|(_, r)| !r[*i].is_empty()))
        .map(|(i, _)| i)
        .collect();
    if keep_indices.len() < cols.len() {
        cols = keep_indices.iter().map(|&i| cols[i].clone()).collect();
        for (_, row) in &mut rows {
            *row = keep_indices.iter().map(|&i| row[i].clone()).collect();
        }
    }
    if cols.is_empty() && subformat_cols.is_empty() {
        return String::new();
    }
    // Upstream `table_printer.py`: suppress heading row/divider when all column labels are empty.
    let no_heading = no_heading || cols.iter().all(|c| c.label.is_empty());

    // Upstream `calliope/display.py` + `TablePrinter.Finish()`: `--sort-by` takes highest
    // precedence, and column `:sort=N:reverse` acts as secondary tie-breaker!
    {
        let mut sort_cols: Vec<(i64, usize, bool)> = cols
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| {
                if let Some(o) = c.sort_order {
                    Some((o, idx, c.reverse))
                } else if c.reverse {
                    Some((i64::MAX, idx, true))
                } else {
                    None
                }
            })
            .collect();
        sort_cols.sort_by_key(|x| (x.0, x.1));
        if !sort_cols.is_empty() || !sort_by.is_empty() {
            rows.sort_by(|(orig_a, a), (orig_b, b)| {
                for key in sort_by {
                    let (desc, field) = if let Some(k) = key.strip_prefix('~') {
                        (true, k)
                    } else {
                        (false, key.as_str())
                    };
                    let va = projection::lookup_single(&items[*orig_a], field)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let vb = projection::lookup_single(&items[*orig_b], field)
                        .map(|v| projection::scalar_to_string(&v))
                        .unwrap_or_default();
                    let ord = compare_gcloud_sort_values(&va, &vb);
                    let ord = if desc { ord.reverse() } else { ord };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                for &(_, idx, rev) in &sort_cols {
                    let ord = compare_gcloud_sort_values(&a[idx], &b[idx]);
                    let ord = if rev { ord.reverse() } else { ord };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                std::cmp::Ordering::Equal
            });
        }
    }

    let render_row_subformats = |item: &Value, out: &mut String| {
        for (_, sc) in &subformat_cols {
            if let Some(ref sf) = sc.subformat {
                let val = projection::eval_column_value(item, sc);
                if is_python_falsy(&val) {
                    continue;
                }
                let rendered = if let Value::Array(arr) = val {
                    render_items_depth(&arr, sf, true, &[], depth + 1)
                } else {
                    render_items_depth(&[val], sf, false, &[], depth + 1)
                };
                if !rendered.is_empty() {
                    let trimmed_r = rendered.strip_suffix('\n').unwrap_or(&rendered);
                    for line in trimmed_r.split('\n') {
                        out.push_str("    ");
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
        }
    };

    // Use Unicode char counts (and max line width for multi-line cells) consistently stripping `\r`
    let split_cell_lines = |s: &str| -> Vec<String> {
        let normalized = s.replace("\r\n", "\n").replace('\r', "");
        normalized.split('\n').map(|l| l.to_string()).collect()
    };
    let char_width = |s: &str| -> usize {
        split_cell_lines(s)
            .iter()
            .map(|l| line_display_width(l))
            .max()
            .unwrap_or(0)
    };
    let has_any_wrap = cols.iter().any(|c| c.wrap.is_some());
    let table_max_width = attrs
        .iter()
        .rev()
        .find_map(|a| {
            a.strip_prefix("width=")
                .and_then(|n| n.parse::<usize>().ok())
        })
        .filter(|&n| n > 0)
        .or_else(|| has_any_wrap.then_some(80));
    let table_margin = attrs
        .iter()
        .rev()
        .find_map(|a| {
            a.strip_prefix("margin=")
                .and_then(|n| n.parse::<usize>().ok())
        })
        .unwrap_or(0);
    let mut widths: Vec<usize> = cols
        .iter()
        .map(|c| {
            let hdr_w = if no_heading { 0 } else { char_width(&c.label) };
            c.width.map(|cw| cw.max(hdr_w)).unwrap_or(hdr_w)
        })
        .collect();
    for (_, row) in &rows {
        for (i, cell) in row.iter().enumerate() {
            let cw = char_width(cell);
            if cw > widths[i] {
                widths[i] = cw;
            }
        }
    }
    // Upstream `table_printer.py:505-535`: `:wrap=N` specifies MINIMUM width, wrapping only when
    // total table width exceeds `(width - margin)` (default terminal width = 80).
    if let Some(max_tw) = table_max_width
        && has_any_wrap
        && !widths.is_empty()
    {
        let effective_tw = max_tw.saturating_sub(table_margin);
        let overhead = if boxed {
            widths.len() * 3 + 1
        } else {
            widths.len().saturating_sub(1) * (pad.max(0) as usize)
        };
        let total_w: usize = widths.iter().sum::<usize>() + overhead;
        if total_w > effective_tw {
            let wrap_indices: Vec<usize> = cols
                .iter()
                .enumerate()
                .filter_map(|(i, c)| c.wrap.map(|_| i))
                .collect();
            let non_wrap_w: usize = widths
                .iter()
                .enumerate()
                .filter(|(i, _)| cols[*i].wrap.is_none())
                .map(|(_, w)| *w)
                .sum();
            let avail = effective_tw.saturating_sub(overhead + non_wrap_w);
            let share = avail / wrap_indices.len().max(1);
            for i in wrap_indices {
                let min_w = cols[i].wrap.unwrap_or(0);
                let target = share.max(min_w.min(widths[i])).max(1);
                if target < widths[i] {
                    widths[i] = target;
                    // Upstream `table_printer.py:592-603`: boxed tables do NOT wrap column headings.
                    if !no_heading && !boxed && char_width(&cols[i].label) > target {
                        cols[i].label = wrap_table_cell(&cols[i].label, target);
                    }
                    for (_, row) in &mut rows {
                        if char_width(&row[i]) > target {
                            row[i] = wrap_table_cell(&row[i], target);
                        }
                    }
                }
            }
        }
    }

    let mut out = String::new();

    if is_screen_reader_enabled() {
        if let Some(ref t) = title {
            out.push_str(t);
            out.push_str("\n\n");
        }
        for (row_pos, (orig_idx, row)) in rows.iter().enumerate() {
            if row_pos > 0 {
                out.push('\n');
            }
            for (i, cell) in row.iter().enumerate() {
                if no_heading {
                    out.push_str(cell);
                    out.push('\n');
                } else {
                    out.push_str(&format!("{}: {}\n", cols[i].label, cell));
                }
            }
            if !subformat_cols.is_empty() {
                render_row_subformats(&items[*orig_idx], &mut out);
            }
        }
        return out;
    }

    if boxed {
        let use_ascii_box = attrs
            .iter()
            .rev()
            .find_map(|a| match a.as_str() {
                "ascii" => Some(true),
                "utf-8" | "utf8" => Some(false),
                _ => None,
            })
            .unwrap_or(false);
        let (tl, tr, bl, br, h_ch, v_ch, tee_d, tee_u, tee_r, tee_l, cross) = if use_ascii_box {
            ("+", "+", "+", "+", "-", "|", "+", "+", "+", "+", "+")
        } else {
            ("┌", "┐", "└", "┘", "─", "│", "┬", "┴", "├", "┤", "┼")
        };
        if let Some(ref t) = title {
            let sum_w: usize = widths.iter().sum();
            let tw = console_display_width(t);
            if sum_w < tw && !widths.is_empty() && !has_any_wrap {
                let extra = tw.div_ceil(widths.len());
                for w in &mut widths {
                    *w += extra;
                }
            }
        }
        let inner_total_w =
            widths.iter().map(|w| w + 2).sum::<usize>() + widths.len().saturating_sub(1);
        let top_no_title: String = format!(
            "{tl}{}{tr}\n",
            widths
                .iter()
                .map(|w| h_ch.repeat(w + 2))
                .collect::<Vec<_>>()
                .join(tee_d)
        );
        let title_sep: String = format!(
            "{tee_r}{}{tee_l}\n",
            widths
                .iter()
                .map(|w| h_ch.repeat(w + 2))
                .collect::<Vec<_>>()
                .join(tee_d)
        );
        let mid: String = format!(
            "{tee_r}{}{tee_l}\n",
            widths
                .iter()
                .map(|w| h_ch.repeat(w + 2))
                .collect::<Vec<_>>()
                .join(cross)
        );
        let bot: String = format!(
            "{bl}{}{br}\n",
            widths
                .iter()
                .map(|w| h_ch.repeat(w + 2))
                .collect::<Vec<_>>()
                .join(tee_u)
        );
        let has_title = title.as_deref().is_some_and(|t| !t.is_empty());
        if let Some(t) = title {
            // Upstream `table_printer.py:562-568`: never splits `title` on `\n`; centers the
            // entire string once using console display width (`DisplayWidth` = max line width on `\n`,
            // or non-control display width matching `console_attr.DisplayWidth`).
            let tw = console_display_width(&t);
            let box_inner = if has_any_wrap {
                inner_total_w
            } else {
                inner_total_w.max(tw + 2)
            };
            out.push_str(&format!("{tl}{}{tr}\n", h_ch.repeat(box_inner)));
            let (pad_left, pad_right) = py_center_pads(box_inner, tw);
            out.push_str(&format!(
                "{v_ch}{}{}{}{v_ch}\n",
                " ".repeat(pad_left),
                t,
                " ".repeat(pad_right)
            ));
            out.push_str(if t.is_empty() {
                &top_no_title
            } else {
                &title_sep
            });
        } else {
            out.push_str(&top_no_title);
        }
        if !no_heading {
            let hdr_lines: Vec<Vec<String>> =
                cols.iter().map(|c| split_cell_lines(&c.label)).collect();
            let max_hdr = hdr_lines.iter().map(|v| v.len()).max().unwrap_or(1);
            for line_idx in 0..max_hdr {
                out.push_str(v_ch);
                for (i, hl) in hdr_lines.iter().enumerate() {
                    let seg = hl.get(line_idx).map(|s| s.as_str()).unwrap_or("");
                    let w = widths[i];
                    let (pad_left, pad_right) = py_center_pads(w, line_display_width(seg));
                    out.push_str(&format!(
                        " {}{}{} {v_ch}",
                        " ".repeat(pad_left),
                        seg,
                        " ".repeat(pad_right)
                    ));
                }
                out.push('\n');
            }
            out.push_str(&mid);
        }
        for (row_pos, (orig_idx, row)) in rows.iter().enumerate() {
            if !subformat_cols.is_empty() && row_pos > 0 {
                if has_title {
                    out.push_str(&title_sep);
                } else {
                    out.push_str(&top_no_title);
                }
            } else if all_box && row_pos > 0 {
                out.push_str(&mid);
            }
            let split_cells: Vec<Vec<String>> = row.iter().map(|c| split_cell_lines(c)).collect();
            let max_lines = split_cells.iter().map(|v| v.len()).max().unwrap_or(1);
            for line_idx in 0..max_lines {
                out.push_str(v_ch);
                for (i, cell_lines) in split_cells.iter().enumerate() {
                    let seg = cell_lines.get(line_idx).map(|s| s.as_str()).unwrap_or("");
                    let w = widths[i];
                    let seg_w = line_display_width(seg);
                    let pad_total = w.saturating_sub(seg_w);
                    if cols[i].align_center {
                        let (pl, pr) = py_center_pads(w, seg_w);
                        out.push_str(&format!(
                            " {}{}{} {v_ch}",
                            " ".repeat(pl),
                            seg,
                            " ".repeat(pr)
                        ));
                    } else if cols[i].align_right {
                        out.push_str(&format!(" {}{} {v_ch}", " ".repeat(pad_total), seg));
                    } else {
                        out.push_str(&format!(" {}{} {v_ch}", seg, " ".repeat(pad_total)));
                    }
                }
                out.push('\n');
            }
            if !subformat_cols.is_empty() {
                out.push_str(&bot);
                render_row_subformats(&items[*orig_idx], &mut out);
            }
        }
        if subformat_cols.is_empty() {
            out.push_str(&bot);
        }
        return out;
    }

    if let Some(t) = title {
        let sum_w: usize = widths.iter().sum();
        let tw = console_display_width(&t);
        if sum_w < tw && !widths.is_empty() && !has_any_wrap {
            let extra = tw.div_ceil(widths.len());
            for w in &mut widths {
                *w += extra;
            }
        }
        let pad_pos = pad.max(0) as usize;
        let table_width = widths
            .iter()
            .copied()
            .fold(0usize, usize::saturating_add)
            .saturating_add(widths.len().saturating_sub(1).saturating_mul(pad_pos));
        let (t_pad, _) = py_center_pads(table_width, tw);
        if t_pad > 0 {
            out.push_str(&" ".repeat(t_pad));
        }
        out.push_str(&t);
        out.push('\n');
    }

    if !no_heading && !cols.is_empty() {
        let hdr_lines: Vec<Vec<String>> = cols.iter().map(|c| split_cell_lines(&c.label)).collect();
        let max_hdr = hdr_lines.iter().map(|v| v.len()).max().unwrap_or(1);
        for line_idx in 0..max_hdr {
            let line_hdr: Vec<String> = hdr_lines
                .iter()
                .map(|hl| hl.get(line_idx).cloned().unwrap_or_default())
                .collect();
            let header_line = format_plain_row(&line_hdr, &widths, &cols, pad);
            out.push_str(header_line.trim_end());
            out.push('\n');
        }
    }
    for (orig_idx, row) in &rows {
        if !cols.is_empty() {
            let split_cells: Vec<Vec<String>> = row.iter().map(|c| split_cell_lines(c)).collect();
            let max_lines = split_cells.iter().map(|v| v.len()).max().unwrap_or(1);
            for line_idx in 0..max_lines {
                let line_row: Vec<String> = split_cells
                    .iter()
                    .map(|cl| cl.get(line_idx).cloned().unwrap_or_default())
                    .collect();
                let line = format_plain_row(&line_row, &widths, &cols, pad);
                out.push_str(line.trim_end());
                out.push('\n');
            }
        }
        if !subformat_cols.is_empty() {
            render_row_subformats(&items[*orig_idx], &mut out);
        }
    }
    out
}

fn wrap_table_cell(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return text.to_string();
    }
    let mut out_lines = Vec::new();
    for raw_line in text.split('\n') {
        if line_display_width(raw_line) <= max_width {
            out_lines.push(raw_line.to_string());
            continue;
        }
        let mut cur = String::new();
        for word in raw_line.split_whitespace() {
            let wlen = line_display_width(word);
            if cur.is_empty() {
                if wlen <= max_width {
                    cur.push_str(word);
                } else {
                    for ch in word.chars() {
                        let cw = char_display_width(ch);
                        if !cur.is_empty() && line_display_width(&cur) + cw > max_width {
                            out_lines.push(std::mem::take(&mut cur));
                        }
                        cur.push(ch);
                    }
                }
            } else if line_display_width(&cur) + 1 + wlen <= max_width {
                cur.push(' ');
                cur.push_str(word);
            } else {
                out_lines.push(std::mem::take(&mut cur));
                if wlen <= max_width {
                    cur.push_str(word);
                } else {
                    for ch in word.chars() {
                        let cw = char_display_width(ch);
                        if !cur.is_empty() && line_display_width(&cur) + cw > max_width {
                            out_lines.push(std::mem::take(&mut cur));
                        }
                        cur.push(ch);
                    }
                }
            }
        }
        if !cur.is_empty() {
            out_lines.push(cur);
        }
    }
    out_lines.join("\n")
}

fn format_plain_row(
    cells: &[String],
    widths: &[usize],
    cols: &[projection::ColumnSpec],
    pad: i64,
) -> String {
    let mut line = String::new();
    for (i, cell) in cells.iter().enumerate() {
        let cw = line_display_width(cell);
        let is_last = i + 1 == cells.len();
        let trailing_pad = if is_last {
            widths[i].saturating_sub(cw)
        } else {
            ((widths[i] as i64 - cw as i64) + pad).max(0) as usize
        };
        if is_last && !cols[i].align_right && !cols[i].align_center {
            line.push_str(cell);
        } else if cols[i].align_center {
            let (pl, pr) = py_center_pads(widths[i], cw);
            line.push_str(&" ".repeat(pl));
            line.push_str(cell);
            if !is_last {
                let extra = (pr as i64 + pad).max(0) as usize;
                line.push_str(&" ".repeat(extra));
            } else {
                line.push_str(&" ".repeat(pr));
            }
        } else if cols[i].align_right {
            let left_pad = widths[i].saturating_sub(cw);
            line.push_str(&" ".repeat(left_pad));
            line.push_str(cell);
            if !is_last {
                line.push_str(&" ".repeat(pad.max(0) as usize));
            }
        } else {
            line.push_str(cell);
            line.push_str(&" ".repeat(trailing_pad));
        }
    }
    line
}

fn unescape_format_attr(s: &str) -> String {
    let inner = strip_one_quote_pair(s);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('\'') => out.push('\''),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn eval_cell_csv_or_value(
    item: &Value,
    col: &projection::ColumnSpec,
    sep: &str,
    delimiter: &str,
    term: &str,
    quote: bool,
) -> String {
    let val = projection::eval_column_value(item, col);
    let q = |s: String| -> String {
        if quote {
            csv_escape(&s, sep, delimiter, term)
        } else {
            s
        }
    };
    match val {
        Value::Array(arr) => arr
            .iter()
            .map(|elem| {
                // Upstream `csv_printer.py`: falsy list elements (`None`, `False`, `0`, `""`, `[]`, `{}`)
                // render as `""`, while truthy elements render via Python `str(elem)` (`py_str_value`).
                let is_falsy = match elem {
                    Value::Null => true,
                    Value::Bool(b) => !*b,
                    Value::Number(n) => n.as_f64().is_none_or(|x| x == 0.0),
                    Value::String(s) => s.is_empty(),
                    Value::Array(a) => a.is_empty(),
                    Value::Object(m) => m.is_empty(),
                };
                let s = if is_falsy {
                    String::new()
                } else {
                    py_str_value(elem)
                };
                q(s)
            })
            .collect::<Vec<_>>()
            .join(delimiter),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| {
                let vs = py_str_value(v);
                q(format!("{k}={vs}"))
            })
            .collect::<Vec<_>>()
            .join(delimiter),
        other => q(projection::scalar_to_string(&other)),
    }
}

fn render_value(items: &[Value], attrs: &[String], inner: &str) -> String {
    let cols: Vec<projection::ColumnSpec> = projection::parse_columns(inner)
        .into_iter()
        .filter(projection::column_enabled_by_if)
        .collect();
    if cols.is_empty() {
        return String::new();
    }
    let quote = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "quote" => Some(true),
            "no-quote" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let sep = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("separator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\t".to_string());
    let term = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("terminator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\n".to_string());
    let delim = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("delimiter="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ";".to_string());
    let mut out = String::new();
    for item in items {
        let vals: Vec<String> = cols
            .iter()
            .map(|c| eval_cell_csv_or_value(item, c, &sep, &delim, &term, quote))
            .collect();
        out.push_str(&vals.join(&sep));
        out.push_str(&term);
    }
    out
}

fn render_csv(items: &[Value], attrs: &[String], inner: &str) -> String {
    if items.is_empty() {
        return String::new();
    }
    let cols: Vec<projection::ColumnSpec> = projection::parse_columns(inner)
        .into_iter()
        .filter(projection::column_enabled_by_if)
        .collect();
    if cols.is_empty() {
        return String::new();
    }
    let no_heading = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-heading" => Some(true),
            "heading" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let no_quote = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "no-quote" => Some(true),
            "quote" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let sep = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("separator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ",".to_string());
    let term = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("terminator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\n".to_string());
    let delim = attrs
        .iter()
        .rev()
        .find_map(|a| a.strip_prefix("delimiter="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ";".to_string());
    let no_heading = no_heading || cols.iter().all(|c| c.label.is_empty());
    let mut out = String::new();
    if !no_heading {
        let hdr: Vec<String> = cols
            .iter()
            .map(|c| {
                let s = c.label.to_ascii_lowercase();
                if no_quote {
                    s
                } else {
                    csv_escape(&s, &sep, &delim, &term)
                }
            })
            .collect();
        out.push_str(&hdr.join(&sep));
        out.push_str(&term);
    }
    for item in items {
        let row: Vec<String> = cols
            .iter()
            .map(|c| eval_cell_csv_or_value(item, c, &sep, &delim, &term, !no_quote))
            .collect();
        out.push_str(&row.join(&sep));
        out.push_str(&term);
    }
    out
}

fn csv_escape(s: &str, sep: &str, delim: &str, term: &str) -> String {
    // Upstream `csv_printer.py:68-71`: `"" in field` is True in Python, so empty separator/delimiter/terminator
    // forces quoting on every field.
    let needs_quote = s.contains(sep)
        || s.contains(delim)
        || s.contains(term)
        || s.contains('"')
        || s.chars().next().is_some_and(|c| c.is_whitespace())
        || s.chars().last().is_some_and(|c| c.is_whitespace());
    if needs_quote {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn render_bullet_list(items: &[Value], attrs: &[String], inner: &str) -> String {
    let cols: Vec<projection::ColumnSpec> = if inner.is_empty() {
        vec![]
    } else {
        projection::parse_columns(inner)
            .into_iter()
            .filter(projection::column_enabled_by_if)
            .collect()
    };
    let title = extract_attr_value(attrs, "title");
    let always_title = attrs
        .iter()
        .rev()
        .find_map(|a| match a.trim() {
            "always-display-title" => Some(true),
            "no-always-display-title" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let compact = attrs
        .iter()
        .rev()
        .find_map(|a| match a.as_str() {
            "compact" => Some(true),
            "no-compact" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let mut out = String::new();
    if let Some(t) = title
        && (!items.is_empty() || always_title)
    {
        out.push_str(&t);
        out.push('\n');
    }
    fn prune_list_value(v: &Value) -> Option<Value> {
        match v {
            Value::Null => None,
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for (k, val) in map {
                    if let Some(pruned) = prune_list_value(val) {
                        out.insert(k.clone(), pruned);
                    }
                }
                if out.is_empty() {
                    None
                } else {
                    Some(Value::Object(out))
                }
            }
            Value::Array(arr) => {
                let pruned: Vec<Value> = arr.iter().filter_map(prune_list_value).collect();
                Some(Value::Array(pruned))
            }
            other => Some(other.clone()),
        }
    }
    fn py_list_val_repr(v: &Value) -> String {
        match v {
            Value::Null => "None".to_string(),
            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => {
                if let Some((_, bytes)) = projection::decode_py_bytes_sentinel(s) {
                    projection::format_py_bytes_repr(&bytes)
                } else {
                    s.clone()
                }
            }
            Value::Array(_) | Value::Object(_) => {
                render_python_object(std::slice::from_ref(v), &[], false)
                    .trim_end_matches('\n')
                    .to_string()
            }
        }
    }
    for item in items {
        if cols.is_empty() {
            match item {
                Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort();
                    let entries: Vec<String> = keys
                        .into_iter()
                        .filter_map(|k| {
                            let pruned = prune_list_value(&map[k])?;
                            Some(format!("{k}: {}", py_list_val_repr(&pruned)))
                        })
                        .collect();
                    if compact {
                        if !entries.is_empty() {
                            out.push_str(&format!(" - {}\n", entries.join(" ")));
                        }
                    } else {
                        for (idx, line) in entries.into_iter().enumerate() {
                            if idx == 0 {
                                out.push_str(&format!(" - {line}\n"));
                            } else {
                                out.push_str(&format!("   {line}\n"));
                            }
                        }
                    }
                }
                _ => {
                    let line = projection::scalar_to_string(item);
                    out.push_str(&format!(" - {line}\n"));
                }
            }
        } else {
            let vals: Vec<String> = cols
                .iter()
                .filter_map(|c| {
                    let v = projection::eval_column_value(item, c);
                    if v.is_null() {
                        None
                    } else {
                        Some(py_list_val_repr(&v))
                    }
                })
                .collect();
            if vals.is_empty() {
                out.push_str(" - \n");
            } else if compact {
                out.push_str(&format!(" - {}\n", vals.join(" ")));
            } else {
                for (idx, v) in vals.into_iter().enumerate() {
                    if idx == 0 {
                        out.push_str(&format!(" - {v}\n"));
                    } else {
                        out.push_str(&format!("   {v}\n"));
                    }
                }
            }
        }
    }
    out
}

/// Find the first `": "` separator outside single- or double-quoted YAML keys.
fn find_unquoted_colon_space(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if b == b'\'' && i == 0 {
            in_single = true;
            i += 1;
            continue;
        }
        if b == b'"' && i == 0 {
            in_double = true;
            i += 1;
            continue;
        }
        if b == b':' && i + 1 < bytes.len() && bytes[i + 1] == b' ' {
            return Some(i);
        }
        i += 1;
    }
    None
}

thread_local! {
    static YAML_VERSION_1_1: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn is_yaml_1_1_bool_keyword(s: &str) -> bool {
    matches!(
        s,
        "y" | "Y"
            | "yes"
            | "Yes"
            | "YES"
            | "n"
            | "N"
            | "no"
            | "No"
            | "NO"
            | "on"
            | "On"
            | "ON"
            | "off"
            | "Off"
            | "OFF"
    )
}

fn format_yaml_single(item: &Value) -> String {
    let raw = serde_yaml_ng::to_string(item).unwrap_or_default();
    let is_yaml_1_1 = YAML_VERSION_1_1.with(|c| c.get());
    let ts_re = regex::Regex::new(
        r"^(\s*(?:(?:- )+|(?:- )*(?:'[^']+'|\x22[^\x22]+\x22|[^:\s]+): ))(\d{4}-\d{2}-\d{2}(?:T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})?)?)$",
    )
    .unwrap();
    let num_under_re = regex::Regex::new(
        r"^(\s*(?:(?:- )+|(?:- )*(?:'[^']+'|\x22[^\x22]+\x22|[^:\s]+): ))(\d+(?:_\d+)+)$",
    )
    .unwrap();

    // Process line-by-line while tracking literal/folded YAML block scalars (`|` / `>`)
    // so multi-line string payloads are NEVER modified by timestamp quoting or wrapping!
    let mut out = String::with_capacity(raw.len() + 64);
    let mut block_parent_indent: Option<isize> = None;
    for line in raw.split_inclusive('\n') {
        let has_nl = line.ends_with('\n');
        let body = line.strip_suffix('\n').unwrap_or(line);
        let indent = body.len() - body.trim_start_matches(' ').len();

        if let Some(parent_indent) = block_parent_indent {
            if body.trim().is_empty() || (indent as isize) > parent_indent {
                out.push_str(line);
                continue;
            }
            block_parent_indent = None;
        }

        // Check if this line starts a YAML block scalar (`key: |`, `key: |2-`, `- - |2+`, root `|-`, etc.)
        let is_block_header = |s: &str| -> bool {
            let mut chars = s.chars();
            let Some(style) = chars.next() else {
                return false;
            };
            if style != '|' && style != '>' {
                return false;
            }
            let rest: String = chars.collect();
            match rest.as_str() {
                "" | "-" | "+" => true,
                _ => {
                    let b = rest.as_bytes();
                    match b.len() {
                        1 => matches!(b[0], b'1'..=b'9'),
                        2 => {
                            (matches!(b[0], b'1'..=b'9') && matches!(b[1], b'-' | b'+'))
                                || (matches!(b[0], b'-' | b'+') && matches!(b[1], b'1'..=b'9'))
                        }
                        _ => false,
                    }
                }
            }
        };
        let trimmed = &body[indent..];
        let mut after_dashes = trimmed;
        let mut dash_prefix_len = 0usize;
        while let Some(rest) = after_dashes.strip_prefix("- ") {
            dash_prefix_len += 2;
            after_dashes = rest;
        }
        let starts_root_block = dash_prefix_len == 0 && is_block_header(trimmed);
        let starts_seq_scalar_block = dash_prefix_len > 0 && is_block_header(after_dashes.trim());
        let starts_mapping_block = find_unquoted_colon_space(after_dashes)
            .is_some_and(|cp| is_block_header(after_dashes[cp + 2..].trim()));
        if starts_root_block || starts_seq_scalar_block || starts_mapping_block {
            block_parent_indent = if starts_root_block {
                Some(-1)
            } else if starts_mapping_block {
                // For `- a: |-`, sibling keys start at `indent + dash_prefix_len`, NOT `indent`!
                Some((indent + dash_prefix_len) as isize)
            } else {
                // For `- - |-`, sibling sequence items start at `indent + dash_prefix_len - 2`!
                Some((indent + dash_prefix_len.saturating_sub(2)) as isize)
            };
            out.push_str(line);
            continue;
        }

        // R26-S3-14: Render `decode(base64)` Python `bytes` sentinel as YAML `!!binary |`.
        if let Some(marker_pos) = body.find("__GCLOUD_PY_BYTES_B64__:") {
            let b64_raw = &body[marker_pos + "__GCLOUD_PY_BYTES_B64__:".len()..];
            let b64 = b64_raw.trim_end_matches(['"', '\'']);
            if let Some(colon_sp) = find_unquoted_colon_space(&body[indent..]) {
                let key_prefix = &body[..indent + colon_sp + 2];
                let val_indent = " ".repeat(indent + 2);
                out.push_str(&format!("{key_prefix}!!binary |\n{val_indent}{b64}"));
            } else {
                let val_indent = " ".repeat(indent + 2);
                out.push_str(&format!(
                    "{}!!binary |\n{val_indent}{b64}",
                    " ".repeat(indent)
                ));
            }
            if has_nl {
                out.push('\n');
            }
            continue;
        }

        let mut quoted = if ts_re.is_match(body) {
            ts_re.replace(body, "$1'$2'").into_owned()
        } else if num_under_re.is_match(body) {
            num_under_re.replace(body, "$1'$2'").into_owned()
        } else if is_yaml_1_1
            && find_unquoted_colon_space(body)
                .is_some_and(|cp| is_yaml_1_1_bool_keyword(&body[cp + 2..]))
        {
            let cp = find_unquoted_colon_space(body).unwrap();
            format!("{}'{}'", &body[..cp + 2], &body[cp + 2..])
        } else if is_yaml_1_1
            && find_unquoted_colon_space(body).is_none()
            && is_yaml_1_1_bool_keyword(after_dashes.trim())
        {
            let seq_val = after_dashes.trim();
            let prefix_len = body.len() - seq_val.len();
            format!("{}'{seq_val}'", &body[..prefix_len])
        } else {
            // Upstream `yaml_printer.py:80-82`: render unquoted YAML float scalars via `TransformFloat`.
            let format_yaml_float_scalar = |scalar: &str| -> Option<String> {
                if scalar.is_empty()
                    || scalar.starts_with(['\'', '"'])
                    || !scalar.contains(['.', 'e', 'E'])
                {
                    return None;
                }
                let f = scalar.parse::<f64>().ok().filter(|x| x.is_finite())?;
                Some(projection::format_default_float(f))
            };
            if let Some(cp) = find_unquoted_colon_space(body) {
                let val_s = &body[cp + 2..];
                if let Some(formatted_f) = format_yaml_float_scalar(val_s) {
                    format!("{}{formatted_f}", &body[..cp + 2])
                } else {
                    body.to_string()
                }
            } else {
                let seq_val = after_dashes.trim();
                if let Some(formatted_f) = format_yaml_float_scalar(seq_val) {
                    let prefix_len = body.len() - seq_val.len();
                    format!("{}{formatted_f}", &body[..prefix_len])
                } else {
                    body.to_string()
                }
            }
        };
        // PyYAML uses double quotes instead of single-quoted `''` escaping when a quoted scalar
        // contains a single quote and no double quotes (e.g. `"'quoted'"` instead of `'''quoted'''`).
        if let Some(colon_pos) = find_unquoted_colon_space(&quoted) {
            let val_s = &quoted[colon_pos + 2..];
            if val_s.starts_with('\'')
                && val_s.ends_with('\'')
                && val_s.len() >= 2
                && val_s[1..val_s.len() - 1].contains("''")
                && !val_s.contains('"')
                && !val_s.contains('\\')
            {
                let unescaped = val_s[1..val_s.len() - 1].replace("''", "'");
                quoted = format!("{}\"{}\"", &quoted[..colon_pos + 2], unescaped);
            }
        } else if quoted.starts_with('\'')
            && quoted.ends_with('\'')
            && quoted.len() >= 2
            && quoted[1..quoted.len() - 1].contains("''")
            && !quoted.contains('"')
            && !quoted.contains('\\')
        {
            let unescaped = quoted[1..quoted.len() - 1].replace("''", "'");
            quoted = format!("\"{unescaped}\"");
        }

        let wrapped = wrap_yaml_single_line(&quoted);
        out.push_str(&wrapped);
        if has_nl {
            out.push('\n');
        }
    }
    out
}

/// Match PyYAML's `best_width = 80` wrapping on a single long plain/single-quoted scalar line.
fn wrap_yaml_single_line(body: &str) -> String {
    if body.len() <= 80 {
        return body.to_string();
    }
    let indent = body.len() - body.trim_start_matches(' ').len();
    let trimmed = &body[indent..];
    let mut after_dashes = trimmed;
    let mut dash_prefix_len = 0usize;
    while let Some(rest) = after_dashes.strip_prefix("- ") {
        dash_prefix_len += 2;
        after_dashes = rest;
    }
    let Some(rel_colon) = find_unquoted_colon_space(after_dashes) else {
        return body.to_string();
    };
    let colon_pos = dash_prefix_len + rel_colon;
    let key_part = &trimmed[..colon_pos + 2];
    let val_part = &trimmed[colon_pos + 2..];
    // Only wrap plain or single-quoted scalar values containing single spaces (skip block/flow/double-quoted
    // and multi-space runs where YAML line-folding would collapse whitespace)
    if !val_part.contains(' ')
        || val_part.contains("  ")
        || val_part.starts_with('"')
        || val_part.starts_with('|')
        || val_part.starts_with('>')
        || val_part.starts_with('[')
        || val_part.starts_with('{')
    {
        return body.to_string();
    }
    // Account for all leading `- ` sequence prefixes so continuation lines indent strictly past the mapping key.
    let cont_spaces = indent + dash_prefix_len + 2;
    let mut out = String::with_capacity(body.len() + 16);
    let cont_indent = " ".repeat(cont_spaces);
    let prefix = format!("{}{}", &body[..indent], key_part);
    let mut col = prefix.len();
    out.push_str(&prefix);
    for (idx, word) in val_part.split(' ').enumerate() {
        if idx == 0 {
            out.push_str(word);
            col += word.len();
        } else if col > 80 {
            out.push('\n');
            out.push_str(&cont_indent);
            out.push_str(word);
            col = cont_spaces + word.len();
        } else {
            out.push(' ');
            out.push_str(word);
            col += 1 + word.len();
        }
    }
    out
}

/// Recursively sort all JSON object keys alphabetically to match Python gcloud's canonical output.
pub fn sort_json_keys(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                out.insert(k.clone(), sort_json_keys(&map[k]));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(sort_json_keys).collect()),
        other => other.clone(),
    }
}

fn escape_flattened_value(s: &str) -> String {
    let needs_quote = s.contains('\n')
        || s.chars().next().is_some_and(|c| c.is_whitespace())
        || s.chars().last().is_some_and(|c| c.is_whitespace());
    if !needs_quote {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0c' => out.push_str("\\f"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn compare_flattened_keys(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = 0usize;
    let mut ib = 0usize;
    let ba = a.as_bytes();
    let bb = b.as_bytes();
    while ia < ba.len() && ib < bb.len() {
        if ba[ia] == b'[' && bb[ib] == b'[' {
            let ea = a[ia + 1..].find(']').map(|p| ia + 1 + p);
            let eb = b[ib + 1..].find(']').map(|p| ib + 1 + p);
            if let (Some(ea), Some(eb)) = (ea, eb)
                && let (Ok(na), Ok(nb)) =
                    (a[ia + 1..ea].parse::<u64>(), b[ib + 1..eb].parse::<u64>())
            {
                let ord = na.cmp(&nb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia = ea + 1;
                ib = eb + 1;
                continue;
            }
        }
        let ord = ba[ia].cmp(&bb[ib]);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        ia += 1;
        ib += 1;
    }
    ba.len().cmp(&bb.len())
}

fn render_flattened_unprojected(items: &[Value], is_list: bool) -> String {
    let mut out = String::new();
    for item in items {
        let mut pairs: Vec<(String, String)> = Vec::new();
        collect_flattened_pairs(item, "", &mut pairs);
        pairs.sort_by(|a, b| compare_flattened_keys(&a.0, &b.0));
        if pairs.is_empty() {
            continue;
        }
        if is_list {
            out.push_str("---\n");
        }
        let max_k = pairs
            .iter()
            .map(|(k, _)| console_display_width(k))
            .max()
            .unwrap_or(0);
        for (k, v) in pairs {
            let pad = max_k + 1 - console_display_width(&k);
            let v_escaped = escape_flattened_value(&v);
            out.push_str(&format!("{k}:{}{v_escaped}\n", " ".repeat(pad)));
        }
    }
    out
}

fn collect_flattened_pairs(val: &Value, prefix: &str, out: &mut Vec<(String, String)>) {
    match val {
        Value::Object(map) => {
            if map.is_empty() {
                if !prefix.is_empty() {
                    out.push((prefix.to_string(), "{}".to_string()));
                }
                return;
            }
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                collect_flattened_pairs(v, &next, out);
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                if !prefix.is_empty() {
                    out.push((prefix.to_string(), "[]".to_string()));
                }
                return;
            }
            for (i, v) in arr.iter().enumerate() {
                let next = format!("{prefix}[{i}]");
                collect_flattened_pairs(v, &next, out);
            }
        }
        Value::Null => {}
        _ => {
            out.push((prefix.to_string(), projection::scalar_to_string(val)));
        }
    }
}

fn set_nested(target: &mut Value, path: &str, new_val: Value) {
    let parts = projection::split_path_segments(path);
    if parts.is_empty() {
        return;
    }
    let unquote_bracket = |s: &str| -> String {
        let t = s.trim();
        if (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
            || (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        {
            t[1..t.len() - 1].to_string()
        } else {
            t.to_string()
        }
    };
    let parse_brackets = |mut rem: &str| -> Vec<String> {
        let mut ops = Vec::new();
        while let Some(after_open) = rem.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            ops.push(after_open[..close].trim().to_string());
            rem = &after_open[close + 1..];
        }
        ops
    };
    let mut cur = target;
    for raw_part in &parts[..parts.len() - 1] {
        let (key, bracket_rest) = match raw_part.find('[') {
            Some(i) => (&raw_part[..i], &raw_part[i..]),
            None => (raw_part.as_str(), ""),
        };
        if !key.is_empty() {
            let matched = cur
                .as_object()
                .and_then(|m| projection::get_matching_key(m, key).map(|s| s.to_string()));
            if let Some(mk) = matched
                && let Some(next) = cur.get_mut(&mk)
            {
                cur = next;
            } else {
                return;
            }
        }
        for idx_str in parse_brackets(bracket_rest) {
            if idx_str.is_empty() {
                continue;
            }
            if let Ok(idx) = idx_str.parse::<usize>() {
                if let Some(next) = cur.get_mut(idx) {
                    cur = next;
                } else {
                    return;
                }
            } else {
                let k = unquote_bracket(&idx_str);
                let matched = cur
                    .as_object()
                    .and_then(|m| projection::get_matching_key(m, &k).map(|s| s.to_string()));
                if let Some(mk) = matched
                    && let Some(next) = cur.get_mut(&mk)
                {
                    cur = next;
                } else {
                    return;
                }
            }
        }
    }
    let last = &parts[parts.len() - 1];
    let (last_key, last_brackets) = match last.find('[') {
        Some(i) => (&last[..i], &last[i..]),
        None => (last.as_str(), ""),
    };
    let mut ops = parse_brackets(last_brackets);
    while ops.last().is_some_and(|s| s.is_empty()) {
        ops.pop();
    }
    if ops.is_empty() {
        if let Value::Object(map) = cur {
            let target_key = projection::get_matching_key(map, last_key)
                .map(|s| s.to_string())
                .unwrap_or_else(|| last_key.to_string());
            map.insert(target_key, new_val);
        }
        return;
    }
    if !last_key.is_empty() {
        let matched = cur
            .as_object()
            .and_then(|m| projection::get_matching_key(m, last_key).map(|s| s.to_string()));
        if let Some(mk) = matched
            && let Some(next) = cur.get_mut(&mk)
        {
            cur = next;
        } else {
            return;
        }
    }
    for idx_str in &ops[..ops.len() - 1] {
        if idx_str.is_empty() {
            continue;
        }
        if let Ok(idx) = idx_str.parse::<usize>() {
            if let Some(next) = cur.get_mut(idx) {
                cur = next;
            } else {
                return;
            }
        } else {
            let k = unquote_bracket(idx_str);
            if let Some(next) = cur.get_mut(k.as_str()) {
                cur = next;
            } else {
                return;
            }
        }
    }
    let final_op = &ops[ops.len() - 1];
    if let Ok(idx) = final_op.parse::<usize>() {
        if let Some(slot) = cur.get_mut(idx) {
            *slot = new_val;
        }
    } else {
        let k = unquote_bracket(final_op);
        if let Value::Object(map) = cur {
            map.insert(k, new_val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_filter_and_sort_and_table() {
        let items = vec![
            json!({"projectId": "b-proj", "name": "B", "lifecycleState": "ACTIVE"}),
            json!({"projectId": "a-proj", "name": "A", "lifecycleState": "ACTIVE"}),
            json!({"projectId": "c-proj", "name": "C", "lifecycleState": "DELETE_REQUESTED"}),
        ];
        let opts = DisplayOptions {
            default_format: "table(projectId, name)".into(),
            filter: Some("lifecycleState=ACTIVE".into()),
            sort_by: vec!["projectId".into()],
            ..Default::default()
        };
        let out = format_list(items, &opts);
        assert_eq!(out, "PROJECT_ID  NAME\na-proj      A\nb-proj      B\n");
    }

    #[test]
    fn test_yaml_quotes_iso_timestamps_and_sorts_keys() {
        let val = json!({"z": 1, "createTime": "2025-01-15T10:00:00.000Z", "a": "ok"});
        let opts = DisplayOptions {
            default_format: "yaml".into(),
            ..Default::default()
        };
        let out = format_single(&val, &opts);
        assert_eq!(out, "a: ok\ncreateTime: '2025-01-15T10:00:00.000Z'\nz: 1\n");
    }
}

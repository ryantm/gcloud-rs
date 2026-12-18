use base64::Engine;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ColumnSpec {
    pub key: String,
    pub label: String,
    pub transforms: Vec<Transform>,
    pub align_right: bool,
    pub sort_order: Option<usize>,
    pub reverse: bool,
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub enum Transform {
    Basename,
    Segment(i32),
    Scope(Option<String>),
    YesNo { yes: String, no: String },
    List { separator: String },
    Len,
    Date,
    Iso,
    Lower,
    Slice(Option<usize>, Option<usize>),
    Encode(String),
    Decode(String),
    FirstOf(Vec<String>),
    Quota,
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
    cols
}

fn parse_single_column(raw: &str) -> ColumnSpec {
    let segments = split_top_level(raw, ':');
    let expr = segments[0].trim();
    let mut label: Option<String> = None;
    let mut align_right = false;
    let mut sort_order = None;
    let mut reverse = false;
    let mut optional = false;

    for attr in &segments[1..] {
        let attr = attr.trim();
        if let Some(l) = attr.strip_prefix("label=") {
            label = Some(unquote(l).to_string());
        } else if attr == "align=right" {
            align_right = true;
        } else if let Some(s) = attr.strip_prefix("sort=") {
            sort_order = s.parse().ok();
        } else if attr == "reverse" {
            reverse = true;
        } else if attr == "optional" {
            optional = true;
        }
    }

    // Handle firstof(a, b)
    if expr.starts_with("firstof(") && expr.ends_with(')') {
        let inner = &expr[8..expr.len() - 1];
        let keys: Vec<String> = split_top_level(inner, ',')
            .into_iter()
            .map(|s| s.trim().to_string())
            .collect();
        let default_label = keys
            .first()
            .map(|k| key_to_header(k))
            .unwrap_or_else(|| "VALUE".into());
        return ColumnSpec {
            key: keys.first().cloned().unwrap_or_default(),
            label: label.unwrap_or(default_label),
            transforms: vec![Transform::FirstOf(keys)],
            align_right,
            sort_order,
            reverse,
            optional,
        };
    }

    // Split key path from trailing transforms like `.basename()`, `.yesno(yes='*', no='')`
    let (key, transforms) = parse_key_and_transforms(expr);
    let final_label = label.unwrap_or_else(|| key_to_header(&key));

    ColumnSpec {
        key,
        label: final_label,
        transforms,
        align_right,
        sort_order,
        reverse,
        optional,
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
            if let Some(t) = parse_transform(p) {
                transforms.push(t);
            }
        } else if !in_transforms {
            key_parts.push(p.to_string());
        }
    }
    (key_parts.join("."), transforms)
}

fn parse_transform(s: &str) -> Option<Transform> {
    let open = s.find('(')?;
    let name = &s[..open];
    let args_str = &s[open + 1..s.len() - 1];
    match name {
        "basename" => Some(Transform::Basename),
        "segment" => {
            let idx = args_str.trim().parse::<i32>().unwrap_or(-1);
            Some(Transform::Segment(idx))
        }
        "scope" => {
            let arg = unquote(args_str.trim());
            Some(Transform::Scope(if arg.is_empty() {
                None
            } else {
                Some(arg.to_string())
            }))
        }
        "yesno" => {
            let mut yes = "True".to_string();
            let mut no = "".to_string();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("yes=") {
                    yes = unquote(v).to_string();
                } else if let Some(v) = kv.strip_prefix("no=") {
                    no = unquote(v).to_string();
                }
            }
            Some(Transform::YesNo { yes, no })
        }
        "list" => {
            let mut separator = ",".to_string();
            for kv in split_top_level(args_str, ',') {
                let kv = kv.trim();
                if let Some(v) = kv.strip_prefix("separator=") {
                    separator = unquote(v).to_string();
                }
            }
            Some(Transform::List { separator })
        }
        "len" => Some(Transform::Len),
        "date" => Some(Transform::Date),
        "iso" => Some(Transform::Iso),
        "lower" => Some(Transform::Lower),
        "encode" => Some(Transform::Encode(unquote(args_str.trim()).to_string())),
        "slice" => {
            let mut parts = args_str.split(':');
            let start = parts.next().and_then(|x| x.trim().parse().ok());
            let end = parts.next().and_then(|x| x.trim().parse().ok());
            Some(Transform::Slice(start, end))
        }
        "decode" => Some(Transform::Decode(unquote(args_str.trim()).to_string())),
        "quota" => Some(Transform::Quota),
        _ => None,
    }
}

pub fn eval_column(res: &Value, col: &ColumnSpec) -> String {
    if let Some(Transform::FirstOf(keys)) = col.transforms.first() {
        for k in keys {
            if (k.starts_with('\'') && k.ends_with('\''))
                || (k.starts_with('"') && k.ends_with('"'))
            {
                return unquote(k).to_string();
            }
            if let Some(v) = lookup_single(res, k) {
                let s = scalar_to_string(&v);
                if !s.is_empty() {
                    return s;
                }
            }
        }
        return String::new();
    }

    let mut cur = lookup_single(res, &col.key).unwrap_or(Value::Null);
    for t in &col.transforms {
        cur = apply_transform(cur, t);
    }
    scalar_to_string(&cur)
}

fn apply_transform(val: Value, t: &Transform) -> Value {
    match t {
        Transform::Basename => {
            let s = scalar_to_string(&val);
            Value::String(s.rsplit('/').next().unwrap_or(&s).to_string())
        }
        Transform::Segment(idx) => {
            let s = scalar_to_string(&val);
            let parts: Vec<&str> = s.split('/').collect();
            let resolved = if *idx < 0 {
                let pos = parts.len() as i32 + *idx;
                if pos >= 0 && (pos as usize) < parts.len() {
                    parts[pos as usize]
                } else {
                    ""
                }
            } else {
                parts.get(*idx as usize).copied().unwrap_or("")
            };
            Value::String(resolved.to_string())
        }
        Transform::Scope(prefix) => {
            let s = scalar_to_string(&val);
            if let Some(p) = prefix {
                let needle = format!("/{p}/");
                if let Some(pos) = s.find(&needle) {
                    return Value::String(s[pos + needle.len()..].to_string());
                }
            }
            Value::String(s.rsplit('/').next().unwrap_or(&s).to_string())
        }
        Transform::YesNo { yes, no } => {
            let truthy = match &val {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
                Value::String(s) => !s.is_empty() && !s.eq_ignore_ascii_case("false"),
                Value::Array(a) => !a.is_empty(),
                Value::Object(_) => true, // Empty JSON object `{}` (e.g. `replication.automatic: {}`) is present/truthy in gcloud!
            };
            Value::String(if truthy { yes.clone() } else { no.clone() })
        }
        Transform::List { separator } => match val {
            Value::Array(arr) => Value::String(
                arr.iter()
                    .map(scalar_to_string)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(separator),
            ),
            other => other,
        },
        Transform::Len => match val {
            Value::Array(arr) => Value::Number(arr.len().into()),
            Value::Object(map) => Value::Number(map.len().into()),
            Value::String(s) => Value::Number(s.len().into()),
            _ => Value::Number(0.into()),
        },
        Transform::Date => {
            let s = scalar_to_string(&val);
            let stripped = s.strip_suffix('Z').unwrap_or(&s);
            Value::String(stripped.to_string())
        }
        Transform::Iso => {
            let s = scalar_to_string(&val);
            let formatted = if let Some(base) = s.strip_suffix('Z') {
                format!("{base}+00:00")
            } else {
                s
            };
            Value::String(formatted)
        }
        Transform::Lower => Value::String(scalar_to_string(&val).to_ascii_lowercase()),
        Transform::Slice(start, end) => match val {
            Value::Array(arr) => {
                let s = start.unwrap_or(0).min(arr.len());
                let e = end.unwrap_or(arr.len()).min(arr.len());
                if s <= e {
                    Value::Array(arr[s..e].to_vec())
                } else {
                    Value::Array(vec![])
                }
            }
            Value::String(str_val) => {
                let chars: Vec<char> = str_val.chars().collect();
                let s = start.unwrap_or(0).min(chars.len());
                let e = end.unwrap_or(chars.len()).min(chars.len());
                if s <= e {
                    Value::String(chars[s..e].iter().collect())
                } else {
                    Value::String(String::new())
                }
            }
            other => other,
        },
        Transform::Encode(enc) => {
            let s = scalar_to_string(&val);
            if enc.eq_ignore_ascii_case("base64") {
                Value::String(base64::engine::general_purpose::STANDARD.encode(s.as_bytes()))
            } else {
                Value::String(s)
            }
        }
        Transform::Decode(enc) => {
            let s = scalar_to_string(&val);
            if enc.eq_ignore_ascii_case("base64") {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(s.as_bytes())
                    .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(s.as_bytes()))
                    .unwrap_or_else(|_| s.as_bytes().to_vec());
                Value::String(String::from_utf8_lossy(&decoded).into_owned())
            } else {
                Value::String(s)
            }
        }
        Transform::FirstOf(_) => val,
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

pub fn lookup_single(res: &Value, path: &str) -> Option<Value> {
    if path.is_empty() || path == "." {
        return Some(res.clone());
    }
    let segs: Vec<&str> = path.split('.').collect();
    let mut current = res;
    let mut i = 0;
    while i < segs.len() {
        let seg = segs[i];
        // Support array indexing like `networkInterfaces[0]`
        if let Some(bracket) = seg.find('[') {
            let field = &seg[..bracket];
            let idx_str = seg[bracket + 1..].trim_end_matches(']');
            if !field.is_empty() {
                current = current.get(field)?;
            }
            if idx_str.is_empty() {
                // `[]` maps over array
                if let Value::Array(arr) = current {
                    return Some(Value::Array(arr.clone()));
                }
            } else if let Ok(idx) = idx_str.parse::<usize>() {
                current = current.get(idx)?;
            } else {
                return None;
            }
            i += 1;
        } else {
            match current {
                Value::Object(map) => {
                    current = map.get(seg)?;
                    i += 1;
                }
                Value::Array(arr) => {
                    // Support keyed lookup like `quotas.metric.CPUS` where an array of objects
                    // is indexed by matching `item[seg] == segs[i + 1]`.
                    if i + 1 < segs.len()
                        && let Some(matched) = arr.iter().find(|item| {
                            item.get(seg).and_then(|v| v.as_str()) == Some(segs[i + 1])
                        })
                    {
                        current = matched;
                        i += 2;
                        continue;
                    }
                    let collected: Vec<Value> = arr
                        .iter()
                        .filter_map(|item| item.get(seg).cloned())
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
    }
    Some(current.clone())
}

pub fn lookup_values(res: &Value, path: &str) -> Vec<Value> {
    match lookup_single(res, path) {
        None => vec![],
        Some(Value::Array(arr)) => arr,
        Some(v) => vec![v],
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
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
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
    let last = key.rsplit('.').next().unwrap_or(key);
    let clean = last.split('[').next().unwrap_or(last);
    // Convert camelCase to UPPER_SNAKE_CASE without splitting all-caps like NAME
    let mut out = String::new();
    let mut prev_lower = false;
    for ch in clean.chars() {
        if ch.is_ascii_uppercase() && prev_lower {
            out.push('_');
        }
        prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        out.push(ch.to_ascii_uppercase());
    }
    out
}

pub fn split_top_level(input: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;

    for ch in input.chars() {
        if let Some(q) = in_quote {
            cur.push(ch);
            if ch == q {
                in_quote = None;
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

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
        || (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

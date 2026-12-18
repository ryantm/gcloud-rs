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
    Scope(Vec<String>),
    YesNo { yes: Option<String>, no: String },
    List { separator: String },
    Len,
    Date,
    Iso,
    Lower,
    Upper,
    Slice(Option<isize>, Option<isize>, Option<isize>),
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
            let scopes: Vec<String> = split_top_level(args_str, ',')
                .into_iter()
                .map(|a| unquote(a.trim()).to_string())
                .filter(|s| !s.is_empty())
                .collect();
            Some(Transform::Scope(scopes))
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
                    yes = Some(unquote(v).to_string());
                } else if let Some(v) = kv.strip_prefix("no=") {
                    no = unquote(v).to_string();
                } else if pos_idx == 0 {
                    yes = Some(unquote(kv).to_string());
                    pos_idx += 1;
                } else if pos_idx == 1 {
                    no = unquote(kv).to_string();
                    pos_idx += 1;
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
        "upper" => Some(Transform::Upper),
        "encode" => Some(Transform::Encode(unquote(args_str.trim()).to_string())),
        "slice" => {
            let mut parts = args_str.split(':');
            let start = parts.next().and_then(|x| x.trim().parse::<isize>().ok());
            let end = parts.next().and_then(|x| x.trim().parse::<isize>().ok());
            let step = parts.next().and_then(|x| x.trim().parse::<isize>().ok());
            Some(Transform::Slice(start, end, step))
        }
        "decode" => Some(Transform::Decode(unquote(args_str.trim()).to_string())),
        "quota" => Some(Transform::Quota),
        _ => None,
    }
}

pub fn eval_column_value(res: &Value, col: &ColumnSpec) -> Value {
    if let Some(Transform::FirstOf(keys)) = col.transforms.first() {
        let mut chosen = Value::Null;
        for k in keys {
            if (k.starts_with('\'') && k.ends_with('\''))
                || (k.starts_with('"') && k.ends_with('"'))
            {
                chosen = Value::String(unquote(k).to_string());
                break;
            }
            let sub_col = parse_single_column(k);
            let v = eval_column_value(res, &sub_col);
            let s = scalar_to_string(&v);
            if !s.is_empty() {
                chosen = v;
                break;
            }
        }
        for t in col.transforms.iter().skip(1) {
            chosen = apply_transform(chosen, t);
        }
        return chosen;
    }

    let mut cur = lookup_single(res, &col.key).unwrap_or(Value::Null);
    for t in &col.transforms {
        cur = apply_transform(cur, t);
    }
    cur
}

pub fn eval_column(res: &Value, col: &ColumnSpec) -> String {
    scalar_to_string(&eval_column_value(res, col))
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
        Transform::Scope(prefixes) => {
            let s = scalar_to_string(&val);
            for p in prefixes {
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
            if truthy {
                match yes {
                    Some(y) => Value::String(y.clone()),
                    None => Value::String(scalar_to_string(&val)),
                }
            } else {
                Value::String(no.clone())
            }
        }
        Transform::List { separator } => match val {
            Value::Array(arr) => Value::String(
                arr.iter()
                    .map(scalar_to_string)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(separator),
            ),
            Value::Object(map) => Value::String(
                map.iter()
                    .map(|(k, v)| format!("{k}={}", scalar_to_string(v)))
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
        Transform::Upper => Value::String(scalar_to_string(&val).to_ascii_uppercase()),
        Transform::Slice(start, end, step) => {
            let step = step.unwrap_or(1);
            if step == 0 {
                return Value::Array(vec![]);
            }
            fn slice_indices(
                len: usize,
                start: Option<isize>,
                end: Option<isize>,
                step: isize,
            ) -> Vec<usize> {
                let ilen = len as isize;
                let norm = |idx: isize| {
                    let v = if idx < 0 { ilen + idx } else { idx };
                    v.clamp(0, ilen)
                };
                let mut out = Vec::new();
                if step > 0 {
                    let mut i = start.map(norm).unwrap_or(0);
                    let e = end.map(norm).unwrap_or(ilen);
                    while i < e {
                        out.push(i as usize);
                        i += step;
                    }
                } else {
                    let mut i = start
                        .map(|x| if x < 0 { ilen + x } else { x })
                        .unwrap_or(ilen - 1)
                        .min(ilen - 1);
                    let e = end.map(|x| if x < 0 { ilen + x } else { x }).unwrap_or(-1);
                    while i > e && i >= 0 {
                        out.push(i as usize);
                        i += step;
                    }
                }
                out
            }
            match val {
                Value::Array(arr) => {
                    let idxs = slice_indices(arr.len(), *start, *end, step);
                    Value::Array(idxs.into_iter().map(|i| arr[i].clone()).collect())
                }
                Value::String(str_val) => {
                    let chars: Vec<char> = str_val.chars().collect();
                    let idxs = slice_indices(chars.len(), *start, *end, step);
                    // Python gcloud `slice()` returns a list of characters (rendered with `;` in value())
                    Value::Array(
                        idxs.into_iter()
                            .map(|i| Value::String(chars[i].to_string()))
                            .collect(),
                    )
                }
                other => other,
            }
        }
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
    lookup_segments(res, &segs)
}

fn lookup_segments(current: &Value, segs: &[&str]) -> Option<Value> {
    if segs.is_empty() {
        return Some(current.clone());
    }
    let seg = segs[0];
    let rest = &segs[1..];
    if let Some(bracket) = seg.find('[') {
        let field = &seg[..bracket];
        let idx_str = seg[bracket + 1..].trim_end_matches(']');
        let target = if !field.is_empty() {
            match current {
                Value::Object(map) => map.get(field)?,
                Value::Array(arr) => {
                    // Map field[idx] over array items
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
        if idx_str.is_empty() {
            // `[]` maps remaining segments over array elements
            if let Value::Array(arr) = target {
                if rest.is_empty() {
                    return Some(Value::Array(arr.clone()));
                }
                let collected: Vec<Value> = arr
                    .iter()
                    .filter_map(|elem| lookup_segments(elem, rest))
                    .collect();
                return if collected.is_empty() {
                    None
                } else {
                    Some(Value::Array(collected))
                };
            }
            return None;
        } else if let Ok(idx) = idx_str.parse::<usize>() {
            let elem = target.get(idx)?;
            return lookup_segments(elem, rest);
        } else {
            return None;
        }
    }

    match current {
        Value::Object(map) => {
            let next = map.get(seg)?;
            lookup_segments(next, rest)
        }
        Value::Array(arr) => {
            // Support keyed lookup like `quotas.metric.CPUS` where an array of objects
            // is indexed by matching `item[seg] == segs[1]`.
            if segs.len() >= 2
                && let Some(matched) = arr
                    .iter()
                    .find(|item| item.get(seg).and_then(|v| v.as_str()) == Some(segs[1]))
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

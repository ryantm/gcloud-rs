pub mod filter;
pub mod projection;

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

/// Validate a `--format` specification string, rejecting unknown format names and unbalanced brackets.
pub fn validate_format(fmt: &str) -> Result<(), String> {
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
        match c {
            '"' | '\'' => in_quote = Some(c),
            '(' => paren_depth += 1,
            ')' => {
                paren_depth -= 1;
                if paren_depth < 0 {
                    return Err(format!("Unexpected ')' in format [{trimmed}]."));
                }
            }
            '[' => bracket_depth += 1,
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
    let split_idx = trimmed.find(['[', '(']).unwrap_or(trimmed.len());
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
            | ""
    ) {
        return Err(format!("Name expected [{trimmed}]."));
    }
    let (parsed_name, parsed_attrs, parsed_inner) = parse_format_expr(trimmed);
    for attr in &parsed_attrs {
        if let Some((k, v)) = attr.split_once('=')
            && matches!(k.trim(), "terminator" | "separator" | "delimiter")
            && v.trim().is_empty()
        {
            return Err(format!(
                "Empty value for format attribute [{k}] in [{trimmed}] (quote literal commas like {k}=',')."
            ));
        }
    }
    if matches!(parsed_name.as_str(), "table" | "csv" | "value") && parsed_inner.trim().is_empty() {
        return Err(format!(
            "Format [{parsed_name}] requires a non-empty projection [{trimmed}]."
        ));
    }
    Ok(())
}

/// Apply `--flatten`, `--filter`, `--sort-by`, `--limit`, and `--format` to a list of resources.
pub fn format_list(mut items: Vec<Value>, opts: &DisplayOptions) -> String {
    // 1. Flatten (supports nested array paths like `bindings[].members[]`)
    for flat_key in &opts.flatten {
        let mut stages: Vec<String> = Vec::new();
        let mut prefix = String::new();
        for part in flat_key.split("[]") {
            let trimmed = part.trim_start_matches('.');
            if !trimmed.is_empty() {
                if !prefix.is_empty() {
                    prefix.push('.');
                }
                prefix.push_str(trimmed);
                stages.push(prefix.clone());
            }
        }
        if stages.is_empty() {
            let clean = flat_key.trim_end_matches("[]");
            if !clean.is_empty() {
                stages.push(clean.to_string());
            }
        }
        for stage_key in stages {
            let mut next = Vec::new();
            for item in items {
                if let Some(Value::Array(arr)) = projection::lookup_single(&item, &stage_key) {
                    for elem in arr {
                        let mut cloned = item.clone();
                        set_nested(&mut cloned, &stage_key, elem);
                        next.push(cloned);
                    }
                } else {
                    next.push(item);
                }
            }
            items = next;
        }
    }

    // 2. Filter
    if let Some(ref f) = opts.filter {
        items.retain(|item| filter::matches_filter(item, f));
    }

    // 3. Sort
    let explicit_sort = !opts.sort_by.is_empty();
    if explicit_sort {
        items.sort_by(|a, b| {
            for key in &opts.sort_by {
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
                let ord = if let (Ok(na), Ok(nb)) = (va.parse::<f64>(), vb.parse::<f64>())
                    && na.is_finite()
                    && nb.is_finite()
                {
                    na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal)
                } else {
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
        if let Some(ref fmt) = opts.format {
            return render_items(&uris, fmt.trim(), true, explicit_sort);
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

    let fmt = opts
        .format
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(opts.default_format.as_str())
        .trim();

    if let Some(ps) = opts.page_size
        && ps > 0
        && items.len() > ps
        && fmt.starts_with("table")
    {
        let mut chunks_out = Vec::new();
        for chunk in items.chunks(ps) {
            chunks_out.push(render_items(chunk, fmt, true, explicit_sort));
        }
        return chunks_out.join("\n");
    }

    render_items(&items, fmt, true, explicit_sort)
}

/// Format a single resource (e.g. `describe` command).
pub fn format_single(item: &Value, opts: &DisplayOptions) -> String {
    let sorted = sort_json_keys(item);
    let fmt = opts
        .format
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(opts.default_format.as_str())
        .trim();
    if fmt == "json" {
        return format!(
            "{}\n",
            serde_json::to_string_pretty(&sorted).unwrap_or_default()
        );
    }
    if fmt == "yaml" || fmt == "default" || fmt.is_empty() {
        return format_yaml_single(&sorted);
    }
    render_items(&[sorted], fmt, false, false)
}

fn render_items(items: &[Value], fmt: &str, is_list: bool, explicit_sort: bool) -> String {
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
                .map(|v| format_yaml_single(&sort_json_keys(v)))
                .unwrap_or_default();
        }
        let mut out = String::new();
        for item in items {
            out.push_str("---\n");
            out.push_str(&format_yaml_single(&sort_json_keys(item)));
        }
        return out;
    }
    if fmt == "text" || fmt == "flattened" {
        return render_flattened_unprojected(items, is_list);
    }

    let (kind, attrs, inner) = parse_format_expr(fmt);
    match kind.as_str() {
        "none" | "disable" => String::new(),
        "table" => render_table(items, &attrs, &inner, explicit_sort),
        "value" => render_value(items, &attrs, &inner),
        "csv" => render_csv(items, &attrs, &inner),
        "list" => render_bullet_list(items, &inner),
        "get" => render_value(items, &attrs, &inner),
        "object" => render_python_object(items, is_list),
        "config" => {
            if inner.is_empty() {
                render_config(items)
            } else {
                let projected: Vec<Value> =
                    items.iter().map(|it| project_object(it, &inner)).collect();
                render_config(&projected)
            }
        }
        "multi" => render_multi(items, &inner),
        "text" | "flattened" => render_flattened_projected(items, &inner, is_list),
        "json" => {
            if inner.is_empty() {
                render_items(items, "json", is_list, explicit_sort)
            } else {
                let projected: Vec<Value> =
                    items.iter().map(|it| project_object(it, &inner)).collect();
                render_items(&projected, "json", is_list, explicit_sort)
            }
        }
        "yaml" | "default" | "" => {
            if inner.is_empty() {
                render_items(items, "yaml", is_list, explicit_sort)
            } else {
                let projected: Vec<Value> =
                    items.iter().map(|it| project_object(it, &inner)).collect();
                render_items(&projected, "yaml", is_list, explicit_sort)
            }
        }
        _ => render_items(items, "yaml", is_list, explicit_sort),
    }
}

/// Project a resource JSON object down to only the keys requested in `json(...)` / `yaml(...)`,
/// applying any projection transforms (e.g. `.lower()`, `.yesno(...)`).
fn project_object(item: &Value, inner: &str) -> Value {
    let cols = projection::parse_columns(inner);
    let mut root = serde_json::Map::new();
    for c in &cols {
        if c.transforms.is_empty() {
            if let Some(val) = projection::lookup_single(item, &c.key) {
                insert_projected_path(&mut root, &c.key, val);
            }
        } else {
            let val = projection::eval_column_value(item, c);
            if !val.is_null() {
                insert_projected_path(&mut root, &c.key, val);
            }
        }
    }
    Value::Object(root)
}

fn render_config(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        if let Value::Object(map) = item {
            // Sort top-level keys alphabetically to match Python ConfigPrinter
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                let v = &map[k];
                match v {
                    Value::Object(sub) => {
                        let mut skeys: Vec<&String> = sub.keys().collect();
                        skeys.sort();
                        let mut wrote_sec = false;
                        for sk in skeys {
                            let sv = &sub[sk];
                            if !wrote_sec {
                                out.push_str(&format!("[{k}]\n"));
                                wrote_sec = true;
                            }
                            if sv.is_null() {
                                out.push_str(&format!("{sk} (unset)\n"));
                            } else {
                                out.push_str(&format!(
                                    "{sk} = {}\n",
                                    projection::scalar_to_string(sv)
                                ));
                            }
                        }
                    }
                    Value::Null => out.push_str(&format!("{k} (unset)\n")),
                    other => {
                        out.push_str(&format!("{k} = {}\n", projection::scalar_to_string(other)))
                    }
                }
            }
        }
    }
    out
}

fn render_python_object(items: &[Value], is_list: bool) -> String {
    fn repr_val(v: &Value) -> String {
        match v {
            Value::Null => "None".to_string(),
            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => {
                let escaped = s
                    .replace('\\', "\\\\")
                    .replace('\'', "\\'")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r")
                    .replace('\t', "\\t");
                format!("'{escaped}'")
            }
            Value::Array(arr) => {
                let parts: Vec<String> = arr.iter().map(repr_val).collect();
                format!("[{}]", parts.join(", "))
            }
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let parts: Vec<String> = keys
                    .into_iter()
                    .map(|k| {
                        let ks = repr_val(&Value::String(k.clone()));
                        format!("{ks}: {}", repr_val(&map[k]))
                    })
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
        }
    }
    if is_list {
        let parts: Vec<String> = items.iter().map(repr_val).collect();
        format!("[{}]", parts.join(", "))
    } else if let Some(first) = items.first() {
        repr_val(first)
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

fn render_multi(items: &[Value], inner: &str) -> String {
    let mut out = String::new();
    let specs = projection::split_top_level(inner, ',');
    for item in items {
        for raw_spec in &specs {
            let s = raw_spec.trim();
            if s.is_empty() {
                continue;
            }
            if let Some((key_part, rest)) = s.split_once(":format=") {
                let key = key_part.trim();
                let sub_fmt = strip_one_quote_pair(rest);
                let val = projection::lookup_single(item, key).unwrap_or(Value::Null);
                if let Value::Array(arr) = val {
                    out.push_str(&render_items(&arr, sub_fmt, true, false));
                } else {
                    out.push_str(&render_items(&[val], sub_fmt, false, false));
                }
            }
        }
    }
    out
}

fn insert_projected_path(map: &mut serde_json::Map<String, Value>, path: &str, val: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    if parts.is_empty() {
        return;
    }
    if parts.len() == 1 {
        map.insert(parts[0].to_string(), val);
        return;
    }
    let entry = map
        .entry(parts[0].to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Value::Object(sub) = entry {
        insert_projected_path(sub, &parts[1..].join("."), val);
    }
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

fn render_flattened_projected(items: &[Value], inner: &str, is_list: bool) -> String {
    let cols = projection::parse_columns(inner);
    if cols.is_empty() {
        let mut out = String::new();
        for item in items {
            if is_list {
                out.push_str("---\n");
            }
            flatten_text(item, "", &mut out);
        }
        return out;
    }
    let mut out = String::new();
    for item in items {
        // Match Python FlattenedPrinter: sort by full field key path, display leaf label (lowercase).
        let mut triples: Vec<(String, String, String)> = cols
            .iter()
            .filter_map(|c| {
                let v = projection::eval_column(item, c);
                if v.is_empty() {
                    None
                } else {
                    let display_key = c.label.to_ascii_lowercase();
                    let sort_key = camel_to_snake_key(&c.key);
                    Some((sort_key, display_key, v))
                }
            })
            .collect();
        triples.sort_by(|a, b| a.0.cmp(&b.0));
        if is_list {
            out.push_str("---\n");
        }
        let max_k = triples.iter().map(|(_, k, _)| k.len()).max().unwrap_or(0);
        for (_, k, v) in triples {
            let pad = max_k + 1 - k.len();
            out.push_str(&format!("{k}:{}{v}\n", " ".repeat(pad)));
        }
    }
    out
}

fn parse_format_expr(fmt: &str) -> (String, Vec<String>, String) {
    let mut name = String::new();
    let mut attrs = Vec::new();
    let mut inner = String::new();

    let mut rest = fmt.trim();
    // Extract format name up to '[' or '('
    let split_idx = rest.find(['[', '(']).unwrap_or(rest.len());
    name.push_str(rest[..split_idx].trim());
    rest = &rest[split_idx..];

    if rest.starts_with('[')
        && let Some(close) = find_matching_bracket(rest)
    {
        let attr_str = &rest[1..close];
        attrs = projection::split_top_level(attr_str, ',')
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        rest = rest[close + 1..].trim();
    }

    if rest.starts_with('(') && rest.ends_with(')') {
        inner = rest[1..rest.len() - 1].to_string();
    }

    (name, attrs, inner)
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

fn render_table(items: &[Value], attrs: &[String], inner: &str, explicit_sort: bool) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut cols = projection::parse_columns(inner);
    if cols.is_empty() {
        return String::new();
    }
    let no_heading = attrs.iter().any(|a| a == "no-heading");
    let boxed = attrs.iter().any(|a| a == "box");
    let pad = attrs
        .iter()
        .find_map(|a| a.strip_prefix("pad=").and_then(|n| n.parse::<usize>().ok()))
        .unwrap_or(2);
    let title = attrs
        .iter()
        .find_map(|a| a.strip_prefix("title="))
        .map(|s| strip_one_quote_pair(s).to_string());

    let mut rows: Vec<Vec<String>> = Vec::with_capacity(items.len());
    for item in items {
        rows.push(
            cols.iter()
                .map(|c| projection::eval_column(item, c))
                .collect(),
        );
    }

    // Drop `:optional` columns that are completely empty across all rows (matches Python gcloud)
    let keep_indices: Vec<usize> = cols
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.optional || rows.iter().any(|r| !r[*i].is_empty()))
        .map(|(i, _)| i)
        .collect();
    if keep_indices.len() < cols.len() {
        cols = keep_indices.iter().map(|&i| cols[i].clone()).collect();
        for row in &mut rows {
            *row = keep_indices.iter().map(|&i| row[i].clone()).collect();
        }
    }
    if cols.is_empty() {
        return String::new();
    }

    // Apply column sort attributes only if user did NOT supply an explicit `--sort-by`
    if !explicit_sort {
        let mut sort_cols: Vec<(usize, usize, bool)> = cols
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| c.sort_order.map(|o| (o, idx, c.reverse)))
            .collect();
        sort_cols.sort_by_key(|x| x.0);
        if !sort_cols.is_empty() {
            rows.sort_by(|a, b| {
                for &(_, idx, rev) in &sort_cols {
                    let ord = match (a[idx].parse::<f64>(), b[idx].parse::<f64>()) {
                        (Ok(na), Ok(nb)) if na.is_finite() && nb.is_finite() => {
                            na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal)
                        }
                        _ => a[idx].cmp(&b[idx]),
                    };
                    let ord = if rev { ord.reverse() } else { ord };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                std::cmp::Ordering::Equal
            });
        }
    }

    let mut widths: Vec<usize> = cols
        .iter()
        .map(|c| if no_heading { 0 } else { c.label.len() })
        .collect();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            if cell.len() > widths[i] {
                widths[i] = cell.len();
            }
        }
    }

    let mut out = String::new();

    if boxed {
        if let Some(ref t) = title {
            let cur_inner: usize =
                widths.iter().map(|w| w + 2).sum::<usize>() + widths.len().saturating_sub(1);
            let min_inner = t.len() + 2;
            if min_inner > cur_inner
                && let Some(last_w) = widths.last_mut()
            {
                *last_w += min_inner - cur_inner;
            }
        }
        let inner_total_w =
            widths.iter().map(|w| w + 2).sum::<usize>() + widths.len().saturating_sub(1);
        let top_no_title: String = format!(
            "┌{}┐\n",
            widths
                .iter()
                .map(|w| "─".repeat(w + 2))
                .collect::<Vec<_>>()
                .join("┬")
        );
        let title_sep: String = format!(
            "├{}┤\n",
            widths
                .iter()
                .map(|w| "─".repeat(w + 2))
                .collect::<Vec<_>>()
                .join("┬")
        );
        let mid: String = format!(
            "├{}┤\n",
            widths
                .iter()
                .map(|w| "─".repeat(w + 2))
                .collect::<Vec<_>>()
                .join("┼")
        );
        let bot: String = format!(
            "└{}┘\n",
            widths
                .iter()
                .map(|w| "─".repeat(w + 2))
                .collect::<Vec<_>>()
                .join("┴")
        );
        if let Some(t) = title {
            let box_inner = inner_total_w.max(t.len() + 2);
            let pad_total = box_inner.saturating_sub(t.len());
            let pad_left = pad_total / 2;
            let pad_right = pad_total - pad_left;
            out.push_str(&format!("┌{}┐\n", "─".repeat(box_inner)));
            out.push_str(&format!(
                "│{}{}{}│\n",
                " ".repeat(pad_left),
                t,
                " ".repeat(pad_right)
            ));
            out.push_str(&title_sep);
        } else {
            out.push_str(&top_no_title);
        }
        if !no_heading {
            out.push('│');
            for (i, c) in cols.iter().enumerate() {
                let w = widths[i];
                let pad_total = w.saturating_sub(c.label.len());
                let pad_left = pad_total.div_ceil(2);
                let pad_right = pad_total - pad_left;
                out.push_str(&format!(
                    " {}{}{} │",
                    " ".repeat(pad_left),
                    c.label,
                    " ".repeat(pad_right)
                ));
            }
            out.push('\n');
            out.push_str(&mid);
        }
        for row in &rows {
            out.push('│');
            for (i, cell) in row.iter().enumerate() {
                if cols[i].align_right {
                    out.push_str(&format!(" {:>width$} │", cell, width = widths[i]));
                } else {
                    out.push_str(&format!(" {:width$} │", cell, width = widths[i]));
                }
            }
            out.push('\n');
        }
        out.push_str(&bot);
        return out;
    }

    if let Some(t) = title {
        let table_width = widths.iter().sum::<usize>() + widths.len().saturating_sub(1) * 2;
        let pad = table_width.saturating_sub(t.len()) / 2;
        if pad > 0 {
            out.push_str(&" ".repeat(pad));
        }
        out.push_str(&t);
        out.push('\n');
    }

    if !no_heading {
        let header_line = format_plain_row(
            &cols.iter().map(|c| c.label.clone()).collect::<Vec<_>>(),
            &widths,
            &cols,
            pad,
        );
        out.push_str(header_line.trim_end());
        out.push('\n');
    }
    for row in &rows {
        let line = format_plain_row(row, &widths, &cols, pad);
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn format_plain_row(
    cells: &[String],
    widths: &[usize],
    cols: &[projection::ColumnSpec],
    pad: usize,
) -> String {
    let sep = " ".repeat(pad);
    let mut line = String::new();
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            line.push_str(&sep);
        }
        if i + 1 == cells.len() && !cols[i].align_right {
            line.push_str(cell);
        } else if cols[i].align_right {
            line.push_str(&format!("{:>width$}", cell, width = widths[i]));
        } else {
            line.push_str(&format!("{:<width$}", cell, width = widths[i]));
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
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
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

fn eval_cell_with_delimiter(item: &Value, col: &projection::ColumnSpec, delimiter: &str) -> String {
    let val = projection::eval_column_value(item, col);
    match val {
        Value::Array(arr) => arr
            .iter()
            .map(projection::scalar_to_string)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(delimiter),
        other => projection::scalar_to_string(&other),
    }
}

fn render_value(items: &[Value], attrs: &[String], inner: &str) -> String {
    let cols = projection::parse_columns(inner);
    let sep = attrs
        .iter()
        .find_map(|a| a.strip_prefix("separator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\t".to_string());
    let term = attrs
        .iter()
        .find_map(|a| a.strip_prefix("terminator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\n".to_string());
    let delim = attrs
        .iter()
        .find_map(|a| a.strip_prefix("delimiter="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ";".to_string());
    let mut out = String::new();
    for item in items {
        let vals: Vec<String> = cols
            .iter()
            .map(|c| eval_cell_with_delimiter(item, c, &delim))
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
    let cols = projection::parse_columns(inner);
    let no_heading = attrs.iter().any(|a| a == "no-heading");
    let no_quote = attrs.iter().any(|a| a == "no-quote");
    let sep = attrs
        .iter()
        .find_map(|a| a.strip_prefix("separator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ",".to_string());
    let term = attrs
        .iter()
        .find_map(|a| a.strip_prefix("terminator="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| "\n".to_string());
    let delim = attrs
        .iter()
        .find_map(|a| a.strip_prefix("delimiter="))
        .map(unescape_format_attr)
        .unwrap_or_else(|| ";".to_string());
    let mut out = String::new();
    if !no_heading {
        let hdr: Vec<String> = cols
            .iter()
            .map(|c| {
                let s = c.label.to_ascii_lowercase();
                if no_quote { s } else { csv_escape(&s, &sep) }
            })
            .collect();
        out.push_str(&hdr.join(&sep));
        out.push_str(&term);
    }
    for item in items {
        let row: Vec<String> = cols
            .iter()
            .map(|c| {
                let s = eval_cell_with_delimiter(item, c, &delim);
                if no_quote { s } else { csv_escape(&s, &sep) }
            })
            .collect();
        out.push_str(&row.join(&sep));
        out.push_str(&term);
    }
    out
}

fn csv_escape(s: &str, sep: &str) -> String {
    if s.contains(sep) || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn render_bullet_list(items: &[Value], inner: &str) -> String {
    let cols = if inner.is_empty() {
        vec![]
    } else {
        projection::parse_columns(inner)
    };
    let mut out = String::new();
    for item in items {
        if cols.is_empty() {
            let line = projection::scalar_to_string(item);
            out.push_str(&format!(" - {line}\n"));
        } else {
            let vals: Vec<String> = cols
                .iter()
                .map(|c| projection::eval_column(item, c))
                .filter(|s| !s.is_empty())
                .collect();
            for (idx, v) in vals.into_iter().enumerate() {
                if idx == 0 {
                    out.push_str(&format!(" - {v}\n"));
                } else {
                    out.push_str(&format!("   {v}\n"));
                }
            }
        }
    }
    out
}

fn format_yaml_single(item: &Value) -> String {
    let raw = serde_yaml_ng::to_string(item).unwrap_or_default();
    // PyYAML/ruamel quotes YAML-parseable ISO-8601 timestamps (Z or ±HH:MM, NOT ±HHMM without colon)
    let ts_re = regex::Regex::new(
        r"(?m)^(\s*[a-zA-Z0-9_.-]+: )(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})?)$",
    )
    .unwrap();
    let step1 = ts_re.replace_all(&raw, "$1'$2'");
    // PyYAML/ruamel also single-quotes numeric-underscore strings like `0_0_1` and date-only strings.
    let num_under_re = regex::Regex::new(r"(?m)^(\s*[a-zA-Z0-9_.-]+: )(\d+(?:_\d+)+)$").unwrap();
    let step2 = num_under_re.replace_all(&step1, "$1'$2'");
    wrap_yaml_long_scalars(&step2)
}

/// Match PyYAML's `best_width = 80` wrapping on long plain and single-quoted scalar values:
/// PyYAML breaks at the space *after* column exceeds 80, indenting continuations by `indent + 2`.
fn wrap_yaml_long_scalars(yaml: &str) -> String {
    let mut out = String::with_capacity(yaml.len() + 64);
    for line in yaml.split_inclusive('\n') {
        let has_nl = line.ends_with('\n');
        let body = line.strip_suffix('\n').unwrap_or(line);
        if body.len() <= 80 {
            out.push_str(line);
            continue;
        }
        let indent = body.len() - body.trim_start_matches(' ').len();
        let trimmed = &body[indent..];
        let Some(colon_pos) = trimmed.find(": ") else {
            out.push_str(line);
            continue;
        };
        let key_part = &trimmed[..colon_pos + 2];
        let val_part = &trimmed[colon_pos + 2..];
        // Only wrap plain or single-quoted scalar values containing spaces (skip block/flow/double-quoted)
        if !val_part.contains(' ')
            || val_part.starts_with('"')
            || val_part.starts_with('|')
            || val_part.starts_with('>')
            || val_part.starts_with('[')
            || val_part.starts_with('{')
        {
            out.push_str(line);
            continue;
        }
        let cont_indent = " ".repeat(indent + 2);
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
                col = indent + 2 + word.len();
            } else {
                out.push(' ');
                out.push_str(word);
                col += 1 + word.len();
            }
        }
        if has_nl {
            out.push('\n');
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

fn render_flattened_unprojected(items: &[Value], is_list: bool) -> String {
    let mut out = String::new();
    for item in items {
        let mut pairs: Vec<(String, String)> = Vec::new();
        collect_flattened_pairs(item, "", &mut pairs);
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        if pairs.is_empty() {
            continue;
        }
        if is_list {
            out.push_str("---\n");
        }
        let max_k = pairs.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
        for (k, v) in pairs {
            let pad = max_k + 1 - k.len();
            out.push_str(&format!("{k}:{}{v}\n", " ".repeat(pad)));
        }
    }
    out
}

fn collect_flattened_pairs(val: &Value, prefix: &str, out: &mut Vec<(String, String)>) {
    match val {
        Value::Object(map) => {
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

fn flatten_text(val: &Value, prefix: &str, out: &mut String) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_text(v, &next, out);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let next = format!("{prefix}[{i}]");
                flatten_text(v, &next, out);
            }
        }
        _ => {
            out.push_str(&format!(
                "{prefix}: {}\n",
                projection::scalar_to_string(val)
            ));
        }
    }
}

fn set_nested(target: &mut Value, path: &str, new_val: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    if parts.is_empty() {
        return;
    }
    let mut cur = target;
    for &p in &parts[..parts.len() - 1] {
        if let Some(next) = cur.get_mut(p) {
            cur = next;
        } else {
            return;
        }
    }
    if let Value::Object(map) = cur {
        map.insert(parts[parts.len() - 1].to_string(), new_val);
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

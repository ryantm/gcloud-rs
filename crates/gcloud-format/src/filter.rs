use regex::Regex;
use serde_json::Value;

const MAX_FILTER_DEPTH: usize = 256;

/// Validate a gcloud `--filter` expression for syntax errors:
/// unbalanced parens/quotes, excessive nesting depth, unparenthesized AND+OR mixing,
/// malformed operators, >1 `*` in `:` patterns, list operands on `!=`, and invalid regex patterns.
pub fn validate_filter(expr: &str) -> Result<(), String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let mut depth: i32 = 0;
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
            // Backslash escapes outside quotes (e.g. `a\"b@example.com`, `foo\(bar`) escape the
            // next character so it does not open a quote or alter paren depth.
            let _ = chars.next();
            continue;
        }
        match c {
            '"' | '\'' => in_quote = Some(c),
            '(' => {
                depth += 1;
                if depth > MAX_FILTER_DEPTH as i32 {
                    return Err(format!(
                        "Filter expression nesting depth exceeded maximum ({MAX_FILTER_DEPTH})."
                    ));
                }
            }
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return Err(format!("Unmatched ')' in filter [{trimmed}]."));
                }
            }
            _ => {}
        }
    }
    if in_quote.is_some() {
        return Err(format!("Unterminated quoted string in filter [{trimmed}]."));
    }
    if depth != 0 {
        return Err(format!("More tokens expected [{trimmed} *HERE*]."));
    }

    let raw_tokens = tokenize(trimmed);
    let mut in_list_depth: usize = 0;
    let is_valid_bare_op =
        |s: &str| matches!(s, "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">=");
    let mut prev_was_value_pos = false;
    for i in 0..raw_tokens.len() {
        if raw_tokens[i] == Token::LParen {
            let starts_list = i > 0
                && matches!(
                    &raw_tokens[i - 1],
                    Token::Word(w)
                        if matches!(w.as_str(), "=" | ":")
                            || (ends_with_dangling_operator(w)
                                && (w.ends_with('=') || w.ends_with(':'))
                                && !w.ends_with("!=")
                                && !w.ends_with("<=")
                                && !w.ends_with(">="))
                );
            if starts_list || in_list_depth > 0 {
                in_list_depth += 1;
            }
            prev_was_value_pos = false;
            continue;
        }
        if raw_tokens[i] == Token::RParen {
            in_list_depth = in_list_depth.saturating_sub(1);
            prev_was_value_pos = false;
            continue;
        }
        if let Token::Word(w) = &raw_tokens[i] {
            let in_rhs_value_pos = !prev_was_value_pos
                && i > 0
                && matches!(
                    &raw_tokens[i - 1],
                    Token::Word(prev)
                        if is_valid_bare_op(prev) || ends_with_dangling_operator(prev)
                );
            let is_spaced_op_rhs = !prev_was_value_pos
                && i > 0
                && matches!(
                    &raw_tokens[i - 1],
                    Token::Word(prev)
                        if !is_valid_bare_op(prev)
                            && !has_completed_operator(prev)
                            && !ends_with_dangling_operator(prev)
                )
                && starts_with_valid_op_and_rhs(w);
            if in_list_depth == 0
                && !in_rhs_value_pos
                && !is_spaced_op_rhs
                && has_malformed_operator(w)
            {
                return Err(format!("Malformed operator in filter [{trimmed}]."));
            }
            prev_was_value_pos = in_rhs_value_pos || is_spaced_op_rhs;
            // Only `=` and `:` allow list operands `(...)`; `!=`, `<`, `<=`, `>`, `>=`, `~`, `!~` before `(` are invalid
            let is_bad_op_before_list = i + 1 < raw_tokens.len()
                && raw_tokens[i + 1] == Token::LParen
                && (matches!(w.as_str(), "!=" | "<=" | ">=" | "<" | ">" | "~" | "!~")
                    || ["!=", "<=", ">=", "!~", "<", ">", "~"]
                        .iter()
                        .any(|op| w.ends_with(op) && !has_completed_operator(w)));
            if is_bad_op_before_list {
                return Err(format!("Term operand expected in filter [{trimmed}]."));
            }
        } else {
            // Unquoted logical keyword (AND/OR/NOT) immediately after `key=` / `key =` is invalid
            // outside IN-lists (unless quoted, in which case it is Token::Word).
            if in_list_depth == 0
                && i > 0
                && matches!(
                    &raw_tokens[i - 1],
                    Token::Word(prev)
                        if is_valid_bare_op(prev) || ends_with_dangling_operator(prev)
                )
            {
                return Err(format!(
                    "Logical operator not expected in filter [{trimmed}]."
                ));
            }
            prev_was_value_pos = false;
        }
        // Upstream `resource_filter.py:252`: `-` can only invert a key/restriction term, not `(...)`.
        if raw_tokens[i] == Token::DashNot
            && in_list_depth == 0
            && raw_tokens.get(i + 1) == Some(&Token::LParen)
        {
            return Err(format!("Term expected after '-' in filter [{trimmed}]."));
        }
    }

    // Validate IN-list syntax (reject empty comma-separated elements like `id=(,)`, `id=(a,)`, `id=(a,,b)`)
    {
        let is_bare_op =
            |s: &str| matches!(s, "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">=");
        let mut ti = 0;
        while ti < raw_tokens.len() {
            let in_list_start = if let Token::Word(w) = &raw_tokens[ti]
                && raw_tokens.get(ti + 1) == Some(&Token::LParen)
                && !is_bare_op(w)
                && ends_with_dangling_operator(w)
                && ((w.ends_with('=')
                    && !w.ends_with("!=")
                    && !w.ends_with("<=")
                    && !w.ends_with(">="))
                    || w.ends_with(':'))
            {
                Some(ti + 2)
            } else if let Token::Word(lhs) = &raw_tokens[ti]
                && !is_bare_op(lhs)
                && !has_completed_operator(lhs)
                && !ends_with_dangling_operator(lhs)
                && let Some(Token::Word(op)) = raw_tokens.get(ti + 1)
                && raw_tokens.get(ti + 2) == Some(&Token::LParen)
                && matches!(op.as_str(), "=" | ":")
            {
                Some(ti + 3)
            } else {
                None
            };
            if let Some(start) = in_list_start {
                let mut j = start;
                let mut depth = 1usize;
                let mut prev_ended_comma = false;
                while j < raw_tokens.len() && depth > 0 {
                    if raw_tokens[j] == Token::LParen {
                        depth += 1;
                        prev_ended_comma = false;
                        j += 1;
                        continue;
                    }
                    if raw_tokens[j] == Token::RParen {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        prev_ended_comma = false;
                        j += 1;
                        continue;
                    }
                    if let Token::Word(w) = &raw_tokens[j] {
                        let trimmed_w = w.trim();
                        // Split outside quotes on `,` preserving empty slots
                        let mut parts: Vec<String> = Vec::new();
                        let mut cur = String::new();
                        let mut in_q: Option<char> = None;
                        let mut esc = false;
                        for ch in trimmed_w.chars() {
                            if esc {
                                cur.push(ch);
                                esc = false;
                                continue;
                            }
                            if ch == '\\' && in_q.is_some() {
                                cur.push(ch);
                                esc = true;
                                continue;
                            }
                            if let Some(q) = in_q {
                                cur.push(ch);
                                if ch == q {
                                    in_q = None;
                                }
                                continue;
                            }
                            if ch == '"' || ch == '\'' {
                                in_q = Some(ch);
                                cur.push(ch);
                                continue;
                            }
                            if ch == ',' {
                                parts.push(std::mem::take(&mut cur));
                            } else {
                                cur.push(ch);
                            }
                        }
                        parts.push(cur);
                        if parts.len() > 1 {
                            // Upstream `Lexer.Args(separators=' \t\n,')`: any token starting with
                            // an unquoted comma after whitespace (or double comma) has an empty
                            // leading argument and raises `ExpressionSyntaxError("Argument expected")`.
                            if parts[0].trim().is_empty() {
                                return Err(format!("Argument expected in filter [{trimmed}]."));
                            }
                            for p in &parts[1..parts.len() - 1] {
                                if p.trim().is_empty() {
                                    return Err(format!(
                                        "Argument expected in filter [{trimmed}]."
                                    ));
                                }
                            }
                            prev_ended_comma = parts.last().is_some_and(|p| p.trim().is_empty());
                        } else {
                            prev_ended_comma = false;
                        }
                    } else if matches!(
                        &raw_tokens[j],
                        Token::And | Token::Or | Token::Not | Token::DashNot
                    ) {
                        // Upstream `resource_filter.py:320-325`: logical keywords inside an IN-list
                        // are valid tokens (filtered out after lexing), so they satisfy a preceding comma.
                        prev_ended_comma = false;
                    }
                    j += 1;
                }
                if prev_ended_comma {
                    return Err(format!("Argument expected in filter [{trimmed}]."));
                }
                ti = j + 1;
                continue;
            }
            ti += 1;
        }
    }

    let tokens = merge_spaced_operators(raw_tokens);
    // Validate syntax structure: no empty `()`, no leading/trailing/consecutive binary ops, no dangling NOT.
    // Note: in upstream `resource_filter.py`, mixing explicit `AND` and `OR` without parens is an error,
    // whereas implicit whitespace conjunction (and `-term`) MAY be mixed with `OR` (with `OR` binding tighter).
    let mut prev_was_term = false;
    let mut scope_has_and: Vec<bool> = vec![false];
    let mut scope_has_or: Vec<bool> = vec![false];
    for (idx, tok) in tokens.iter().enumerate() {
        match tok {
            Token::LParen => {
                scope_has_and.push(false);
                scope_has_or.push(false);
                prev_was_term = false;
            }
            Token::RParen => {
                // Standalone empty parens `()` or nested empty parens `(())` are valid no-ops in
                // Python gcloud, whereas `a=1 AND ()` is an error.
                let is_all_empty_parens = tokens
                    .iter()
                    .all(|t| matches!(t, Token::LParen | Token::RParen));
                if !prev_was_term && !is_all_empty_parens {
                    return Err(format!("Term operand expected in filter [{trimmed}]."));
                }
                scope_has_and.pop();
                scope_has_or.pop();
                prev_was_term = true;
            }
            Token::And => {
                if !prev_was_term {
                    return Err(format!(
                        "Term operand expected before AND in filter [{trimmed}]."
                    ));
                }
                if let Some(has_or) = scope_has_or.last()
                    && *has_or
                {
                    return Err(format!(
                        "Parenthesis grouping is required when AND and OR are combined [{trimmed}]."
                    ));
                }
                if let Some(has_and) = scope_has_and.last_mut() {
                    *has_and = true;
                }
                prev_was_term = false;
            }
            Token::Or => {
                if !prev_was_term {
                    return Err(format!(
                        "Term operand expected before OR in filter [{trimmed}]."
                    ));
                }
                if let Some(has_and) = scope_has_and.last()
                    && *has_and
                {
                    return Err(format!(
                        "Parenthesis grouping is required when AND and OR are combined [{trimmed}]."
                    ));
                }
                if let Some(has_or) = scope_has_or.last_mut() {
                    *has_or = true;
                }
                prev_was_term = false;
            }
            Token::Not => {
                prev_was_term = false;
            }
            Token::DashNot => {
                // Upstream `resource_filter.py`: bare `-` at EOI or before `)` is a no-op
                // matching all items (not a missing-operand syntax error).
                let next_is_end = matches!(tokens.get(idx + 1), None | Some(Token::RParen));
                prev_was_term = next_is_end;
            }
            Token::Word(w) => {
                if let Some((pos, op)) = find_operator_outside_quotes(w) {
                    if pos == 0 {
                        return Err(format!(
                            "Non-empty key name expected in filter [{trimmed}]."
                        ));
                    }
                    let lhs_raw = &w[..pos];
                    if has_empty_dotted_key_segment(lhs_raw)
                        || lhs_raw.starts_with('?')
                        || lhs_raw.split('.').any(|seg| {
                            let s = seg.trim();
                            !s.is_empty()
                                && !s.starts_with('"')
                                && !s.starts_with('\'')
                                && s.starts_with('?')
                        })
                    {
                        return Err(format!("Non-empty key name expected [{trimmed}]."));
                    }
                    crate::projection::validate_transform_calls_in_expr(lhs_raw)
                        .map_err(|e| format!("{e} in filter [{trimmed}]."))?;
                    let rhs_raw = &w[pos + op.len()..];
                    if rhs_raw.is_empty() {
                        return Err(format!("Term operand expected in filter [{trimmed}]."));
                    }
                    if matches!(rhs_raw, "AND" | "OR" | "NOT") {
                        return Err(format!(
                            "Logical operator not expected in filter [{trimmed}]."
                        ));
                    }
                    if op == "=" && rhs_raw.starts_with('=') {
                        return Err(format!("Invalid operator [==] in filter [{trimmed}]."));
                    }
                    if op == ":" {
                        let pat = unquote_unescape(rhs_raw);
                        if pat.matches('*').count() > 1 {
                            return Err(format!("At most one * expected in : patterns [{pat}]."));
                        }
                    }
                    if matches!(op, "~" | "!~") {
                        let pat = unquote_unescape(rhs_raw);
                        if let Err(e) = compile_filter_regex(&pat) {
                            return Err(format!("Filter expression RE pattern [{pat}]: {e}"));
                        }
                    }
                } else if !w.starts_with('"')
                    && !w.starts_with('\'')
                    && w.contains('(')
                    && w.ends_with(')')
                {
                    let open_pos = w.find('(').unwrap_or(0);
                    let before_paren = &w[..open_pos];
                    if before_paren.contains('.') {
                        return Err(format!(
                            "Operator expected after key transform [{w}] in filter [{trimmed}]."
                        ));
                    }
                    let fn_name = before_paren;
                    if !fn_name.is_empty()
                        && fn_name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        if !crate::projection::is_known_transform_name(fn_name) {
                            return Err(format!(
                                "Unknown transform function [{fn_name}] in filter [{trimmed}]."
                            ));
                        }
                        crate::projection::validate_transform_calls_in_expr(w)
                            .map_err(|e| format!("{e} in filter [{trimmed}]."))?;
                    }
                }
                prev_was_term = true;
            }
        }
    }
    if !tokens.is_empty() && !prev_was_term {
        return Err(format!("Term operand expected in filter [{trimmed}]."));
    }
    Ok(())
}

/// Returns true iff `w` contains a malformed operator at the operator position
/// (e.g. `==`, `:=`, `=!`, `=<`, `=>`, `<>`, `::`, `~~`, `<<`, `>>`, or bare `!` not followed by `=`/`~`),
/// without falsely rejecting `==` inside an unquoted RHS value like `name=YWJj==`.
fn has_malformed_operator(w: &str) -> bool {
    let bytes = w.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    let mut paren_depth: usize = 0;
    let is_op_byte = |b: u8| matches!(b, b':' | b'=' | b'!' | b'<' | b'>' | b'~');
    for i in 0..bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            in_quote = Some(b);
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
            continue;
        }
        if b == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            continue;
        }
        if paren_depth > 0 {
            continue;
        }
        if is_op_byte(b) {
            if b == b'!' {
                let next = bytes.get(i + 1).copied();
                if !matches!(next, Some(b'=') | Some(b'~')) {
                    return true;
                }
                // Valid 2-char operators `!=` and `!~` accept any RHS chars (e.g. `ip!=::1`, `msg!=!ok`).
                return false;
            }
            if let Some(next) = bytes.get(i + 1).copied()
                && is_op_byte(next)
            {
                let valid_2char = matches!((b, next), (b'<', b'=') | (b'>', b'='));
                if !valid_2char {
                    return true;
                }
                // Valid 2-char operators `<=` and `>=` accept any RHS chars.
            }
            return false;
        }
    }
    false
}

fn find_operator_outside_quotes(term: &str) -> Option<(usize, &'static str)> {
    const OPS: &[&str] = &["!=", "!~", "<=", ">=", "=", "~", ":", "<", ">"];
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut paren_depth: usize = 0;
    for (i, ch) in term.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            continue;
        }
        if ch == '(' {
            paren_depth += 1;
            continue;
        }
        if ch == ')' {
            paren_depth = paren_depth.saturating_sub(1);
            continue;
        }
        if paren_depth > 0 {
            continue;
        }
        let rest = &term[i..];
        if let Some(&op) = OPS.iter().find(|&&op| rest.starts_with(op)) {
            return Some((i, op));
        }
    }
    None
}

/// Returns true iff `w` already has a comparison operator with a non-empty RHS (e.g. `id!=foo=`),
/// so a trailing `=`/`:`/etc. is part of the value, NOT a dangling operator awaiting the next token.
fn has_completed_operator(w: &str) -> bool {
    if let Some((pos, op)) = find_operator_outside_quotes(w) {
        pos + op.len() < w.len()
    } else {
        false
    }
}

/// Returns true iff `w` ends with a comparison operator that has no RHS yet (e.g. `name=`, `count>=`).
fn ends_with_dangling_operator(w: &str) -> bool {
    if let Some((pos, op)) = find_operator_outside_quotes(w) {
        pos + op.len() == w.len()
    } else {
        false
    }
}

/// Prune `null` entries from objects (and remove objects that become empty after pruning)
/// matching upstream `resource_projector.MakeSerializable` before `--filter` evaluation.
fn prune_serializable_nulls(val: &Value) -> Option<Value> {
    match val {
        Value::Null => None,
        Value::Array(arr) => Some(Value::Array(
            arr.iter().filter_map(prune_serializable_nulls).collect(),
        )),
        Value::Object(map) => {
            if map.is_empty() {
                return Some(Value::Object(serde_json::Map::new()));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if let Some(pv) = prune_serializable_nulls(v) {
                    out.insert(k.clone(), pv);
                }
            }
            if out.is_empty() {
                None
            } else {
                Some(Value::Object(out))
            }
        }
        other => Some(other.clone()),
    }
}

/// Evaluate a gcloud `--filter` expression against a JSON resource.
pub fn matches_filter(resource: &Value, expr: &str) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return true;
    }
    let cleaned = prune_serializable_nulls(resource).unwrap_or(Value::Null);
    let tokens = merge_spaced_operators(tokenize(trimmed));
    let mut pos = 0;
    eval_or(&cleaned, &tokens, &mut pos, 0)
}

/// Merge spaced binary comparison tokens such as `name = default` or `count >= 5`,
/// AND expand gcloud IN-list syntax `key=(v1, v2)` into `(key=v1 OR key=v2)`.
fn merge_spaced_operators(tokens: Vec<Token>) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        // Expand `key=(v1, v2)` or `key = (v1, v2)` or `key:(v1, v2)` into `(key=v1 OR key=v2)`.
        // Only `=` and `:` with a non-empty key LHS allow list operands (`!=` is NOT expanded, and `=()` / `< = ()` must stay invalid!).
        let is_bare_op =
            |s: &str| matches!(s, "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">=");
        let in_list = if i + 1 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && tokens[i + 1] == Token::LParen
            && !is_bare_op(lhs)
            && ends_with_dangling_operator(lhs)
            && ((lhs.ends_with('=')
                && !lhs.ends_with("!=")
                && !lhs.ends_with("<=")
                && !lhs.ends_with(">="))
                || lhs.ends_with(':'))
        {
            Some((lhs.clone(), i + 2))
        } else if i + 2 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && !is_bare_op(lhs)
            && !has_completed_operator(lhs)
            && !ends_with_dangling_operator(lhs)
            && let Token::Word(op) = &tokens[i + 1]
            && matches!(op.as_str(), "=" | ":")
            && tokens[i + 2] == Token::LParen
        {
            Some((format!("{lhs}{op}"), i + 3))
        } else {
            None
        };
        if let Some((prefix, start)) = in_list {
            let mut j = start;
            let mut depth = 1usize;
            let mut vals = Vec::new();
            let mut closed_cleanly = false;
            while j < tokens.len() {
                if tokens[j] == Token::LParen {
                    depth += 1;
                    j += 1;
                    continue;
                }
                if tokens[j] == Token::RParen {
                    depth -= 1;
                    j += 1;
                    if depth == 0 {
                        closed_cleanly = true;
                        break;
                    }
                    continue;
                }
                if let Token::Word(w) = &tokens[j] {
                    // Upstream `resource_filter.py`: nested `(...)` inside an IN-list produces a
                    // nested sublist (`['foo', ['default']]`), which never matches a scalar field;
                    // only collect top-level (`depth == 1`) elements as scalar candidates.
                    if depth == 1 {
                        for part in crate::projection::split_top_level(w, ',') {
                            let p = part.trim();
                            if !p.is_empty() && !matches!(p, "AND" | "OR" | "NOT") {
                                vals.push(p.to_string());
                            }
                        }
                    }
                    j += 1;
                } else if matches!(
                    tokens[j],
                    Token::And | Token::Or | Token::Not | Token::DashNot
                ) {
                    // Upstream resource_filter.py ignores logical keywords inside `(...)` list operands
                    j += 1;
                } else {
                    break;
                }
            }
            if closed_cleanly {
                if vals.is_empty() {
                    // Empty IN-list `key=()` is valid in Python gcloud and matches nothing
                    out.push(Token::Word("__GCLOUD_RS_NEVER_MATCH__=1".to_string()));
                } else {
                    out.push(Token::LParen);
                    for (vi, v) in vals.into_iter().enumerate() {
                        if vi > 0 {
                            out.push(Token::Or);
                        }
                        let safe_v = if v.starts_with('=') {
                            format!("\"{}\"", v.replace('"', "\\\""))
                        } else {
                            v
                        };
                        out.push(Token::Word(format!("{prefix}{safe_v}")));
                    }
                    out.push(Token::RParen);
                }
                i = j;
                continue;
            }
        }
        if i + 2 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && !has_completed_operator(lhs)
            && !ends_with_dangling_operator(lhs)
            && let Token::Word(op) = &tokens[i + 1]
            && matches!(
                op.as_str(),
                "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">="
            )
            && let Token::Word(rhs) = &tokens[i + 2]
        {
            // Quote a literal rhs starting with `=` (e.g. `name = = foo` -> `name="=" foo`)
            // so it matches Python's literal RHS parsing rather than turning into `==`/`<=`/`>=`.
            let safe_rhs = if rhs.starts_with('=') {
                format!("\"{}\"", rhs.replace('"', "\\\""))
            } else {
                rhs.clone()
            };
            out.push(Token::Word(format!("{lhs}{op}{safe_rhs}")));
            i += 3;
            continue;
        }
        // Also handle `name =default`, `count >=5`, `key.fn() =val` (whitespace before op, none after)
        if i + 1 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && !is_bare_op(lhs)
            && !has_completed_operator(lhs)
            && !ends_with_dangling_operator(lhs)
            && let Token::Word(op_rhs) = &tokens[i + 1]
            && starts_with_valid_op_and_rhs(op_rhs)
        {
            out.push(Token::Word(format!("{lhs}{op_rhs}")));
            i += 2;
            continue;
        }
        // Also handle `name= default` (only when `lhs` has a dangling operator, NOT `id!=foo=`)
        if i + 1 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && ends_with_dangling_operator(lhs)
            && let Token::Word(rhs) = &tokens[i + 1]
        {
            let safe_rhs = if rhs.starts_with('=') {
                format!("\"{}\"", rhs.replace('"', "\\\""))
            } else {
                rhs.clone()
            };
            out.push(Token::Word(format!("{lhs}{safe_rhs}")));
            i += 2;
            continue;
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

/// Filter a slice of resources while maintaining per-filter-term datetime normalization state
/// across items (matching upstream `resource_expr.py:500-535, 590-591`).
pub fn filter_items(items: &mut Vec<Value>, expr: &str) {
    struct DtNormGuard;
    impl Drop for DtNormGuard {
        fn drop(&mut self) {
            DT_NORM_KEYS.with(|c| {
                c.borrow_mut().clear();
            });
            DT_NORM_ACTIVE.with(|a| a.set(false));
        }
    }
    DT_NORM_KEYS.with(|c| c.borrow_mut().clear());
    DT_NORM_ACTIVE.with(|a| a.set(true));
    let _guard = DtNormGuard;
    items.retain(|item| matches_filter(item, expr));
}

thread_local! {
    static DT_NORM_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DT_NORM_KEYS: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

fn format_py_datetime_repr(dt: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::{Datelike, Timelike};
    let y = dt.year();
    let m = dt.month();
    let d = dt.day();
    let h = dt.hour();
    let min = dt.minute();
    let sec = dt.second();
    let micro = dt.timestamp_subsec_micros();
    if micro > 0 {
        format!("datetime.datetime({y}, {m}, {d}, {h}, {min}, {sec}, {micro}, tzinfo=tzutc())")
    } else if sec > 0 {
        format!("datetime.datetime({y}, {m}, {d}, {h}, {min}, {sec}, tzinfo=tzutc())")
    } else {
        format!("datetime.datetime({y}, {m}, {d}, {h}, {min}, tzinfo=tzutc())")
    }
}

/// True when `tok` starts with a valid binary comparison operator immediately followed by a
/// non-empty RHS (e.g. `=val`, `!=val`, `:val`, `~^foo`, `>=5`), rejecting any malformed 2-char
/// operator combination where both bytes are in `:=!<>~` except `!=`, `!~`, `<=`, `>=`.
/// Upstream `_ParseOperator` consumes at most 2 operator chars, so a 3rd operator char (`!==val`)
/// begins the RHS operand.
fn starts_with_valid_op_and_rhs(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    let is_op_byte = |b: u8| matches!(b, b':' | b'=' | b'!' | b'<' | b'>' | b'~');
    if bytes.len() >= 2 && is_op_byte(bytes[0]) && is_op_byte(bytes[1]) {
        let pair = &tok[..2];
        if !matches!(pair, "!=" | "!~" | "<=" | ">=") {
            return false;
        }
        return bytes.len() > 2;
    }
    for op in ["!=", "<=", ">=", "!~", "=", ":", "~", "<", ">"] {
        if let Some(rest) = tok.strip_prefix(op) {
            return !rest.is_empty();
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    Not,
    DashNot,
    Word(String),
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut paren_is_in_list: Vec<bool> = Vec::new();
    let mut last_was_dash_not = false;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            // Upstream `_ParseTerm` consumes at most ONE leading `-` even across whitespace
            // (`- -key=val` parses `-key` as the key name), so keep `last_was_dash_not` across spaces.
            i += 1;
            continue;
        }
        if chars[i] == '(' {
            last_was_dash_not = false;
            let is_in_list_paren = matches!(
                out.last(),
                Some(Token::Word(w))
                    if matches!(w.as_str(), "=" | ":")
                        || (ends_with_dangling_operator(w)
                            && (w.ends_with('=') || w.ends_with(':'))
                            && !w.ends_with("!=")
                            && !w.ends_with("<=")
                            && !w.ends_with(">="))
            );
            paren_is_in_list.push(is_in_list_paren);
            out.push(Token::LParen);
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            last_was_dash_not = false;
            paren_is_in_list.pop();
            out.push(Token::RParen);
            i += 1;
            continue;
        }
        // Leading `-` is a logical NOT except right after a comparison operator, inside an IN-list
        // `key=(...)`, or immediately after another `-` (`--key=val` is NOT double negation, whereas
        // `NOT -key=val` IS double negation!).
        let in_value_list = paren_is_in_list.last().copied().unwrap_or(false);
        let prev_is_value_context = in_value_list
            || matches!(
                out.last(),
                Some(Token::Word(w))
                    if matches!(w.as_str(), "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">=")
                        || ends_with_dangling_operator(w)
            );
        if chars[i] == '-' && !prev_is_value_context && !last_was_dash_not {
            // Upstream `resource_filter.py:261-308`: `-` ALWAYS acts as DashNot even at EOI
            // or before `)`, where the inverted empty restriction evaluates to `!true == false`.
            out.push(Token::DashNot);
            last_was_dash_not = true;
            i += 1;
            continue;
        }
        last_was_dash_not = false;
        let mut word = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != ')' {
            if chars[i] == '\\' && i + 1 < chars.len() {
                // Backslash escape outside quotes: preserve both chars so unquoted `a\"b`
                // does not start a quoted span.
                word.push('\\');
                word.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if chars[i] == '(' {
                // Keep balanced `(...)` attached to dotted key transforms (`name.lower()=default`)
                // and top-level transform functions (`firstof(id, name)=core`), while leaving
                // IN-list `key=(...)` separate.
                let is_top_level_fn = !word.is_empty()
                    && !matches!(word.as_str(), "AND" | "OR" | "NOT")
                    && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if (word.contains('.') || is_top_level_fn)
                    && !has_completed_operator(&word)
                    && !ends_with_dangling_operator(&word)
                {
                    let mut pdepth = 0usize;
                    while i < chars.len() {
                        let ch = chars[i];
                        if ch == '"' || ch == '\'' {
                            let q = ch;
                            word.push(q);
                            i += 1;
                            while i < chars.len() && chars[i] != q {
                                if chars[i] == '\\' && i + 1 < chars.len() {
                                    word.push('\\');
                                    word.push(chars[i + 1]);
                                    i += 2;
                                } else {
                                    word.push(chars[i]);
                                    i += 1;
                                }
                            }
                            if i < chars.len() {
                                word.push(chars[i]);
                                i += 1;
                            }
                            continue;
                        }
                        word.push(ch);
                        i += 1;
                        if ch == '(' {
                            pdepth += 1;
                        } else if ch == ')' {
                            pdepth = pdepth.saturating_sub(1);
                            if pdepth == 0 {
                                break;
                            }
                        }
                    }
                    continue;
                }
                break;
            }
            if chars[i] == '"' || chars[i] == '\'' {
                let q = chars[i];
                word.push(q);
                i += 1;
                while i < chars.len() && chars[i] != q {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        // Preserve backslash escapes verbatim in Token::Word so quote-aware
                        // scanners never misidentify escaped inner quotes (`\"`) as closing quotes.
                        word.push('\\');
                        word.push(chars[i + 1]);
                        i += 2;
                    } else {
                        word.push(chars[i]);
                        i += 1;
                    }
                }
                if i < chars.len() {
                    word.push(chars[i]);
                    i += 1;
                }
            } else {
                word.push(chars[i]);
                i += 1;
            }
        }
        let next_is_rparen = i < chars.len() && chars[i] == ')';
        match word.as_str() {
            "AND" => out.push(Token::And),
            "OR" => out.push(Token::Or),
            // Upstream `resource_filter.py:288-305`: `NOT` immediately followed by `)` (e.g. `(NOT)`)
            // is a global restriction for `"NOT"`, NOT a prefix negation operator.
            "NOT" if !next_is_rparen => out.push(Token::Not),
            _ => out.push(Token::Word(word)),
        }
    }
    out
}

// Upstream `resource_filter.py` precedence (lowest -> highest):
//   implicit-AND (whitespace) < OR < explicit AND < NOT < primary
fn eval_or(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    if depth > MAX_FILTER_DEPTH {
        return false;
    }
    let mut left = eval_or_clause(res, tokens, pos, depth);
    while *pos < tokens.len()
        && matches!(
            tokens[*pos],
            Token::Word(_) | Token::LParen | Token::Not | Token::DashNot
        )
    {
        let right = eval_or_clause(res, tokens, pos, depth);
        left = left && right;
    }
    left
}

fn eval_or_clause(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    let mut left = eval_explicit_and(res, tokens, pos, depth);
    while *pos < tokens.len() && tokens[*pos] == Token::Or {
        *pos += 1;
        let right = eval_explicit_and(res, tokens, pos, depth);
        left = left || right;
    }
    left
}

fn eval_explicit_and(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    let mut left = eval_not(res, tokens, pos, depth);
    while *pos < tokens.len() && tokens[*pos] == Token::And {
        *pos += 1;
        let right = eval_not(res, tokens, pos, depth);
        left = left && right;
    }
    left
}

fn eval_not(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    // Upstream `resource_filter.py:252-298`: `_ParseAndTerm` consumes at most ONE `NOT` and calls
    // `_ParseTerm`, which consumes at most ONE `-`. A second `NOT` (e.g. `NOT NOT name=alpha`)
    // falls through to a global restriction for `"NOT"`, while `NOT -key=val` IS double negation.
    if *pos < tokens.len() && tokens[*pos] == Token::Not {
        *pos += 1;
        return !eval_dash_not(res, tokens, pos, depth);
    }
    eval_dash_not(res, tokens, pos, depth)
}

fn eval_dash_not(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    if *pos < tokens.len() && tokens[*pos] == Token::DashNot {
        *pos += 1;
        if *pos >= tokens.len() || tokens[*pos] == Token::RParen {
            // Upstream `resource_filter.py`: bare `-` at EOI or before `)` is a no-op (True).
            return true;
        }
        return !eval_atom(res, tokens, pos, depth);
    }
    eval_atom(res, tokens, pos, depth)
}

fn eval_atom(res: &Value, tokens: &[Token], pos: &mut usize, depth: usize) -> bool {
    if *pos >= tokens.len() {
        return true;
    }
    match &tokens[*pos] {
        Token::Not => {
            // Bare `NOT` in term position (e.g. second `NOT` in `NOT NOT ...`): global restriction.
            *pos += 1;
            value_matches_has(res, "NOT")
        }
        Token::LParen => {
            *pos += 1;
            if *pos < tokens.len() && tokens[*pos] == Token::RParen {
                *pos += 1;
                return true;
            }
            if depth >= MAX_FILTER_DEPTH {
                return false;
            }
            let v = eval_or(res, tokens, pos, depth + 1);
            if *pos < tokens.len() && tokens[*pos] == Token::RParen {
                *pos += 1;
            }
            v
        }
        Token::Word(w) => {
            let term = w.clone();
            *pos += 1;
            eval_term(res, &term)
        }
        _ => {
            *pos += 1;
            true
        }
    }
}

/// Upstream `resource_expr.py:EvaluateGlobalRestriction`: skip Python-falsy values
/// (`None`, `False`, `0`, `0.0`, `""`, `[]`, `{}`), and match `re.escape(term)` case-insensitively
/// with NO HTML stripping and NO NFKD diacritic folding.
fn value_contains_global_term(val: &Value, re: &Regex) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b && re.is_match("True"),
        Value::Number(n) => {
            if n.as_f64().is_none_or(|f| f == 0.0) {
                false
            } else {
                re.is_match(&n.to_string())
            }
        }
        Value::String(s) => !s.is_empty() && re.is_match(s),
        Value::Array(arr) => arr.iter().any(|item| value_contains_global_term(item, re)),
        Value::Object(map) => map.values().any(|v| value_contains_global_term(v, re)),
    }
}

fn eval_term(res: &Value, term: &str) -> bool {
    if term == "__GCLOUD_RS_NEVER_MATCH__=1" {
        return false;
    }
    if let Some((pos, op)) = find_operator_outside_quotes(term) {
        let lhs = term[..pos].trim();
        let rhs = &term[pos + op.len()..];
        let rhs_unescaped = unquote_unescape(rhs);
        return eval_comparison(res, lhs, op, &rhs_unescaped);
    }
    // Top-level global transform predicate (e.g. `firstof(properties.compute.zone, name)` or
    // `len()`): evaluate the transform on the resource and apply Python truthiness.
    if !term.starts_with('"')
        && !term.starts_with('\'')
        && let Some(open) = term.find('(')
        && term.ends_with(')')
    {
        let fn_name = &term[..open];
        if !fn_name.is_empty()
            && fn_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            && crate::projection::is_known_transform_name(fn_name)
        {
            let cols = crate::projection::parse_columns(term);
            if let Some(col) = cols.first() {
                let v = crate::projection::eval_column_value(res, col);
                return match v {
                    Value::Null => false,
                    Value::Bool(b) => b,
                    Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
                    Value::String(s) => !s.is_empty(),
                    Value::Array(a) => !a.is_empty(),
                    Value::Object(m) => !m.is_empty(),
                };
            }
        }
    }
    // Global bare-term restriction: case-insensitive literal regex match on truthy leaf scalars
    let raw_term = unquote_unescape(term);
    if raw_term.is_empty() {
        return true;
    }
    let pat = format!("(?i){}", regex::escape(&raw_term));
    Regex::new(&pat)
        .map(|re| value_contains_global_term(res, &re))
        .unwrap_or(false)
}

fn unquote_unescape(s: &str) -> String {
    let s = s.trim();
    // Upstream `core/resource/lexer.py:Token`: supports mid-token quotes (`al"pha"`),
    // adjacent quoted segments (`"al""pha"`), and backslash escapes both inside and outside quotes.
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
            // Upstream `resource_lex.py:440-449`: outside quotes, `\` ONLY escapes `\`, `"`, `'`;
            // for any other char (`\d`, `\w`, `\.`, `\b`, `\,`), keep BOTH `\` and the char verbatim.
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

fn eval_comparison(res: &Value, path: &str, op: &str, rhs: &str) -> bool {
    let (values, is_empty_array): (Vec<Value>, bool) = if path.contains('(') {
        let cols = crate::projection::parse_columns(path);
        if let Some(col) = cols.first() {
            match crate::projection::eval_column_value(res, col) {
                Value::Null => (Vec::new(), false),
                Value::Array(arr) if arr.is_empty() => (Vec::new(), true),
                Value::Array(arr) => (arr, false),
                other => (vec![other], false),
            }
        } else {
            (Vec::new(), false)
        }
    } else {
        let vals = crate::projection::lookup_values(res, path);
        let empty_arr = vals.is_empty()
            && matches!(
                crate::projection::lookup_single(res, path),
                Some(Value::Array(a)) if a.is_empty()
            );
        (vals, empty_arr)
    };
    if values.is_empty() {
        if is_empty_array {
            return op == "!=";
        }
        return match op {
            "=" => rhs.is_empty() || rhs.eq_ignore_ascii_case("null"),
            ":" => {
                if rhs.is_empty() {
                    true
                } else if rhs == "*" {
                    false
                } else {
                    str_matches_has("null", rhs)
                }
            }
            "!=" => !(rhs.is_empty() || rhs.eq_ignore_ascii_case("null")),
            "~" => Regex::new(rhs).map(|re| re.is_match("")).unwrap_or(false),
            "!~" => Regex::new(rhs).map(|re| !re.is_match("")).unwrap_or(true),
            "<" | "<=" | ">" | ">=" => {
                // Upstream `resource_expr.py:590-591`: if this key was normalized to datetime
                // on a prior resource (or operand is a datetime), `None`/missing never matches ordering.
                let key_is_dt = DT_NORM_ACTIVE.with(|a| a.get())
                    && DT_NORM_KEYS.with(|c| c.borrow().contains(path));
                if key_is_dt {
                    false
                } else {
                    compare_ord(&Value::Null, rhs, op)
                }
            }
            _ => false,
        };
    }

    let allow_dt_norm = !path.contains('(');
    let match_uri_basename = matches!(path, "zone" | "region");
    let matches_eq_with_scope = |v: &Value| -> bool {
        if value_matches_eq_opts(v, rhs, allow_dt_norm) {
            return true;
        }
        if match_uri_basename
            && let Value::String(s) = v
            && s.contains('/')
            && let Some(base) = s.rsplit('/').next()
        {
            return value_matches_eq_opts(&Value::String(base.to_string()), rhs, allow_dt_norm);
        }
        false
    };
    let matches_has_with_scope = |v: &Value| -> bool {
        if value_matches_has_opts(v, rhs, allow_dt_norm) {
            return true;
        }
        if match_uri_basename
            && let Value::String(s) = v
            && s.contains('/')
            && let Some(base) = s.rsplit('/').next()
        {
            return value_matches_has_opts(&Value::String(base.to_string()), rhs, allow_dt_norm);
        }
        false
    };

    let rhs_is_bool_const =
        rhs.trim().eq_ignore_ascii_case("true") || rhs.trim().eq_ignore_ascii_case("false");
    let check_dt_norm_for_op = |op_name: &str| -> Result<bool, ()> {
        if !allow_dt_norm || !DT_NORM_ACTIVE.with(|a| a.get()) {
            return Ok(false);
        }
        let mut saw_dt = false;
        for v in &values {
            if let Value::String(s) = v
                && parse_filter_resource_datetime(s).is_some()
            {
                saw_dt = true;
                break;
            }
        }
        if saw_dt {
            DT_NORM_KEYS.with(|c| {
                c.borrow_mut().insert(path.to_string());
            });
        }
        let key_is_dt = DT_NORM_KEYS.with(|c| c.borrow().contains(path));
        if !key_is_dt {
            return Ok(false);
        }
        if parse_filter_datetime(rhs).is_none() {
            crate::projection::record_transform_error(
                false,
                format!("Unknown string format: {rhs}"),
            );
            return Err(());
        }
        if matches!(op_name, "=" | "!=" | "<" | "<=" | ">" | ">=") {
            for v in &values {
                if let Value::String(s) = v
                    && !s.is_empty()
                    && parse_filter_resource_datetime(s).is_none()
                    && parse_filter_datetime(s).is_none()
                {
                    crate::projection::record_transform_error(
                        false,
                        format!("Unknown string format: {s}"),
                    );
                    return Err(());
                }
            }
        }
        Ok(true)
    };
    match op {
        "=" => {
            if check_dt_norm_for_op("=").is_err() {
                return false;
            }
            values.iter().any(matches_eq_with_scope)
        }
        "!=" => {
            if check_dt_norm_for_op("!=").is_err() {
                return false;
            }
            values.iter().any(|v| {
                // Upstream `resource_expr.py:581-596`: when `operand.numeric_constant` is True
                // (`true`/`false`), numeric match `False` falls through to string comparison so
                // `"1" != true` evaluates `not _WordMatch("1", "true")` -> `True`, while real
                // `bool` `true` stays `False`.
                if rhs_is_bool_const && let Value::String(s) = v {
                    let norm_rhs = normalize_for_search_impl(rhs, false);
                    return !(s == rhs || normalize_for_search(s) == norm_rhs);
                }
                !matches_eq_with_scope(v)
            })
        }
        ":" => values.iter().any(matches_has_with_scope),
        "~" => compile_filter_regex(rhs)
            .map(|re| {
                values.iter().any(|v| match v {
                    Value::Object(_) | Value::Array(_) => false,
                    _ => re.is_match(&value_to_string(v)),
                })
            })
            .unwrap_or(false),
        "!~" => compile_filter_regex(rhs)
            .map(|re| {
                values.iter().any(|v| match v {
                    Value::Object(_) | Value::Array(_) => false,
                    _ => !re.is_match(&value_to_string(v)),
                })
            })
            .unwrap_or(true),
        "<" | "<=" | ">" | ">=" => {
            let Ok(key_is_dt) = check_dt_norm_for_op(op) else {
                return false;
            };
            values.iter().any(|v| {
                if key_is_dt && (v.is_null() || v.as_str().is_some_and(|s| s.is_empty())) {
                    return false;
                }
                compare_ord_opts(v, rhs, op, allow_dt_norm)
            })
        }
        _ => false,
    }
}

enum FilterRegex {
    Fast(Regex),
    Fancy(fancy_regex::Regex),
}

impl FilterRegex {
    fn is_match(&self, text: &str) -> bool {
        match self {
            FilterRegex::Fast(r) => r.is_match(text),
            FilterRegex::Fancy(r) => r.is_match(text).unwrap_or(false),
        }
    }
}

fn compile_filter_regex(pat: &str) -> Result<FilterRegex, String> {
    match Regex::new(pat) {
        Ok(r) => Ok(FilterRegex::Fast(r)),
        Err(e) => match fancy_regex::Regex::new(pat) {
            Ok(fr) => Ok(FilterRegex::Fancy(fr)),
            Err(_) => Err(e.to_string()),
        },
    }
}

/// Strip PEP 515 single-underscore digit separators (`1_000`, `1_0.5_0`, `1e1_0`) matching Python
/// `int()` / `float()`, returning `None` if underscores are placed illegally.
fn normalize_py_numeric_underscores(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if !t.contains('_') {
        return Some(t.to_string());
    }
    let bytes = t.as_bytes();
    let mut out = String::with_capacity(t.len());
    for i in 0..bytes.len() {
        if bytes[i] == b'_' {
            let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit();
            let next_digit = i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
            if !prev_digit || !next_digit {
                return None;
            }
        } else {
            out.push(bytes[i] as char);
        }
    }
    Some(out)
}

fn parse_py_f64(raw: &str) -> Option<f64> {
    let clean = normalize_py_numeric_underscores(raw)?;
    clean.parse::<f64>().ok().filter(|f| !f.is_nan())
}

fn parse_py_i128(raw: &str) -> Option<i128> {
    let clean = normalize_py_numeric_underscores(raw)?;
    clean.parse::<i128>().ok()
}

fn parse_py_u128(raw: &str) -> Option<u128> {
    let clean = normalize_py_numeric_underscores(raw)?;
    clean.parse::<u128>().ok()
}

fn numeric_operand_matches(val: &Value, rhs: &str) -> bool {
    let parse_rhs_num = |s: &str| -> Option<f64> {
        let t = s.trim();
        if t.eq_ignore_ascii_case("true") {
            return Some(1.0);
        }
        if t.eq_ignore_ascii_case("false") {
            return Some(0.0);
        }
        parse_py_f64(t)
    };
    let val_num: Option<f64> = match val {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().filter(|f| !f.is_nan()),
        Value::String(s) => parse_py_f64(s),
        _ => None,
    };
    if let (Some(a), Some(b)) = (val_num, parse_rhs_num(rhs)) {
        return a == b;
    }
    false
}

fn format_py_numeric_for_has(f: f64) -> String {
    if f.is_infinite() {
        return if f.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    let s = format!("{f}");
    if s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn value_matches_has(val: &Value, rhs: &str) -> bool {
    value_matches_has_opts(val, rhs, true)
}

fn value_matches_has_opts(val: &Value, rhs: &str, allow_dt_norm: bool) -> bool {
    match val {
        Value::Null => {
            if rhs.is_empty() {
                true
            } else if rhs == "*" {
                false
            } else {
                str_matches_has("null", rhs)
            }
        }
        Value::Object(map) => {
            if rhs == "*" {
                !map.is_empty()
            } else {
                // Upstream `resource_expr.py:197-218` (`_WordMatch`): unpacks only one dict level,
                // matching nested dict/list values via `repr(v)` rather than recursive numeric coercion.
                map.iter().any(|(k, v)| {
                    if str_matches_has(k, rhs) {
                        return true;
                    }
                    match v {
                        Value::Object(_) | Value::Array(_) => {
                            let r = crate::py_str_value(v);
                            str_matches_has(&r, rhs)
                        }
                        _ => value_matches_has_opts(v, rhs, allow_dt_norm),
                    }
                })
            }
        }
        Value::Array(arr) => {
            if rhs == "*" {
                !arr.is_empty()
            } else {
                arr.iter()
                    .any(|item| value_matches_has_opts(item, rhs, allow_dt_norm))
            }
        }
        _ => {
            if rhs == "*" {
                // Upstream `_ExprHAS` runs `NormalizeForSearch(value, html=True)` and matches `.`,
                // so HTML-only strings (e.g. `<b></b>`) and `\n`-only strings do NOT match `:*`.
                let s = value_to_string(val);
                let stripped = strip_html_tags(&s);
                return stripped.chars().any(|c| c != '\n');
            }
            if !rhs.contains('*') {
                // Upstream `resource_expr.py:135-143, 520-531`: normalize ISO datetimes on HAS;
                // if equal return true, else fall through to `NormalizeForSearch(repr(datetime))`.
                if allow_dt_norm
                    && let Value::String(s) = val
                    && let Some(a) = parse_filter_resource_datetime(s)
                {
                    if let Some(b) = parse_filter_datetime(rhs)
                        && a == b
                    {
                        return true;
                    }
                    let py_repr = format_py_datetime_repr(a);
                    return str_matches_has(&py_repr, rhs);
                }
                // Upstream `resource_expr.py:115-126, 581-588`: when RHS is a non-boolean numeric
                // operand and `val` parses numerically, HAS matches against the canonicalized
                // number (trailing `.0*` stripped) WITHOUT falling back to raw `"5.0"` / `"05"`.
                let rhs_trim = rhs.trim();
                let rhs_is_bool =
                    rhs_trim.eq_ignore_ascii_case("true") || rhs_trim.eq_ignore_ascii_case("false");
                if !rhs_is_bool && let Some(rhs_num) = parse_py_f64(rhs_trim) {
                    let val_num = match val {
                        Value::Number(n) => n.as_f64().filter(|f| !f.is_nan()),
                        Value::String(s) => parse_py_f64(s),
                        _ => None,
                    };
                    if let Some(vn) = val_num {
                        if vn == rhs_num {
                            return true;
                        }
                        let canon_v = format_py_numeric_for_has(vn);
                        let canon_r = format_py_numeric_for_has(rhs_num);
                        return str_matches_has(&canon_v, &canon_r);
                    }
                } else if numeric_operand_matches(val, rhs) {
                    return true;
                }
            }
            let s = value_to_string(val);
            str_matches_has(&s, rhs)
        }
    }
}

fn strip_html_tags(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('<') {
        return std::borrow::Cow::Borrowed(s);
    }
    // Upstream `resource_expr.py:76-77`: `re.sub('<[^>]*>', '', text)`.
    // Do NOT flush on nested `<`; an open `<` consumes everything up to the next `>`.
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in s.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
                tag_buf.clear();
            } else {
                tag_buf.push(ch);
            }
        } else if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            tag_buf.push('<');
        } else {
            out.push(ch);
        }
    }
    if in_tag {
        out.push_str(&tag_buf);
    }
    std::borrow::Cow::Owned(out)
}

fn normalize_for_search_impl(s: &str, strip_html: bool) -> String {
    let cleaned = if strip_html {
        strip_html_tags(s)
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    let s = cleaned.as_ref();
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    // Upstream `resource_expr.py:79-80`: NFKD decomposition filtering `not unicodedata.combining(c)`
    // (`CanonicalCombiningClass == NotReordered`, NOT `GeneralCategory::NonspacingMark`).
    let nfkd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd();
    let ccc =
        icu_properties::CodePointMapData::<icu_properties::props::CanonicalCombiningClass>::new();
    let mut out = String::with_capacity(s.len());
    for ch in nfkd.normalize_iter(s.chars()) {
        if ccc.get(ch) != icu_properties::props::CanonicalCombiningClass::NotReordered {
            continue;
        }
        for lc in ch.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn normalize_for_search(s: &str) -> String {
    normalize_for_search_impl(s, true)
}

fn str_matches_has(s: &str, rhs: &str) -> bool {
    let ns = normalize_for_search_impl(s, true);
    let nr = normalize_for_search_impl(rhs, false);
    if nr.contains('*') {
        let pat = format!("(?im)^{}$", regex::escape(&nr).replace(r"\*", ".*"));
        Regex::new(&pat).map(|re| re.is_match(&ns)).unwrap_or(false)
    } else {
        ns.contains(&nr)
    }
}

fn value_matches_eq_opts(val: &Value, rhs: &str, allow_dt_norm: bool) -> bool {
    match val {
        Value::Null => rhs.is_empty() || rhs.eq_ignore_ascii_case("null"),
        Value::Bool(b) => {
            if *b {
                rhs.eq_ignore_ascii_case("true")
                    || rhs == "1"
                    || numeric_operand_matches(&Value::Number(1.into()), rhs)
            } else {
                rhs.eq_ignore_ascii_case("false")
                    || rhs == "0"
                    || numeric_operand_matches(&Value::Number(0.into()), rhs)
            }
        }
        Value::Number(n) => {
            let s = n.to_string();
            if s.eq_ignore_ascii_case(rhs) {
                return true;
            }
            if let (Some(a), Some(b)) = (parse_py_i128(&s), parse_py_i128(rhs)) {
                return a == b;
            }
            if let (Some(a), Some(b)) = (parse_py_u128(&s), parse_py_u128(rhs)) {
                return a == b;
            }
            if let (Some(a), Some(b)) = (parse_py_f64(&s), parse_py_f64(rhs)) {
                return a == b;
            }
            numeric_operand_matches(val, rhs)
        }
        Value::Object(map) => {
            let norm_rhs = normalize_for_search_impl(rhs, false);
            map.iter().any(|(k, v)| {
                if normalize_for_search(k) == norm_rhs {
                    return true;
                }
                match v {
                    Value::Object(_) | Value::Array(_) => {
                        let s = value_to_string(v);
                        s.eq_ignore_ascii_case(rhs) || normalize_for_search(&s) == norm_rhs
                    }
                    _ => value_matches_eq_opts(v, rhs, allow_dt_norm),
                }
            })
        }
        Value::Array(arr) => arr
            .iter()
            .any(|item| value_matches_eq_opts(item, rhs, allow_dt_norm)),
        Value::String(s) => {
            let norm_rhs = normalize_for_search_impl(rhs, false);
            if s == rhs || normalize_for_search(s) == norm_rhs {
                return true;
            }
            // Upstream `resource_expr.py`: `=` on multiline strings uses `re.MULTILINE` (`^rhs$`),
            // matching any individual line as well as the full string.
            if s.contains('\n')
                && s.split('\n')
                    .any(|line| line == rhs || normalize_for_search(line) == norm_rhs)
            {
                return true;
            }
            if numeric_operand_matches(val, rhs) {
                return true;
            }
            if allow_dt_norm
                && let (Some(dt_a), Some(dt_b)) = (
                    parse_filter_resource_datetime(s),
                    parse_filter_datetime(rhs),
                )
            {
                return dt_a == dt_b;
            }
            false
        }
    }
}

/// Returns true iff `lhs` has an empty dotted segment outside quotes/parens/brackets
/// (e.g. `.name`, `properties.`, `a..b`), matching upstream `resource_lex.py:Key`.
fn has_empty_dotted_key_segment(lhs: &str) -> bool {
    let t = lhs.trim();
    if t.is_empty() {
        return true;
    }
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut prev_was_dot = false;
    let mut first = true;
    let mut last_was_dot = false;
    for ch in t.chars() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            first = false;
            prev_was_dot = false;
            last_was_dot = false;
            continue;
        }
        if escaped {
            escaped = false;
            first = false;
            prev_was_dot = false;
            last_was_dot = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' | '\'' => {
                in_quote = Some(ch);
                first = false;
                prev_was_dot = false;
                last_was_dot = false;
            }
            '(' | '[' => {
                depth += 1;
                first = false;
                prev_was_dot = false;
                last_was_dot = false;
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                first = false;
                prev_was_dot = false;
                last_was_dot = false;
            }
            '.' if depth == 0 => {
                if first || prev_was_dot {
                    return true;
                }
                prev_was_dot = true;
                last_was_dot = true;
            }
            _ => {
                first = false;
                prev_was_dot = false;
                last_was_dot = false;
            }
        }
    }
    last_was_dot
}

/// Upstream `resource_expr.py:520`: only coerce a RESOURCE string to datetime when it includes
/// an explicit time component with uppercase `T` or space (`YYYY-MM-DD[ T]HH:MM:SS...`),
/// NOT lowercase `t` or date-only strings.
fn parse_filter_resource_datetime(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let s = raw.trim();
    let b = s.as_bytes();
    if b.len() < 19
        || !b[0..4].iter().all(u8::is_ascii_digit)
        || b[4] != b'-'
        || !b[5..7].iter().all(u8::is_ascii_digit)
        || b[7] != b'-'
        || !b[8..10].iter().all(u8::is_ascii_digit)
        || !matches!(b[10], b'T' | b' ')
        || !b[11..13].iter().all(u8::is_ascii_digit)
        || b[13] != b':'
        || !b[14..16].iter().all(u8::is_ascii_digit)
        || b[16] != b':'
        || !b[17..19].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    parse_filter_datetime(s)
}

/// Parse an absolute or relative (`-P1D`, `+P1H`, `YYYY-MM-DD`, `YYYY/MM/DD`, `YYYY-MM`,
/// `YYYY`, RFC3339, space-separated, colonless offset) datetime expression matching upstream
/// `times.ParseDateTime` for `--filter` comparisons and `duration()`.
pub(crate) fn parse_filter_datetime(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::{Datelike, TimeZone};
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&chrono::Utc));
    }
    // Relative ISO-8601 duration (`-P1D`, `+P2H`, `-PT30M`, `P1W`)
    let (dur_sign, dur_rest) = if let Some(r) = s.strip_prefix('-') {
        (-1.0f64, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1.0f64, r)
    } else {
        (1.0f64, s)
    };
    if let Some(after_p) = dur_rest
        .strip_prefix('P')
        .or_else(|| dur_rest.strip_prefix('p'))
        && !after_p.is_empty()
    {
        let up = after_p.to_ascii_uppercase();
        let mut rem = up.as_str();
        let mut in_time = false;
        let mut secs = 0.0f64;
        let mut saw = false;
        let mut valid = true;
        while !rem.is_empty() {
            if !in_time && let Some(at) = rem.strip_prefix('T') {
                in_time = true;
                rem = at;
                continue;
            }
            let num_end = rem
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rem.len());
            if num_end == 0 || num_end == rem.len() {
                valid = false;
                break;
            }
            let Ok(num) = rem[..num_end].parse::<f64>() else {
                valid = false;
                break;
            };
            rem = &rem[num_end..];
            let Some(ch) = rem.chars().next() else {
                valid = false;
                break;
            };
            let mult = match ch {
                'Y' => 365.2422 * 86_400.0,
                'W' => 7.0 * 86_400.0,
                'D' => 86_400.0,
                'H' => {
                    in_time = true;
                    3600.0
                }
                'M' if in_time => 60.0,
                'M' => 30.43685 * 86_400.0,
                'S' => {
                    in_time = true;
                    1.0
                }
                _ => {
                    valid = false;
                    break;
                }
            };
            secs += num * mult;
            rem = &rem[1..];
            saw = true;
        }
        if valid && saw && secs.is_finite() {
            let ms = (dur_sign * secs * 1000.0).round() as i64;
            return Some(chrono::Utc::now() + chrono::Duration::milliseconds(ms));
        }
    }
    let to_local_utc = |ndt: chrono::NaiveDateTime| -> Option<chrono::DateTime<chrono::Utc>> {
        chrono::Local
            .from_local_datetime(&ndt)
            .earliest()
            .map(|l| l.with_timezone(&chrono::Utc))
            .or_else(|| Some(ndt.and_utc()))
    };
    // Normalize slash date separators (`YYYY/MM/DD...` -> `YYYY-MM-DD...`, `YYYY/MM` -> `YYYY-MM`)
    let norm_owned: String;
    let ns: &str = if s.len() >= 10
        && s.as_bytes()[4] == b'/'
        && s.as_bytes()[7] == b'/'
        && s.as_bytes()[0..4].iter().all(u8::is_ascii_digit)
    {
        let mut b = s.as_bytes().to_vec();
        b[4] = b'-';
        b[7] = b'-';
        norm_owned = String::from_utf8_lossy(&b).into_owned();
        &norm_owned
    } else if s.len() == 7
        && s.as_bytes()[4] == b'/'
        && s.as_bytes()[0..4].iter().all(u8::is_ascii_digit)
    {
        norm_owned = format!("{}-{}", &s[0..4], &s[5..7]);
        &norm_owned
    } else {
        s
    };
    // Space-separated or T-separated datetimes (with or without colonless tz offset) & `YYYY-MM-DD`
    if ns.len() >= 10 && ns.as_bytes()[4] == b'-' && ns.as_bytes()[7] == b'-' {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ns) {
            return Some(dt.with_timezone(&chrono::Utc));
        }
        for fmt in [
            "%Y-%m-%dT%H:%M:%S%.f%#z",
            "%Y-%m-%dT%H:%M:%S%#z",
            "%Y-%m-%dT%H:%M%#z",
            "%Y-%m-%d %H:%M:%S%.f%#z",
            "%Y-%m-%d %H:%M:%S%#z",
            "%Y-%m-%d %H:%M%#z",
        ] {
            if let Ok(dt) = chrono::DateTime::parse_from_str(ns, fmt) {
                return Some(dt.with_timezone(&chrono::Utc));
            }
        }
        for fmt in [
            "%Y-%m-%dT%H:%M:%S%.f",
            "%Y-%m-%d %H:%M:%S%.f",
            "%Y-%m-%dT%H:%M:%S",
            "%Y-%m-%d %H:%M:%S",
            "%Y-%m-%dT%H:%M",
            "%Y-%m-%d %H:%M",
        ] {
            if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(ns, fmt) {
                return to_local_utc(ndt);
            }
        }
        if let Ok(nd) = chrono::NaiveDate::parse_from_str(ns, "%Y-%m-%d")
            && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
        {
            return to_local_utc(ndt);
        }
    }
    // Partial `YYYY-MM` or `YYYY` (matching `times.ParseDateTime` default month/day from today)
    if ns.len() == 7
        && ns.as_bytes()[4] == b'-'
        && ns.as_bytes()[0..4].iter().all(u8::is_ascii_digit)
        && ns.as_bytes()[5..7].iter().all(u8::is_ascii_digit)
        && let (Ok(yr), Ok(mo)) = (ns[0..4].parse::<i32>(), ns[5..7].parse::<u32>())
        && (1..=12).contains(&mo)
    {
        let today = chrono::Local::now().date_naive();
        let mut day = today.day();
        while day > 1 && chrono::NaiveDate::from_ymd_opt(yr, mo, day).is_none() {
            day -= 1;
        }
        if let Some(nd) = chrono::NaiveDate::from_ymd_opt(yr, mo, day)
            && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
        {
            return to_local_utc(ndt);
        }
    }
    if ns.len() == 4
        && ns.as_bytes().iter().all(u8::is_ascii_digit)
        && let Ok(yr) = ns.parse::<i32>()
    {
        let today = chrono::Local::now().date_naive();
        let mo = today.month();
        let mut day = today.day();
        while day > 1 && chrono::NaiveDate::from_ymd_opt(yr, mo, day).is_none() {
            day -= 1;
        }
        if let Some(nd) = chrono::NaiveDate::from_ymd_opt(yr, mo, day)
            && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
        {
            return to_local_utc(ndt);
        }
    }
    None
}

fn compare_ord(val: &Value, rhs: &str, op: &str) -> bool {
    compare_ord_opts(val, rhs, op, true)
}

fn compare_ord_opts(val: &Value, rhs: &str, op: &str, allow_dt_norm: bool) -> bool {
    let parse_bool_i128 = |s: &str| -> Option<i128> {
        if s.eq_ignore_ascii_case("true") {
            Some(1)
        } else if s.eq_ignore_ascii_case("false") {
            Some(0)
        } else {
            None
        }
    };
    let eval_op = |ord: std::cmp::Ordering| match op {
        "<" => ord == std::cmp::Ordering::Less,
        "<=" => ord != std::cmp::Ordering::Greater,
        ">" => ord == std::cmp::Ordering::Greater,
        ">=" => ord != std::cmp::Ordering::Less,
        _ => false,
    };
    let ord = match val {
        Value::Bool(b) => {
            let a: i128 = if *b { 1 } else { 0 };
            if let Some(bv) = parse_bool_i128(rhs) {
                if eval_op(a.cmp(&bv)) {
                    return true;
                }
                return eval_op(value_to_string(val).as_str().cmp(rhs));
            } else if let Ok(bv) = rhs.parse::<i128>() {
                a.cmp(&bv)
            } else if let Ok(bf) = rhs.parse::<f64>() {
                match (a as f64).partial_cmp(&bf) {
                    Some(o) => o,
                    None => return false,
                }
            } else {
                value_to_string(val).as_str().cmp(rhs)
            }
        }
        Value::Object(_) | Value::Array(_) => return false,
        _ => {
            let s = value_to_string(val);
            if let (Some(a), Some(bv)) = (parse_py_i128(&s), parse_bool_i128(rhs)) {
                if eval_op(a.cmp(&bv)) {
                    return true;
                }
                return eval_op(s.as_str().cmp(rhs));
            } else if let (Some(af), Some(bv)) = (parse_py_f64(&s), parse_bool_i128(rhs))
                && af.is_finite()
            {
                if let Some(o) = af.partial_cmp(&(bv as f64))
                    && eval_op(o)
                {
                    return true;
                }
                return eval_op(s.as_str().cmp(rhs));
            } else if let (Some(a), Some(b)) = (parse_py_i128(&s), parse_py_i128(rhs)) {
                a.cmp(&b)
            } else if let (Some(a), Some(b)) = (parse_py_u128(&s), parse_py_u128(rhs)) {
                a.cmp(&b)
            } else if let (Some(a), Some(b)) = (parse_py_f64(&s), parse_py_f64(rhs)) {
                match a.partial_cmp(&b) {
                    Some(o) => o,
                    None => return false,
                }
            } else if allow_dt_norm
                && let (Some(dt_a), Some(dt_b)) = (
                    parse_filter_resource_datetime(&s),
                    parse_filter_datetime(rhs),
                )
            {
                dt_a.cmp(&dt_b)
            } else {
                s.as_str().cmp(rhs)
            }
        }
    };
    eval_op(ord)
}

pub fn value_to_string(v: &Value) -> String {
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
            .map(value_to_string)
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => v.to_string(),
    }
}

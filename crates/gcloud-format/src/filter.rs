use regex::Regex;
use serde_json::Value;

/// Validate a gcloud `--filter` expression for syntax errors:
/// unbalanced parens/quotes, unparenthesized AND+OR mixing, malformed `==` operators,
/// list operands on `!=`, and invalid regex patterns on `~`/`!~`.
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
        match c {
            '"' | '\'' => in_quote = Some(c),
            '(' => depth += 1,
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
    for i in 0..raw_tokens.len() {
        if let Token::Word(w) = &raw_tokens[i] {
            if w == "==" || contains_unquoted(w, "==") {
                return Err(format!("Malformed operator in filter [{trimmed}]."));
            }
            let is_neq_list = (w.ends_with("!=")
                && i + 1 < raw_tokens.len()
                && raw_tokens[i + 1] == Token::LParen)
                || (w == "!=" && i + 1 < raw_tokens.len() && raw_tokens[i + 1] == Token::LParen);
            if is_neq_list {
                return Err(format!("Term operand expected in filter [{trimmed}]."));
            }
        }
    }

    let tokens = merge_spaced_operators(raw_tokens);
    // Validate syntax structure: no empty `()`, no leading/trailing/consecutive binary ops, no dangling NOT
    let mut prev_was_term = false;
    let mut scope_has_and: Vec<bool> = vec![false];
    let mut scope_has_or: Vec<bool> = vec![false];
    for (idx, tok) in tokens.iter().enumerate() {
        match tok {
            Token::LParen => {
                if prev_was_term {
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
                }
                scope_has_and.push(false);
                scope_has_or.push(false);
                prev_was_term = false;
            }
            Token::RParen => {
                let is_empty_parens = idx > 0 && tokens[idx - 1] == Token::LParen;
                if !prev_was_term && !is_empty_parens {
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
                if prev_was_term {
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
                }
                prev_was_term = false;
            }
            Token::Word(w) => {
                if prev_was_term {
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
                }
                if let Some((pos, op)) = find_operator_outside_quotes(w)
                    && matches!(op, "~" | "!~")
                {
                    let pat = unquote(&w[pos + op.len()..]);
                    if let Err(e) = Regex::new(pat) {
                        return Err(format!("Filter expression RE pattern [{pat}]: {e}"));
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

fn contains_unquoted(s: &str, needle: &str) -> bool {
    let bytes = s.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut i = 0;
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
        if s[i..].starts_with(needle) {
            return true;
        }
        i += 1;
    }
    false
}

fn find_operator_outside_quotes(term: &str) -> Option<(usize, &'static str)> {
    const OPS: &[&str] = &["!=", "!~", "<=", ">=", "=", "~", ":", "<", ">"];
    let bytes = term.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut i = 0;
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
        let rest = &term[i..];
        if let Some(&op) = OPS.iter().find(|&&op| rest.starts_with(op)) {
            return Some((i, op));
        }
        i += 1;
    }
    None
}

/// Evaluate a gcloud `--filter` expression against a JSON resource.
pub fn matches_filter(resource: &Value, expr: &str) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return true;
    }
    let tokens = merge_spaced_operators(tokenize(trimmed));
    let mut pos = 0;
    eval_or(resource, &tokens, &mut pos)
}

/// Merge spaced binary comparison tokens such as `name = default` or `count >= 5`,
/// AND expand gcloud IN-list syntax `key=(v1, v2)` into `(key=v1 OR key=v2)`.
fn merge_spaced_operators(tokens: Vec<Token>) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        // Expand `key=(v1, v2)` or `key = (v1, v2)` or `key:(v1, v2)` into `(key=v1 OR key=v2)`.
        // Only `=` and `:` allow list operands (`!=` is NOT expanded into a tautology!).
        let in_list = if i + 1 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && tokens[i + 1] == Token::LParen
            && ((lhs.ends_with('=')
                && !lhs.ends_with("!=")
                && !lhs.ends_with("<=")
                && !lhs.ends_with(">="))
                || lhs.ends_with(':'))
        {
            Some((lhs.clone(), i + 2))
        } else if i + 2 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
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
            let mut vals = Vec::new();
            let mut valid = false;
            while j < tokens.len() {
                if tokens[j] == Token::RParen {
                    valid = !vals.is_empty();
                    j += 1;
                    break;
                }
                if let Token::Word(w) = &tokens[j] {
                    for part in crate::projection::split_top_level(w, ',') {
                        let p = part.trim();
                        if !p.is_empty() {
                            vals.push(p.to_string());
                        }
                    }
                    j += 1;
                } else {
                    break;
                }
            }
            if valid {
                out.push(Token::LParen);
                for (vi, v) in vals.into_iter().enumerate() {
                    if vi > 0 {
                        out.push(Token::Or);
                    }
                    out.push(Token::Word(format!("{prefix}{v}")));
                }
                out.push(Token::RParen);
                i = j;
                continue;
            }
        }
        if i + 2 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && let Token::Word(op) = &tokens[i + 1]
            && matches!(
                op.as_str(),
                "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">="
            )
            && let Token::Word(rhs) = &tokens[i + 2]
        {
            out.push(Token::Word(format!("{lhs}{op}{rhs}")));
            i += 3;
            continue;
        }
        // Also handle `name= default` (operator attached to lhs)
        if i + 1 < tokens.len()
            && let Token::Word(lhs) = &tokens[i]
            && ["!=", "!~", "<=", ">=", "=", "~", ":", "<", ">"]
                .iter()
                .any(|op| lhs.ends_with(op))
            && let Token::Word(rhs) = &tokens[i + 1]
        {
            out.push(Token::Word(format!("{lhs}{rhs}")));
            i += 2;
            continue;
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Word(String),
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut paren_is_in_list: Vec<bool> = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '(' {
            let is_in_list_paren = matches!(
                out.last(),
                Some(Token::Word(w))
                    if matches!(w.as_str(), "=" | ":")
                        || (w.ends_with('=')
                            && !w.ends_with("!=")
                            && !w.ends_with("<=")
                            && !w.ends_with(">="))
                        || w.ends_with(':')
            );
            paren_is_in_list.push(is_in_list_paren);
            out.push(Token::LParen);
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            paren_is_in_list.pop();
            out.push(Token::RParen);
            i += 1;
            continue;
        }
        // Leading `-` is a logical NOT except right after a comparison operator or inside an IN-list `key=(...)`.
        // Inside grouping parentheses like `(-status=TERMINATED)`, `-` MUST remain logical NOT!
        let in_value_list = paren_is_in_list.last().copied().unwrap_or(false);
        let prev_is_value_context = in_value_list
            || matches!(
                out.last(),
                Some(Token::Word(w))
                    if matches!(w.as_str(), "=" | "!=" | ":" | "~" | "!~" | "<" | "<=" | ">" | ">=")
                        || w.ends_with(',')
                        || ["!=", "!~", "<=", ">=", "=", "~", ":", "<", ">"]
                            .iter()
                            .any(|op| w.ends_with(op))
            );
        if chars[i] == '-'
            && !prev_is_value_context
            && (i + 1 < chars.len() && !chars[i + 1].is_whitespace())
            && !chars[i + 1].is_ascii_digit()
        {
            out.push(Token::Not);
            i += 1;
            continue;
        }
        let mut word = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '(' && chars[i] != ')' {
            if chars[i] == '"' || chars[i] == '\'' {
                let q = chars[i];
                word.push(q);
                i += 1;
                while i < chars.len() && chars[i] != q {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        let next_c = chars[i + 1];
                        if next_c == q || next_c == '\\' {
                            i += 1;
                            word.push(chars[i]);
                            i += 1;
                        } else {
                            // Preserve regex escapes like `\d`, `\w`, `\.` inside quoted strings!
                            word.push('\\');
                            word.push(next_c);
                            i += 2;
                        }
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
        match word.as_str() {
            "AND" => out.push(Token::And),
            "OR" => out.push(Token::Or),
            "NOT" => out.push(Token::Not),
            _ => out.push(Token::Word(word)),
        }
    }
    out
}

fn eval_or(res: &Value, tokens: &[Token], pos: &mut usize) -> bool {
    let mut left = eval_and(res, tokens, pos);
    while *pos < tokens.len() && tokens[*pos] == Token::Or {
        *pos += 1;
        let right = eval_and(res, tokens, pos);
        left = left || right;
    }
    left
}

fn eval_and(res: &Value, tokens: &[Token], pos: &mut usize) -> bool {
    let mut left = eval_not(res, tokens, pos);
    while *pos < tokens.len() {
        if tokens[*pos] == Token::And {
            *pos += 1;
            let right = eval_not(res, tokens, pos);
            left = left && right;
        } else if matches!(tokens[*pos], Token::Word(_) | Token::LParen | Token::Not) {
            // Implicit AND between adjacent terms in gcloud filter syntax
            let right = eval_not(res, tokens, pos);
            left = left && right;
        } else {
            break;
        }
    }
    left
}

fn eval_not(res: &Value, tokens: &[Token], pos: &mut usize) -> bool {
    if *pos < tokens.len() && tokens[*pos] == Token::Not {
        *pos += 1;
        return !eval_not(res, tokens, pos);
    }
    eval_atom(res, tokens, pos)
}

fn eval_atom(res: &Value, tokens: &[Token], pos: &mut usize) -> bool {
    if *pos >= tokens.len() {
        return true;
    }
    match &tokens[*pos] {
        Token::LParen => {
            *pos += 1;
            if *pos < tokens.len() && tokens[*pos] == Token::RParen {
                *pos += 1;
                return true;
            }
            let v = eval_or(res, tokens, pos);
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

fn eval_term(res: &Value, term: &str) -> bool {
    // Find the earliest comparison operator outside quotes so `foo:a=b` splits on `:` not `=`
    let ops = ["!=", "!~", "<=", ">=", "=", "~", ":", "<", ">"];
    let bytes = term.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut best: Option<(usize, &str)> = None;
    let mut i = 0;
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
        let rest = &term[i..];
        if let Some(&op) = ops.iter().find(|&&op| rest.starts_with(op)) {
            best = Some((i, op));
            break;
        }
        i += 1;
    }
    if let Some((pos, op)) = best {
        let lhs = term[..pos].trim();
        let rhs = &term[pos + op.len()..];
        return eval_comparison(res, lhs, op, unquote(rhs));
    }
    // Global substring search on whole serialized resource
    let needle = unquote(term).to_ascii_lowercase();
    res.to_string().to_ascii_lowercase().contains(&needle)
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn eval_comparison(res: &Value, path: &str, op: &str, rhs: &str) -> bool {
    let values = crate::projection::lookup_values(res, path);
    if values.is_empty() {
        return matches!(op, "!=" | "!~");
    }

    match op {
        "=" => values.iter().any(|v| value_matches_eq(v, rhs)),
        "!=" => !values.iter().any(|v| value_matches_eq(v, rhs)),
        ":" => {
            if rhs == "*" {
                values
                    .iter()
                    .any(|v| !v.is_null() && !value_to_string(v).is_empty())
            } else if rhs.contains('*') {
                // Support gcloud HAS wildcards like `name:def*`, `name:*fault`, `name:d*t`
                let pat = format!("(?i)^{}$", regex::escape(rhs).replace(r"\*", ".*"));
                Regex::new(&pat)
                    .map(|re| values.iter().any(|v| re.is_match(&value_to_string(v))))
                    .unwrap_or(false)
            } else {
                let needle = rhs.to_ascii_lowercase();
                values
                    .iter()
                    .any(|v| value_to_string(v).to_ascii_lowercase().contains(&needle))
            }
        }
        "~" => Regex::new(rhs)
            .map(|re| values.iter().any(|v| re.is_match(&value_to_string(v))))
            .unwrap_or(false),
        "!~" => Regex::new(rhs)
            .map(|re| !values.iter().any(|v| re.is_match(&value_to_string(v))))
            .unwrap_or(true),
        "<" | "<=" | ">" | ">=" => values.iter().any(|v| compare_ord(v, rhs, op)),
        _ => false,
    }
}

fn value_matches_eq(val: &Value, rhs: &str) -> bool {
    let s = value_to_string(val);
    s.eq_ignore_ascii_case(rhs)
}

fn compare_ord(val: &Value, rhs: &str, op: &str) -> bool {
    let s = value_to_string(val);
    let ord = if let (Ok(a), Ok(b)) = (s.parse::<f64>(), rhs.parse::<f64>())
        && a.is_finite()
        && b.is_finite()
    {
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    } else {
        s.as_str().cmp(rhs)
    };
    match op {
        "<" => ord == std::cmp::Ordering::Less,
        "<=" => ord != std::cmp::Ordering::Greater,
        ">" => ord == std::cmp::Ordering::Greater,
        ">=" => ord != std::cmp::Ordering::Less,
        _ => false,
    }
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

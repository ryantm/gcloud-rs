use regex::Regex;
use serde_json::Value;

/// Evaluate a gcloud `--filter` expression against a JSON resource.
pub fn matches_filter(resource: &Value, expr: &str) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return true;
    }
    let tokens = tokenize(trimmed);
    let mut pos = 0;
    eval_or(resource, &tokens, &mut pos)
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
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '(' {
            out.push(Token::LParen);
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            out.push(Token::RParen);
            i += 1;
            continue;
        }
        if chars[i] == '-' && (i + 1 < chars.len() && !chars[i + 1].is_whitespace()) {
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
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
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
    // Check two-char operators first
    for op in ["!=", "!~", "<=", ">="] {
        if let Some((lhs, rhs)) = term.split_once(op) {
            return eval_comparison(res, lhs, op, unquote(rhs));
        }
    }
    for op in ["=", "~", ":", "<", ">"] {
        if let Some((lhs, rhs)) = term.split_once(op) {
            return eval_comparison(res, lhs, op, unquote(rhs));
        }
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
    if rhs.contains('*') {
        let pat = format!("^{}$", regex::escape(rhs).replace(r"\*", ".*"));
        return Regex::new(&pat).map(|re| re.is_match(&s)).unwrap_or(false);
    }
    s.eq_ignore_ascii_case(rhs)
}

fn compare_ord(val: &Value, rhs: &str, op: &str) -> bool {
    let s = value_to_string(val);
    let ord = if let (Ok(a), Ok(b)) = (s.parse::<f64>(), rhs.parse::<f64>()) {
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

//! Minimal std-only YAML for configuration (LANGUAGE §5.15 config sources):
//! parse a **documented block-YAML subset** into the runtime `Value` model
//! (mappings -> Dict, sequences -> List), mirroring `json.rs`. This is NOT a
//! full YAML 1.2 implementation — it is the config-shaped subset, and it errors
//! *loudly* on anything outside it (never a silent partial parse, §5.9 ethos).
//!
//! Supported:
//! - block mappings `key: value`, nested by indentation (spaces only)
//! - block sequences `- item` (scalars, flow collections, or nested mappings)
//! - flow collections `[a, b]` and `{k: v}` (JSON-compatible, plain scalars ok)
//! - scalars with type inference: int, float, bool (`true`/`false`), null
//!   (`null`/`~`/empty), single/double-quoted strings, and plain strings
//! - block scalars `|` (literal) and `>` (folded), with `-`/`+` chomping
//! - `#` comments (line and inline) and a single leading `---` document marker
//!
//! Unsupported — parse fails with a clear message and the line number:
//! - anchors `&`, aliases `*`, explicit tags `!`, merge keys `<<`
//! - multiple documents, `?` complex keys, tab characters in indentation
//!
//! The value model is identical to `json::parse`, so `source yaml`/`source json`
//! feed the same config overlay and `decode`/typed access behave the same.

use std::collections::BTreeMap;

use crate::value::Value;

/// Nesting ceiling shared by block and flow structure (parity with the JSON
/// decoder's depth limit): recursion is bounded, so adversarial documents
/// (`[[[[…` or ever-deeper indentation) error loudly instead of exhausting
/// the stack.
const MAX_NESTING_DEPTH: usize = 128;

fn check_depth(depth: usize, no: usize) -> Result<(), String> {
    if depth > MAX_NESTING_DEPTH {
        return Err(format!(
            "yaml: nesting exceeds the {MAX_NESTING_DEPTH}-level limit (line {no})"
        ));
    }
    Ok(())
}

/// Parse a YAML document (config subset) into a runtime `Value`.
pub fn parse(src: &str) -> Result<Value, String> {
    let lines = preprocess(src)?;
    if lines.is_empty() {
        return Ok(Value::None);
    }
    let base = lines[0].indent;
    let (v, next) = parse_block(&lines, 0, base, 0)?;
    if next != lines.len() {
        return Err(format!(
            "yaml: unexpected indentation at line {}",
            lines[next].no
        ));
    }
    Ok(v)
}

#[derive(Clone)]
struct Line {
    /// Count of leading spaces (indentation depth).
    indent: usize,
    /// Line content with indentation and any trailing comment removed.
    content: String,
    /// 1-based source line number (for diagnostics).
    no: usize,
}

/// Split into significant lines: drop blanks/comment-only lines, strip inline
/// comments, reject tabs-in-indent, and honour a single leading `---`.
fn preprocess(src: &str) -> Result<Vec<Line>, String> {
    let mut out: Vec<Line> = Vec::new();
    let mut doc_started = false;
    for (idx, raw) in src.lines().enumerate() {
        let no = idx + 1;
        let mut indent = 0usize;
        for c in raw.chars() {
            match c {
                ' ' => indent += 1,
                '\t' => {
                    return Err(format!(
                        "yaml: tab in indentation not allowed (line {no}); use spaces"
                    ))
                }
                _ => break,
            }
        }
        let body: String = raw.chars().skip(indent).collect();
        let content = strip_comment(&body).trim_end().to_string();
        if content.is_empty() {
            continue;
        }
        if content == "---" {
            if doc_started {
                return Err(format!(
                    "yaml: multiple documents not supported (line {no})"
                ));
            }
            doc_started = true;
            continue;
        }
        if content == "..." {
            break;
        }
        out.push(Line {
            indent,
            content,
            no,
        });
    }
    Ok(out)
}

/// Remove a `#` comment: a `#` starts a comment only at the start of the content
/// or when preceded by whitespace, and never inside a quoted scalar.
fn strip_comment(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_double {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '"' {
                in_double = false;
            }
        } else if in_single {
            if c == '\'' {
                in_single = false;
            }
        } else if c == '"' {
            in_double = true;
        } else if c == '\'' {
            in_single = true;
        } else if c == '#' && (i == 0 || chars[i - 1].is_whitespace()) {
            return chars[..i].iter().collect();
        }
        i += 1;
    }
    s.to_string()
}

fn is_seq_item(content: &str) -> bool {
    content == "-" || content.starts_with("- ")
}

/// Parse one block (mapping or sequence) whose sibling lines sit at `indent`,
/// starting at `lines[i]`. Returns the value and the index just past the
/// block. `depth` counts structural nesting toward [`MAX_NESTING_DEPTH`].
fn parse_block(
    lines: &[Line],
    i: usize,
    indent: usize,
    depth: usize,
) -> Result<(Value, usize), String> {
    if i >= lines.len() {
        return Ok((Value::None, i));
    }
    check_depth(depth, lines[i].no)?;
    let content = &lines[i].content;
    if is_seq_item(content) {
        parse_sequence(lines, i, indent, depth)
    } else if content.starts_with('[') || content.starts_with('{') || colon_pos(content).is_none() {
        // A flow collection (`[...]`/`{...}`) or a bare scalar standing as the whole
        // value — e.g. a JSON document, or a scalar child on its own line.
        Ok((scalar_or_flow(content, lines[i].no, depth)?, i + 1))
    } else {
        parse_mapping(lines, i, indent, depth)
    }
}

fn parse_mapping(
    lines: &[Line],
    mut i: usize,
    indent: usize,
    depth: usize,
) -> Result<(Value, usize), String> {
    let mut map: BTreeMap<String, Value> = BTreeMap::new();
    while i < lines.len() && lines[i].indent == indent && !is_seq_item(&lines[i].content) {
        let no = lines[i].no;
        let (key, rest) = split_key(&lines[i].content, no)?;
        i += 1;
        let val = if rest.is_empty() {
            // Nested block on the following, more-indented lines, or null.
            if i < lines.len() && lines[i].indent > indent {
                let child = lines[i].indent;
                let (v, ni) = parse_block(lines, i, child, depth + 1)?;
                i = ni;
                v
            } else {
                Value::None
            }
        } else if rest.starts_with('|') || rest.starts_with('>') {
            let (v, ni) = block_scalar(lines, i, indent, &rest)?;
            i = ni;
            v
        } else {
            scalar_or_flow(&rest, no, depth + 1)?
        };
        if map.contains_key(&key) {
            return Err(format!("yaml: duplicate mapping key {key:?} at line {no}"));
        }
        map.insert(key, val);
    }
    let value = Value::try_dict(map).map_err(|error| format!("yaml: {error}"))?;
    Ok((value, i))
}

fn parse_sequence(
    lines: &[Line],
    mut i: usize,
    indent: usize,
    depth: usize,
) -> Result<(Value, usize), String> {
    let mut items: Vec<Value> = Vec::new();
    while i < lines.len() && lines[i].indent == indent && is_seq_item(&lines[i].content) {
        let no = lines[i].no;
        let after: String = lines[i].content.chars().skip(1).collect(); // drop '-'
        let trimmed = after.trim_start();
        let lead = after.chars().count() - trimmed.chars().count();
        let item_indent = indent + 1 + lead;
        let rest = trimmed.to_string();
        // The item owns the dash line plus every following deeper line.
        let mut j = i + 1;
        while j < lines.len() && lines[j].indent > indent {
            j += 1;
        }
        let has_children = j > i + 1;
        let val = if rest.is_empty() {
            if has_children {
                let (v, _) = parse_block(lines, i + 1, lines[i + 1].indent, depth + 1)?;
                v
            } else {
                Value::None
            }
        } else if is_mapping_head(&rest) || has_children {
            // A mapping (or nested block) introduced on the dash line: reparse
            // the dash's content at its virtual indent plus the deeper lines.
            let mut sub: Vec<Line> = Vec::with_capacity(1 + (j - i - 1));
            sub.push(Line {
                indent: item_indent,
                content: rest.clone(),
                no,
            });
            sub.extend_from_slice(&lines[i + 1..j]);
            let (v, _) = parse_block(&sub, 0, item_indent, depth + 1)?;
            v
        } else {
            scalar_or_flow(&rest, no, depth + 1)?
        };
        items.push(val);
        i = j;
    }
    Ok((Value::list(items), i))
}

/// Split `key: rest` at the first top-level `:` followed by space or end.
fn split_key(content: &str, no: usize) -> Result<(String, String), String> {
    match colon_pos(content) {
        Some(p) => {
            let key = content[..p].trim();
            // Unquoted keys carrying unsupported YAML constructs (anchors,
            // aliases, tags, merge keys) reject as loudly as values do; a
            // quoted key stays an ordinary string.
            if !key.starts_with('"') && !key.starts_with('\'') {
                reject_unsupported(key, no)?;
            }
            let rest = content[p + 1..].trim();
            Ok((unquote_key(key), rest.to_string()))
        }
        None => Err(format!(
            "yaml: expected 'key: value' mapping entry at line {no}: {content:?}"
        )),
    }
}

/// True when a sequence item's inline content begins a mapping (`key: ...`).
fn is_mapping_head(s: &str) -> bool {
    colon_pos(s).is_some()
}

/// Byte position of the first `:` that is a mapping separator (followed by a
/// space or end-of-string) and outside quotes / flow collections.
fn colon_pos(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_double {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '"' {
                in_double = false;
            }
        } else if in_single {
            if c == '\'' {
                in_single = false;
            }
        } else {
            match c {
                '"' => in_double = true,
                '\'' => in_single = true,
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                ':' if depth == 0 => {
                    let next = bytes.get(i + 1).copied();
                    if next.is_none() || next == Some(b' ') {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn unquote_key(k: &str) -> String {
    if (k.starts_with('"') && k.ends_with('"') && k.len() >= 2)
        || (k.starts_with('\'') && k.ends_with('\'') && k.len() >= 2)
    {
        return match scalar(k) {
            Value::Str(s) => s.to_string(),
            _ => k.to_string(),
        };
    }
    k.to_string()
}

/// A block scalar (`|` literal / `>` folded) with optional `-`/`+` chomping.
fn block_scalar(
    lines: &[Line],
    i: usize,
    parent_indent: usize,
    header: &str,
) -> Result<(Value, usize), String> {
    let folded = header.starts_with('>');
    let chomp = if header.contains('-') {
        '-'
    } else if header.contains('+') {
        '+'
    } else {
        ' '
    };
    let mut j = i;
    let mut raw: Vec<(usize, String)> = Vec::new();
    while j < lines.len() && lines[j].indent > parent_indent {
        raw.push((lines[j].indent, lines[j].content.clone()));
        j += 1;
    }
    if raw.is_empty() {
        return Ok((Value::str(String::new()), j));
    }
    let base = raw.iter().map(|(n, _)| *n).min().unwrap_or(0);
    let mut pieces: Vec<String> = raw
        .into_iter()
        .map(|(n, c)| format!("{}{}", " ".repeat(n - base), c))
        .collect();
    let mut text = if folded {
        pieces.join(" ")
    } else {
        pieces.join("\n")
    };
    pieces.clear();
    match chomp {
        '-' => text = text.trim_end_matches('\n').to_string(),
        '+' => text.push('\n'),
        _ => {}
    }
    Ok((Value::str(text), j))
}

/// A single scalar, or a flow collection (`[...]` / `{...}`).
fn scalar_or_flow(s: &str, no: usize, depth: usize) -> Result<Value, String> {
    let t = s.trim();
    if t.starts_with('[') || t.starts_with('{') {
        let mut f = Flow {
            b: t.chars().collect(),
            i: 0,
            no,
        };
        f.ws();
        let v = f.value(depth)?;
        f.ws();
        if f.i != f.b.len() {
            return Err(format!("yaml: trailing flow content at line {no}: {s:?}"));
        }
        return Ok(v);
    }
    reject_unsupported(t, no)?;
    Ok(scalar(t))
}

/// Reject the YAML features this subset does not implement (loud, never silent).
fn reject_unsupported(t: &str, no: usize) -> Result<(), String> {
    let first = t.chars().next();
    match first {
        Some('&') => Err(format!("yaml: anchors (`&`) are not supported (line {no})")),
        Some('*') => Err(format!("yaml: aliases (`*`) are not supported (line {no})")),
        Some('!') => Err(format!(
            "yaml: explicit tags (`!`) are not supported (line {no})"
        )),
        _ if t.starts_with("<<") => Err(format!(
            "yaml: merge keys (`<<`) are not supported (line {no})"
        )),
        _ => Ok(()),
    }
}

/// Infer a scalar's type: null, bool, int, float, quoted string, or plain string.
fn scalar(s: &str) -> Value {
    let t = s.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return Value::str(unescape_double(&t[1..t.len() - 1]));
    }
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        return Value::str(t[1..t.len() - 1].replace("''", "'"));
    }
    match t {
        "" | "~" | "null" | "Null" | "NULL" => return Value::None,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    if is_int(t) {
        if let Ok(value) = Value::parse_integer(t) {
            return value;
        }
        return Value::str(t.to_string());
    }
    if is_float(t) {
        if let Ok(f) = t.parse::<f64>() {
            return Value::Float(f);
        }
    }
    Value::str(t.to_string())
}

fn is_int(t: &str) -> bool {
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    !body.is_empty() && body.chars().all(|c| c.is_ascii_digit())
}

fn is_float(t: &str) -> bool {
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if body.is_empty() {
        return false;
    }
    let mut seen_dot = false;
    let mut seen_digit = false;
    let mut seen_exp = false;
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_ascii_digit() => seen_digit = true,
            '.' if !seen_dot && !seen_exp => seen_dot = true,
            'e' | 'E' if !seen_exp && seen_digit => {
                seen_exp = true;
                if matches!(chars.get(i + 1), Some('+') | Some('-')) {
                    i += 1;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    seen_digit && (seen_dot || seen_exp)
}

fn unescape_double(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '0' => out.push('\0'),
                c => out.push(c),
            }
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Flow-collection parser (`[...]`/`{...}`): JSON-compatible, but also accepts
/// unquoted plain scalars and `key: value` pairs (YAML flow style).
struct Flow {
    b: Vec<char>,
    i: usize,
    no: usize,
}

impl Flow {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<char> {
        self.b.get(self.i).copied()
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        check_depth(depth, self.no)?;
        self.ws();
        match self.peek() {
            Some('[') => self.seq(depth),
            Some('{') => self.map(depth),
            Some(_) => {
                let raw = self.raw_scalar(&[',', ']', '}']);
                scalar_or_flow(&raw, self.no, depth)
            }
            None => Err(format!("yaml: unexpected end of flow at line {}", self.no)),
        }
    }
    fn seq(&mut self, depth: usize) -> Result<Value, String> {
        self.i += 1; // '['
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Value::list(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                    self.ws();
                    if self.peek() == Some(']') {
                        self.i += 1;
                        return Ok(Value::list(items));
                    }
                }
                Some(']') => {
                    self.i += 1;
                    return Ok(Value::list(items));
                }
                other => {
                    return Err(format!(
                        "yaml: expected ',' or ']' in flow at line {}, got {other:?}",
                        self.no
                    ))
                }
            }
        }
    }
    fn map(&mut self, depth: usize) -> Result<Value, String> {
        self.i += 1; // '{'
        let mut m: BTreeMap<String, Value> = BTreeMap::new();
        self.ws();
        if self.peek() == Some('}') {
            self.i += 1;
            return Value::try_dict(m).map_err(|error| format!("yaml: {error}"));
        }
        loop {
            self.ws();
            let key_raw = self.raw_scalar(&[':']);
            self.ws();
            if self.peek() != Some(':') {
                return Err(format!(
                    "yaml: expected ':' in flow map at line {}",
                    self.no
                ));
            }
            self.i += 1; // ':'
            let val = self.value(depth + 1)?;
            let key = unquote_key(key_raw.trim());
            if m.contains_key(&key) {
                return Err(format!(
                    "yaml: duplicate mapping key {key:?} at line {}",
                    self.no
                ));
            }
            m.insert(key, val);
            self.ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                    self.ws();
                    if self.peek() == Some('}') {
                        self.i += 1;
                        return Value::try_dict(m).map_err(|error| format!("yaml: {error}"));
                    }
                }
                Some('}') => {
                    self.i += 1;
                    return Value::try_dict(m).map_err(|error| format!("yaml: {error}"));
                }
                other => {
                    return Err(format!(
                        "yaml: expected ',' or '}}' in flow map at line {}, got {other:?}",
                        self.no
                    ))
                }
            }
        }
    }
    /// Read a raw scalar token up to one of `stop` (respecting quotes/nesting).
    fn raw_scalar(&mut self, stop: &[char]) -> String {
        self.ws();
        let start = self.i;
        let mut in_single = false;
        let mut in_double = false;
        let mut depth = 0i32;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if in_double {
                if c == '\\' {
                    self.i += 2;
                    continue;
                }
                if c == '"' {
                    in_double = false;
                }
            } else if in_single {
                if c == '\'' {
                    in_single = false;
                }
            } else if c == '"' {
                in_double = true;
            } else if c == '\'' {
                in_single = true;
            } else if c == '[' || c == '{' {
                depth += 1;
            } else if c == ']' || c == '}' {
                if depth == 0 && stop.contains(&c) {
                    break;
                }
                depth -= 1;
            } else if depth == 0 && stop.contains(&c) {
                break;
            }
            self.i += 1;
        }
        let raw: String = self.b[start..self.i].iter().collect();
        raw.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(v: &Value) -> BTreeMap<String, Value> {
        match v {
            Value::Dict(d) => d
                .borrow()
                .string_entries()
                .unwrap()
                .into_iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
            _ => panic!("not a dict: {}", v.display()),
        }
    }

    #[test]
    fn scalars_infer_types() {
        let v = parse("a: 1\nb: 1.5\nc: true\nd: hello\ne: \"x: y\"\nf: null\ng: ~").unwrap();
        let m = dict(&v);
        assert!(matches!(m["a"], Value::Int(1)));
        assert!(matches!(m["b"], Value::Float(f) if (f - 1.5).abs() < 1e-9));
        assert!(matches!(m["c"], Value::Bool(true)));
        assert_eq!(m["d"].display(), "hello");
        assert_eq!(m["e"].display(), "x: y");
        assert!(matches!(m["f"], Value::None));
        assert!(matches!(m["g"], Value::None));
    }

    #[test]
    fn nested_mappings_and_comments() {
        let src = "# top comment\nmodes:\n  deep:\n    max_iters: 20   # inline\n    threshold: 0.9\n  fast:\n    max_iters: 1\n";
        let m = dict(&parse(src).unwrap());
        let modes = dict(&m["modes"]);
        let deep = dict(&modes["deep"]);
        assert!(matches!(deep["max_iters"], Value::Int(20)));
        assert!(matches!(deep["threshold"], Value::Float(_)));
        let fast = dict(&modes["fast"]);
        assert!(matches!(fast["max_iters"], Value::Int(1)));
    }

    #[test]
    fn block_and_flow_sequences() {
        let src = "block:\n  - reddit.com\n  - medium.com\nflow: [a, b, c]\n";
        let m = dict(&parse(src).unwrap());
        let block = match &m["block"] {
            Value::List(l) => l.borrow().clone(),
            _ => panic!(),
        };
        assert_eq!(block.len(), 2);
        assert_eq!(block[0].display(), "reddit.com");
        let flow = match &m["flow"] {
            Value::List(l) => l.borrow().clone(),
            _ => panic!(),
        };
        assert_eq!(flow.len(), 3);
    }

    #[test]
    fn sequence_of_mappings() {
        let src = "items:\n  - name: a\n    n: 1\n  - name: b\n    n: 2\n";
        let m = dict(&parse(src).unwrap());
        let items = match &m["items"] {
            Value::List(l) => l.borrow().clone(),
            _ => panic!(),
        };
        assert_eq!(items.len(), 2);
        let first = dict(&items[0]);
        assert_eq!(first["name"].display(), "a");
        assert!(matches!(first["n"], Value::Int(1)));
    }

    #[test]
    fn block_scalar_literal() {
        let src = "text: |\n  line one\n  line two\nafter: 1\n";
        let m = dict(&parse(src).unwrap());
        assert_eq!(m["text"].display(), "line one\nline two");
        assert!(matches!(m["after"], Value::Int(1)));
    }

    #[test]
    fn leading_document_marker_and_flow_map() {
        let src = "---\nk: {a: 1, b: two}\n";
        let m = dict(&parse(src).unwrap());
        let inner = dict(&m["k"]);
        assert!(matches!(inner["a"], Value::Int(1)));
        assert_eq!(inner["b"].display(), "two");
    }

    #[test]
    fn unsupported_features_error() {
        assert!(parse("a: &anchor 1").is_err());
        assert!(parse("a: *ref").is_err());
        assert!(parse("a: !!str 1").is_err());
        assert!(parse("a:\n\t- 1").is_err()); // tab indentation
        assert!(parse("---\nk: 1\n---\nj: 2").is_err()); // second document
    }

    #[test]
    fn json_is_valid_yaml_flow() {
        let m = dict(&parse("{\"a\": 1, \"b\": [1, 2]}").unwrap());
        assert!(matches!(m["a"], Value::Int(1)));
    }
}

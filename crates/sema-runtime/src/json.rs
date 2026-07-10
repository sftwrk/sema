//! Minimal std-only JSON: parse into runtime `Value` (objects -> Dict,
//! arrays -> List) and serialize `Value` back out for reports/journals.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::value::Value;

pub fn parse(src: &str) -> Result<Value, String> {
    let bytes: Vec<char> = src.chars().collect();
    let mut p = P { b: &bytes, i: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.b.len() {
        return Err(format!("trailing JSON content at offset {}", p.i));
    }
    Ok(v)
}

struct P<'a> {
    b: &'a [char],
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<char> {
        self.b.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> Result<(), String> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{c}' at offset {}", self.i))
        }
    }
    fn value(&mut self) -> Result<Value, String> {
        self.ws();
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') => Ok(Value::str(self.string()?)),
            Some('t') => self.lit("true", Value::Bool(true)),
            Some('f') => self.lit("false", Value::Bool(false)),
            Some('n') => self.lit("null", Value::None),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            other => Err(format!("unexpected JSON token {other:?} at {}", self.i)),
        }
    }
    fn lit(&mut self, word: &str, v: Value) -> Result<Value, String> {
        for c in word.chars() {
            self.eat(c)?;
        }
        Ok(v)
    }
    fn number(&mut self) -> Result<Value, String> {
        let start = self.i;
        if self.peek() == Some('-') {
            self.i += 1;
        }
        let mut is_float = false;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-' {
                is_float = true;
                self.i += 1;
            } else {
                break;
            }
        }
        let text: String = self.b[start..self.i].iter().collect();
        if is_float {
            text.parse::<f64>()
                .map(Value::Float)
                .map_err(|e| e.to_string())
        } else {
            text.parse::<i64>()
                .map(Value::Int)
                .map_err(|e| e.to_string())
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.eat('"')?;
        let mut out = String::new();
        loop {
            match self.peek() {
                Some('"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some('\\') => {
                    self.i += 1;
                    match self.peek() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some('u') => {
                            let hex: String = self.b[self.i + 1..(self.i + 5).min(self.b.len())]
                                .iter()
                                .collect();
                            let code = u32::from_str_radix(&hex, 16).map_err(|e| e.to_string())?;
                            out.push(char::from_u32(code).unwrap_or('?'));
                            self.i += 4;
                        }
                        Some(c) => out.push(c),
                        None => return Err("unterminated escape".into()),
                    }
                    self.i += 1;
                }
                Some(c) => {
                    out.push(c);
                    self.i += 1;
                }
                None => return Err("unterminated string".into()),
            }
        }
    }
    fn array(&mut self) -> Result<Value, String> {
        self.eat('[')?;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Value::list(items));
        }
        loop {
            items.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                }
                Some(']') => {
                    self.i += 1;
                    return Ok(Value::list(items));
                }
                other => return Err(format!("expected ',' or ']' got {other:?}")),
            }
        }
    }
    fn object(&mut self) -> Result<Value, String> {
        self.eat('{')?;
        let mut map = BTreeMap::new();
        self.ws();
        if self.peek() == Some('}') {
            self.i += 1;
            return Ok(Value::Dict(Rc::new(RefCell::new(map))));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            self.eat(':')?;
            let val = self.value()?;
            map.insert(key, val);
            self.ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                }
                Some('}') => {
                    self.i += 1;
                    return Ok(Value::Dict(Rc::new(RefCell::new(map))));
                }
                other => return Err(format!("expected ',' or '}}' got {other:?}")),
            }
        }
    }
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Serialize a runtime value as JSON. Structs become objects with their
/// fields; enums become their variant name (payload variants become objects).
pub fn to_json(v: &Value) -> String {
    match v {
        Value::None => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.is_finite() {
                format!("{f}")
            } else {
                "null".into()
            }
        }
        Value::Str(s) => format!("\"{}\"", escape(s)),
        Value::List(l) => {
            let items: Vec<String> = l.borrow().iter().map(to_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Tuple(t) => {
            let items: Vec<String> = t.iter().map(to_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Dict(d) => {
            let items: Vec<String> = d
                .borrow()
                .iter()
                .map(|(k, v)| format!("\"{}\":{}", escape(k), to_json(v)))
                .collect();
            format!("{{{}}}", items.join(","))
        }
        Value::Struct(s) => {
            let items: Vec<String> = s
                .fields
                .borrow()
                .iter()
                .map(|(k, v)| format!("\"{}\":{}", escape(k), to_json(v)))
                .collect();
            format!("{{{}}}", items.join(","))
        }
        Value::Enum(e) => {
            if e.payload.is_empty() {
                format!("\"{}\"", escape(&e.variant))
            } else {
                let items: Vec<String> = e.payload.iter().map(to_json).collect();
                format!("{{\"{}\":[{}]}}", escape(&e.variant), items.join(","))
            }
        }
        Value::Error(e) => format!(
            "{{\"error\":\"{}\",\"message\":\"{}\"}}",
            escape(&e.kind),
            escape(&e.message)
        ),
        other => format!("\"{}\"", escape(&other.display())),
    }
}

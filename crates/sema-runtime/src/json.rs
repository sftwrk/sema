//! Bounded RFC 8259 JSON parsing and deterministic runtime-value encoding.
//!
//! JSON-native values use their ordinary representation. Sema-only values use
//! exact, versioned `$sema.*` envelopes. That namespace is reserved: malformed
//! or unknown envelopes fail instead of silently becoming user dictionaries.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fmt::Write as _;
use std::rc::Rc;

use num_traits::Signed;

use crate::dict::{DictKey, DictVal};
use crate::domains::DomainVal;
use crate::value::{aggregate_identity, Value};

const CODEC_KEY: &str = "$sema.codec";
const TYPE_KEY: &str = "$sema.type";
const VALUE_KEY: &str = "$sema.value";
const RESERVED_PREFIX: &str = "$sema.";

pub const SEMA_CODEC_VERSION: i64 = 1;
pub const SEMA_TYPED_MAP_CODEC_VERSION: i64 = 2;

#[derive(Clone, Copy, Debug)]
pub struct JsonLimits {
    pub bytes: usize,
    pub depth: usize,
    /// Aggregate array elements plus object members in one document.
    pub members: usize,
    /// Maximum decoded UTF-8 bytes in any string or object key.
    pub string_bytes: usize,
}

pub const DEFAULT_LIMITS: JsonLimits = JsonLimits {
    bytes: 8 * 1024 * 1024,
    depth: 128,
    members: 100_000,
    string_bytes: 1024 * 1024,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonEncodeError {
    Bytes {
        limit: usize,
    },
    /// A `bytes` value: JSON has no byte type, and picking one (an int array,
    /// base64, text) silently would hide the choice from the reader.
    ByteSequence,
    Cycle,
    Depth {
        limit: usize,
    },
    Members {
        limit: usize,
    },
    StringBytes {
        limit: usize,
    },
    Unsupported {
        type_name: &'static str,
    },
}

impl fmt::Display for JsonEncodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes { limit } => write!(
                formatter,
                "encoded JSON exceeds the {limit}-byte document limit"
            ),
            Self::ByteSequence => write!(
                formatter,
                "bytes values are not JSON-serializable; convert explicitly: list(b) for an array of ints, b.decode(\"utf-8\") for text"
            ),
            Self::Cycle => write!(formatter, "cyclic values cannot be encoded as JSON"),
            Self::Depth { limit } => write!(
                formatter,
                "encoded JSON exceeds the {limit}-level nesting limit"
            ),
            Self::Members { limit } => write!(
                formatter,
                "encoded JSON exceeds the {limit}-member aggregate limit"
            ),
            Self::StringBytes { limit } => write!(
                formatter,
                "encoded JSON contains a string larger than the {limit}-byte string limit"
            ),
            Self::Unsupported { type_name } => {
                write!(
                    formatter,
                    "Sema value of type {type_name} is not JSON-serializable"
                )
            }
        }
    }
}

impl std::error::Error for JsonEncodeError {}

pub fn parse(src: &str) -> Result<Value, String> {
    parse_with_limits(src, DEFAULT_LIMITS)
}

pub fn parse_with_limits(src: &str, limits: JsonLimits) -> Result<Value, String> {
    parse_with_mode(src, limits, false)
}

/// Internal durable/isolated transport. Ordinary JSON never admits type-forging
/// runtime envelopes.
pub(crate) fn parse_durable(src: &str) -> Result<Value, String> {
    parse_with_mode(src, DEFAULT_LIMITS, true)
}

fn parse_with_mode(src: &str, limits: JsonLimits, durable: bool) -> Result<Value, String> {
    if src.len() > limits.bytes {
        return Err(format!(
            "JSON document exceeds the {}-byte limit",
            limits.bytes
        ));
    }
    let mut parser = Parser {
        bytes: src.as_bytes(),
        offset: 0,
        members: 0,
        limits,
        durable,
    };
    parser.whitespace();
    let value = parser.value(0)?;
    parser.whitespace();
    if parser.offset != parser.bytes.len() {
        return Err(format!(
            "trailing JSON content at byte offset {}",
            parser.offset
        ));
    }
    Ok(value)
}

/// Parse a bounded JSON document whose decoded top level is an ordinary
/// string-keyed object. Nested values use the same codec-envelope decoder as
/// [`parse_with_limits`], while the common ordinary top level remains a plain
/// ordered map instead of being rebuilt as a runtime `DictVal`.
pub fn parse_object_with_limits(
    src: &str,
    limits: JsonLimits,
) -> Result<BTreeMap<String, Value>, String> {
    if src.len() > limits.bytes {
        return Err(format!(
            "JSON document exceeds the {}-byte limit",
            limits.bytes
        ));
    }
    let mut parser = Parser {
        bytes: src.as_bytes(),
        offset: 0,
        members: 0,
        limits,
        durable: false,
    };
    parser.whitespace();
    if parser.peek() != Some(b'{') {
        parser.value(0)?;
        parser.whitespace();
        if parser.offset != parser.bytes.len() {
            return Err(format!(
                "trailing JSON content at byte offset {}",
                parser.offset
            ));
        }
        return Err("JSON document must be an object".into());
    }
    let map = parser.object_map(1)?;
    parser.whitespace();
    if parser.offset != parser.bytes.len() {
        return Err(format!(
            "trailing JSON content at byte offset {}",
            parser.offset
        ));
    }
    decode_top_level_object(map)
}

struct Parser<'a> {
    bytes: &'a [u8],
    offset: usize,
    members: usize,
    limits: JsonLimits,
    durable: bool,
}

impl Parser<'_> {
    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.offset += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.offset).copied()
    }

    fn eat(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() != Some(byte) {
            return Err(format!(
                "expected '{}' at byte offset {}",
                char::from(byte),
                self.offset
            ));
        }
        self.offset += 1;
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        self.whitespace();
        match self.peek() {
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => Ok(Value::str(self.string()?)),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'n') => self.literal(b"null", Value::None),
            Some(b'-' | b'0'..=b'9') => self.number(),
            other => Err(format!(
                "unexpected JSON byte {other:?} at byte offset {}",
                self.offset
            )),
        }
    }

    fn check_depth(&self, depth: usize) -> Result<(), String> {
        if depth > self.limits.depth {
            return Err(format!(
                "JSON nesting exceeds the {}-level limit",
                self.limits.depth
            ));
        }
        Ok(())
    }

    fn add_member(&mut self) -> Result<(), String> {
        self.members = self
            .members
            .checked_add(1)
            .ok_or_else(|| "JSON member count overflow".to_string())?;
        if self.members > self.limits.members {
            return Err(format!(
                "JSON document exceeds the {}-member limit",
                self.limits.members
            ));
        }
        Ok(())
    }

    fn literal(&mut self, literal: &[u8], value: Value) -> Result<Value, String> {
        if !self.bytes[self.offset..].starts_with(literal) {
            return Err(format!(
                "invalid JSON literal at byte offset {}",
                self.offset
            ));
        }
        self.offset += literal.len();
        Ok(value)
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.offset;
        if self.peek() == Some(b'-') {
            self.offset += 1;
        }

        match self.peek() {
            Some(b'0') => {
                self.offset += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(format!(
                        "leading zero in JSON number at byte offset {start}"
                    ));
                }
            }
            Some(b'1'..=b'9') => {
                self.offset += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.offset += 1;
                }
            }
            _ => {
                return Err(format!(
                    "expected digit in JSON number at byte offset {}",
                    self.offset
                ));
            }
        }

        let mut float = false;
        if self.peek() == Some(b'.') {
            float = true;
            self.offset += 1;
            let fraction = self.offset;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.offset += 1;
            }
            if self.offset == fraction {
                return Err(format!(
                    "JSON fraction has no digits at byte offset {fraction}"
                ));
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            float = true;
            self.offset += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            let exponent = self.offset;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.offset += 1;
            }
            if self.offset == exponent {
                return Err(format!(
                    "JSON exponent has no digits at byte offset {exponent}"
                ));
            }
        }

        let text = std::str::from_utf8(&self.bytes[start..self.offset])
            .map_err(|_| format!("invalid UTF-8 in JSON number at byte offset {start}"))?;
        if float {
            let value = text
                .parse::<f64>()
                .map_err(|error| format!("invalid JSON number '{text}': {error}"))?;
            if !value.is_finite() {
                return Err(format!(
                    "JSON number '{text}' is outside the finite f64 range"
                ));
            }
            Ok(Value::Float(value))
        } else {
            Value::parse_integer(text)
                .map_err(|error| format!("invalid JSON integer '{text}': {error}"))
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut output = String::new();
        loop {
            match self.peek() {
                Some(b'"') => {
                    self.offset += 1;
                    return Ok(output);
                }
                Some(b'\\') => self.escape_sequence(&mut output)?,
                Some(0x00..=0x1f) => {
                    return Err(format!(
                        "unescaped control character in JSON string at byte offset {}",
                        self.offset
                    ));
                }
                Some(byte) if byte.is_ascii() => {
                    self.offset += 1;
                    self.push_char(&mut output, char::from(byte))?;
                }
                Some(_) => {
                    let tail = std::str::from_utf8(&self.bytes[self.offset..])
                        .map_err(|_| format!("invalid UTF-8 at byte offset {}", self.offset))?;
                    let character = tail
                        .chars()
                        .next()
                        .ok_or_else(|| "unterminated JSON string".to_string())?;
                    self.offset += character.len_utf8();
                    self.push_char(&mut output, character)?;
                }
                None => return Err("unterminated JSON string".into()),
            }
        }
    }

    fn escape_sequence(&mut self, output: &mut String) -> Result<(), String> {
        self.offset += 1;
        let escape_offset = self.offset;
        let escaped = self
            .peek()
            .ok_or_else(|| "unterminated JSON escape".to_string())?;
        self.offset += 1;
        let character = match escaped {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{0008}',
            b'f' => '\u{000c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(output),
            _ => {
                return Err(format!(
                    "invalid JSON escape at byte offset {escape_offset}"
                ));
            }
        };
        self.push_char(output, character)
    }

    fn unicode_escape(&mut self, output: &mut String) -> Result<(), String> {
        let first_offset = self.offset;
        let first = self.hex_quad()?;
        let codepoint = if (0xd800..=0xdbff).contains(&first) {
            if self.bytes.get(self.offset..self.offset.saturating_add(2)) != Some(b"\\u") {
                return Err(format!(
                    "high UTF-16 surrogate at byte offset {first_offset} has no low surrogate"
                ));
            }
            self.offset += 2;
            let second_offset = self.offset;
            let second = self.hex_quad()?;
            if !(0xdc00..=0xdfff).contains(&second) {
                return Err(format!(
                    "invalid low UTF-16 surrogate at byte offset {second_offset}"
                ));
            }
            0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00)
        } else if (0xdc00..=0xdfff).contains(&first) {
            return Err(format!(
                "lone low UTF-16 surrogate at byte offset {first_offset}"
            ));
        } else {
            u32::from(first)
        };
        let character = char::from_u32(codepoint)
            .ok_or_else(|| format!("invalid Unicode scalar U+{codepoint:04X}"))?;
        self.push_char(output, character)
    }

    fn hex_quad(&mut self) -> Result<u16, String> {
        let start = self.offset;
        let mut value = 0_u16;
        for _ in 0..4 {
            let byte = self
                .peek()
                .ok_or_else(|| format!("truncated Unicode escape at byte offset {start}"))?;
            let digit = match byte {
                b'0'..=b'9' => u16::from(byte - b'0'),
                b'a'..=b'f' => u16::from(byte - b'a') + 10,
                b'A'..=b'F' => u16::from(byte - b'A') + 10,
                _ => {
                    return Err(format!(
                        "invalid Unicode escape digit at byte offset {}",
                        self.offset
                    ));
                }
            };
            value = (value << 4) | digit;
            self.offset += 1;
        }
        Ok(value)
    }

    fn push_char(&self, output: &mut String, character: char) -> Result<(), String> {
        let decoded_bytes = output
            .len()
            .checked_add(character.len_utf8())
            .ok_or_else(|| "decoded JSON string length overflow".to_string())?;
        if decoded_bytes > self.limits.string_bytes {
            return Err(format!(
                "decoded JSON string exceeds the {}-byte limit",
                self.limits.string_bytes
            ));
        }
        output.push(character);
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.check_depth(depth)?;
        self.eat(b'[')?;
        let mut items = Vec::new();
        self.whitespace();
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(Value::list(items));
        }
        loop {
            self.add_member()?;
            items.push(self.value(depth)?);
            self.whitespace();
            match self.peek() {
                Some(b',') => self.offset += 1,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(Value::list(items));
                }
                other => {
                    return Err(format!(
                        "expected ',' or ']' at byte offset {}, got {other:?}",
                        self.offset
                    ));
                }
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        let map = self.object_map(depth)?;
        decode_object(map, self.durable)
    }

    fn object_map(&mut self, depth: usize) -> Result<BTreeMap<String, Value>, String> {
        self.check_depth(depth)?;
        self.eat(b'{')?;
        let mut map = BTreeMap::new();
        self.whitespace();
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return Ok(map);
        }
        loop {
            self.add_member()?;
            self.whitespace();
            let key_offset = self.offset;
            let key = self.string()?;
            if map.contains_key(&key) {
                return Err(format!(
                    "duplicate JSON object key '{}' at byte offset {key_offset}",
                    escape(&key)
                ));
            }
            self.whitespace();
            self.eat(b':')?;
            let value = self.value(depth)?;
            map.insert(key, value);
            self.whitespace();
            match self.peek() {
                Some(b',') => self.offset += 1,
                Some(b'}') => {
                    self.offset += 1;
                    return Ok(map);
                }
                other => {
                    return Err(format!(
                        "expected ',' or '}}' at byte offset {}, got {other:?}",
                        self.offset
                    ));
                }
            }
        }
    }
}

fn decode_top_level_object(
    map: BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, String> {
    if !map.keys().any(|key| key.starts_with(RESERVED_PREFIX)) {
        return Ok(map);
    }
    let Value::Dict(decoded) = decode_object(map, false)? else {
        return Err("JSON document must be an object".into());
    };
    let decoded = decoded.borrow();
    let mut map = BTreeMap::new();
    for (key, value) in decoded.entries() {
        let Value::Str(key) = key else {
            return Err("JSON document must be an ordinary string-keyed object".into());
        };
        map.insert(key.to_string(), value.clone());
    }
    Ok(map)
}

fn decode_object(mut map: BTreeMap<String, Value>, durable: bool) -> Result<Value, String> {
    let reserved = map
        .keys()
        .filter(|key| key.starts_with(RESERVED_PREFIX))
        .cloned()
        .collect::<Vec<_>>();
    if reserved.is_empty() {
        return Value::try_dict(map).map_err(|error| format!("invalid JSON object: {error}"));
    }
    if let Some(key) = reserved
        .iter()
        .find(|key| !matches!(key.as_str(), CODEC_KEY | TYPE_KEY | VALUE_KEY))
    {
        return Err(format!("unknown reserved Sema JSON tag '{key}'"));
    }
    if map.len() != 3
        || !map.contains_key(CODEC_KEY)
        || !map.contains_key(TYPE_KEY)
        || !map.contains_key(VALUE_KEY)
    {
        return Err("malformed Sema JSON codec envelope".into());
    }

    let version = match map.remove(CODEC_KEY) {
        Some(Value::Int(version)) => version,
        _ => return Err("Sema JSON codec version must be an integer".into()),
    };
    let kind = match map.remove(TYPE_KEY) {
        Some(Value::Str(kind)) => kind,
        _ => return Err("Sema JSON codec type must be a string".into()),
    };
    let payload = map.remove(VALUE_KEY).expect("validated codec payload");
    match (version, kind.as_str()) {
        (3, kind) if durable => decode_durable(kind, payload),
        (SEMA_CODEC_VERSION, "float") => decode_float(payload),
        (SEMA_CODEC_VERSION, "int") => decode_integer(payload),
        (SEMA_CODEC_VERSION, "rational") => decode_rational(payload),
        (SEMA_CODEC_VERSION, "algebraic") => decode_algebraic(payload),
        (SEMA_CODEC_VERSION, "complex") => decode_complex(payload),
        (SEMA_CODEC_VERSION, "interval") => decode_interval(payload),
        (SEMA_CODEC_VERSION, "quaternion") => decode_quaternion(payload),
        (SEMA_CODEC_VERSION, "modint") => decode_modint(payload),
        (SEMA_CODEC_VERSION, "quantity") => decode_quantity(payload),
        (SEMA_CODEC_VERSION, "real_ball") => decode_real_ball(payload),
        (SEMA_CODEC_VERSION, "decimal") => decode_decimal(payload),
        (SEMA_CODEC_VERSION, "dict") => decode_escaped_dict(payload),
        (SEMA_TYPED_MAP_CODEC_VERSION, "map") => decode_typed_map(payload),
        (SEMA_CODEC_VERSION | SEMA_TYPED_MAP_CODEC_VERSION, other) => {
            Err(format!("unknown Sema JSON codec type '{other}'"))
        }
        (version, _) => Err(format!("unsupported Sema JSON codec version {version}")),
    }
}

fn durable_list(value: Value) -> Result<Vec<Value>, String> {
    let Value::List(items) = value else {
        return Err("durable codec payload must be an array".into());
    };
    Ok(match Rc::try_unwrap(items) {
        Ok(items) => items.into_inner(),
        Err(items) => items.borrow().clone(),
    })
}

fn decode_durable(kind: &str, payload: Value) -> Result<Value, String> {
    if kind == "csr" {
        return decode_durable_csr(payload);
    }
    use crate::value::{EnumVal, ErrorVal, StructVal};
    if matches!(kind, "float_bits" | "sim_bits") {
        let value = decode_float_bits(payload)?;
        return Ok(if kind == "sim_bits" {
            Value::Sim(value)
        } else {
            Value::Float(value)
        });
    }
    if kind == "tuple" {
        return durable_list(payload).map(Value::tuple);
    }
    if kind == "embedding" {
        let values = durable_list(payload)?
            .into_iter()
            .map(decode_float_bits)
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Value::Embedding(Rc::new(values)));
    }
    let Value::Dict(fields) = payload else {
        return Err("durable codec payload must be an object".into());
    };
    let fields = fields.borrow();
    let text = |name: &str| match fields.get(name) {
        Some(Value::Str(value)) => Ok((**value).clone()),
        _ => Err(format!("durable codec requires text `{name}`")),
    };
    let member = |name: &str| {
        fields
            .get(name)
            .cloned()
            .ok_or_else(|| format!("durable codec requires `{name}`"))
    };
    match kind {
        "struct" if fields.len() == 2 => {
            let Value::Dict(values) = member("fields")? else {
                return Err("durable struct fields must be an object".into());
            };
            let mut result = BTreeMap::new();
            for (key, value) in values.borrow().entries() {
                let Value::Str(key) = key else {
                    return Err("durable struct field names must be text".into());
                };
                result.insert((**key).clone(), value.clone());
            }
            Ok(Value::Struct(Rc::new(StructVal {
                ty: text("name")?,
                fields: RefCell::new(result),
            })))
        }
        "enum" if fields.len() == 3 => Ok(Value::Enum(Rc::new(EnumVal {
            enum_name: text("name")?,
            variant: text("variant")?,
            payload: durable_list(member("payload")?)?,
        }))),
        "error" if fields.len() == 4 => {
            let mut typed_fields = Vec::new();
            for pair in durable_list(member("fields")?)? {
                let pair = durable_list(pair)?;
                let [Value::Str(name), value] = pair.as_slice() else {
                    return Err("durable error fields must be name/value pairs".into());
                };
                typed_fields.push(((**name).clone(), value.clone()));
            }
            Ok(Value::Error(Rc::new(ErrorVal {
                kind: text("kind")?,
                message: text("message")?,
                evidence: durable_list(member("evidence")?)?,
                fields: typed_fields,
            })))
        }
        "quantity_si" if fields.len() == 3 => {
            let Value::Float(value) = member("si")? else {
                return Err("durable quantity magnitude must be float".into());
            };
            let lanes = durable_list(member("dimensions")?)?;
            if lanes.len() != 7 {
                return Err("durable quantity needs seven dimensions".into());
            }
            let mut dims = [0i16; 7];
            for (index, lane) in lanes.iter().enumerate() {
                let Value::Int(lane) = lane else {
                    return Err("durable quantity dimensions must be integers".into());
                };
                dims[index] = i16::try_from(*lane).map_err(|e| e.to_string())?;
            }
            if dims == sema_core::units::DIMENSIONLESS {
                return Err("durable quantity cannot be dimensionless".into());
            }
            let unit = match member("unit")? {
                Value::None => None,
                Value::Str(unit) => {
                    if sema_core::units::dims_of(&unit).map_err(|e| e.to_string())? != dims {
                        return Err("durable quantity unit has incompatible dimensions".into());
                    }
                    Some(Rc::<str>::from(unit.as_str()))
                }
                _ => return Err("durable quantity unit must be text or null".into()),
            };
            let q = sema_math::Quantity64::from_si(value, dims).map_err(|e| e.to_string())?;
            Ok(Value::Domain(Rc::new(DomainVal::Quantity(
                crate::domains::QuantityVal { q, unit },
            ))))
        }
        _ => Err(format!("unknown or malformed durable codec type `{kind}`")),
    }
}

fn decode_durable_csr(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("durable CSR payload must be an object".into());
    };
    let mut fields = fields.borrow_mut();
    if fields.len() != 8
        || !matches!(fields.remove("format"), Some(Value::Str(value)) if value.as_str() == "csr")
        || !matches!(fields.remove("schema"), Some(Value::Str(value)) if value.as_str() == "sema.sparse-matrix/v1")
    {
        return Err("invalid durable CSR schema".into());
    }
    let integer = |value: Option<Value>| match value {
        Some(Value::Int(value)) => usize::try_from(value).map_err(|e| e.to_string()),
        _ => Err("durable CSR dimensions/indices must be nonnegative integers".into()),
    };
    let rows = integer(fields.remove("rows"))?;
    let cols = integer(fields.remove("cols"))?;
    let nnz = integer(fields.remove("nnz"))?;
    let indices = |value: Option<Value>| -> Result<Vec<usize>, String> {
        durable_list(value.ok_or("missing durable CSR array")?)?
            .into_iter()
            .map(|value| integer(Some(value)))
            .collect()
    };
    let indptr = indices(fields.remove("indptr"))?;
    let columns = indices(fields.remove("indices"))?;
    let values = durable_list(
        fields
            .remove("values")
            .ok_or("missing durable CSR values")?,
    )?
    .into_iter()
    .map(decode_float_bits)
    .collect::<Result<Vec<_>, _>>()?;
    if values.len() != nnz {
        return Err("durable CSR nnz does not match storage".into());
    }
    sema_math::CsrMatrix::from_csr(rows, cols, indptr, columns, values)
        .map(|matrix| Value::SparseMatrix(Rc::new(matrix)))
        .map_err(|error| format!("{error:?}"))
}

fn decode_float_bits(value: Value) -> Result<f64, String> {
    let Value::Str(bits) = value else {
        return Err("durable float bits must be text".into());
    };
    if bits.len() != 16
        || !bits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("durable float bits must be sixteen lowercase hexadecimal digits".into());
    }
    Ok(f64::from_bits(
        u64::from_str_radix(&bits, 16).map_err(|e| e.to_string())?,
    ))
}

fn decode_integer(payload: Value) -> Result<Value, String> {
    let Value::Str(decimal) = payload else {
        return Err("Sema int codec payload must be a decimal string".into());
    };
    let value = Value::parse_integer(&decimal)
        .map_err(|error| format!("invalid Sema int codec payload: {error}"))?;
    if value.display() != decimal.as_str() {
        return Err("Sema int codec payload must use canonical decimal notation".into());
    }
    Ok(value)
}

fn decode_rational(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema rational codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 || !fields.contains_key("numerator") || !fields.contains_key("denominator")
    {
        return Err(
            "Sema rational codec payload must contain only numerator and denominator".into(),
        );
    }
    let numerator = decode_rational_component(fields.get("numerator"), "numerator")?;
    let denominator = decode_rational_component(fields.get("denominator"), "denominator")?;
    if !denominator.is_positive() {
        return Err("Sema rational codec denominator must be positive".into());
    }
    let value = Value::rational(numerator.clone(), denominator.clone())
        .map_err(|error| format!("invalid Sema rational codec payload: {error}"))?;
    let Value::Rational(canonical) = &value else {
        unreachable!("rational constructor preserves the rational variant")
    };
    if canonical.numer() != &numerator || canonical.denom() != &denominator {
        return Err("Sema rational codec payload must be canonical and reduced".into());
    }
    Ok(value)
}

fn decode_algebraic(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema algebraic codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 5 {
        return Err(
            "Sema algebraic codec payload requires coefficients and two rational bounds".into(),
        );
    }
    let Some(Value::List(coefficients)) = fields.get("coefficients") else {
        return Err("Sema algebraic coefficients must be a list of decimal strings".into());
    };
    let coefficients = coefficients
        .borrow()
        .iter()
        .enumerate()
        .map(|(index, value)| decode_codec_integer(value, &format!("coefficient {index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let bound = |prefix: &str| {
        let numerator = decode_rational_component(
            fields.get(&format!("{prefix}_numerator")),
            &format!("{prefix} numerator"),
        )?;
        let denominator = decode_rational_component(
            fields.get(&format!("{prefix}_denominator")),
            &format!("{prefix} denominator"),
        )?;
        Value::rational(numerator, denominator)
            .map_err(|error| format!("invalid algebraic {prefix} bound: {error}"))
    };
    crate::domains::algebraic(
        &Value::list(coefficients),
        &bound("lower")?,
        &bound("upper")?,
    )
    .map_err(|error| format!("invalid Sema algebraic codec payload: {}", error.message))
}

fn decode_real_ball(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema real-ball codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 {
        return Err("Sema real-ball codec payload requires exactly lo and hi".into());
    }
    let endpoint = |name| match fields.get(name) {
        Some(Value::Float(value)) if value.is_finite() => Ok(*value),
        _ => Err(format!(
            "Sema real-ball codec field '{name}' must be a finite float"
        )),
    };
    crate::domains::real_ball_bounds(endpoint("lo")?, endpoint("hi")?)
        .map_err(|error| format!("invalid Sema real-ball codec payload: {}", error.message))
}

/// `{"value": 2.5, "unit": "nm"}` — the magnitude in a unit expression
/// (§5.55). The encoder only writes pairs that reproduce the SI value
/// bit-exactly, so a round trip is lossless.
fn decode_quantity(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema quantity codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 {
        return Err("Sema quantity codec payload requires value and unit".into());
    }
    let value = match fields.get("value") {
        Some(Value::Float(value)) if value.is_finite() => *value,
        Some(Value::Int(value)) => *value as f64,
        _ => return Err("Sema quantity value must be a finite number".into()),
    };
    let Some(Value::Str(unit)) = fields.get("unit") else {
        return Err("Sema quantity unit must be a unit-expression string".into());
    };
    crate::domains::quantity(value, unit)
        .map_err(|error| format!("invalid Sema quantity codec payload: {}", error.message))
}

fn decode_codec_integer(value: &Value, label: &str) -> Result<Value, String> {
    let Value::Str(decimal) = value else {
        return Err(format!("Sema {label} must be a decimal string"));
    };
    let integer =
        Value::parse_integer(decimal).map_err(|error| format!("invalid Sema {label}: {error}"))?;
    if integer.display() != decimal.as_str() {
        return Err(format!("Sema {label} must use canonical decimal notation"));
    }
    Ok(integer)
}

fn decode_complex(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema complex codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 {
        return Err("Sema complex codec payload requires exactly re and im".into());
    }
    let component = |name| match fields.get(name) {
        Some(Value::Float(value)) if value.is_finite() => Ok(*value),
        _ => Err(format!(
            "Sema complex codec field '{name}' must be a finite float"
        )),
    };
    crate::domains::complex(component("re")?, component("im")?)
        .map_err(|error| format!("invalid Sema complex codec payload: {}", error.message))
}

fn decode_interval(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema interval codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 {
        return Err("Sema interval codec payload requires exactly lo and hi".into());
    }
    let endpoint = |name| match fields.get(name) {
        Some(Value::Float(value)) if value.is_finite() => Ok(*value),
        _ => Err(format!(
            "Sema interval codec field '{name}' must be a finite float"
        )),
    };
    crate::domains::interval(endpoint("lo")?, endpoint("hi")?)
        .map_err(|error| format!("invalid Sema interval codec payload: {}", error.message))
}

fn decode_quaternion(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema quaternion codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 4 {
        return Err("Sema quaternion codec payload requires exactly w, x, y, and z".into());
    }
    let component = |name| match fields.get(name) {
        Some(Value::Float(value)) if value.is_finite() => Ok(*value),
        _ => Err(format!(
            "Sema quaternion codec field '{name}' must be a finite float"
        )),
    };
    crate::domains::quaternion(
        component("w")?,
        component("x")?,
        component("y")?,
        component("z")?,
    )
    .map_err(|error| format!("invalid Sema quaternion codec payload: {}", error.message))
}

fn decode_modint(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema modint codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 2 {
        return Err("Sema modint codec payload requires exactly value and modulus".into());
    }
    let integer = |name| {
        let Some(Value::Str(decimal)) = fields.get(name) else {
            return Err(format!(
                "Sema modint codec field '{name}' must be a decimal string"
            ));
        };
        let value = Value::parse_integer(decimal)
            .map_err(|error| format!("invalid Sema modint codec field '{name}': {error}"))?;
        if value.display() != decimal.as_str() {
            return Err(format!(
                "Sema modint codec field '{name}' must use canonical decimal notation"
            ));
        }
        Ok(value)
    };
    let value = integer("value")?;
    let modulus = integer("modulus")?;
    let value_big = value.as_bigint().expect("codec integer is exact");
    let modulus_big = modulus.as_bigint().expect("codec integer is exact");
    if value_big.is_negative() || value_big >= modulus_big {
        return Err(
            "Sema modint codec value must be the canonical residue 0 <= value < modulus".into(),
        );
    }
    crate::domains::modint(&value, &modulus)
        .map_err(|error| format!("invalid Sema modint codec payload: {}", error.message))
}

fn decode_decimal(payload: Value) -> Result<Value, String> {
    let Value::Dict(fields) = payload else {
        return Err("Sema decimal codec payload must be an object".into());
    };
    let fields = fields.borrow();
    if fields.len() != 3 {
        return Err(
            "Sema decimal codec payload requires exactly value, precision, and rounding".into(),
        );
    }
    let Some(Value::Str(value)) = fields.get("value") else {
        return Err("Sema decimal codec value must be a canonical decimal string".into());
    };
    let Some(Value::Int(precision)) = fields.get("precision") else {
        return Err("Sema decimal codec precision must be an integer".into());
    };
    let precision = u32::try_from(*precision)
        .map_err(|_| "Sema decimal codec precision must be a positive u32".to_string())?;
    let Some(Value::Str(rounding)) = fields.get("rounding") else {
        return Err("Sema decimal codec rounding must be a string".into());
    };
    let decoded = crate::domains::decimal(&Value::str(value.as_str()), precision, rounding)
        .map_err(|error| format!("invalid Sema decimal codec payload: {}", error.message))?;
    let Value::Domain(domain) = &decoded else {
        unreachable!("decimal constructor returns a domain")
    };
    let DomainVal::Decimal(decimal) = &**domain else {
        unreachable!("decimal constructor returns decimal")
    };
    if decimal.canonical() != value.as_str() {
        return Err("Sema decimal codec value must use canonical notation".into());
    }
    Ok(decoded)
}

fn decode_rational_component(
    value: Option<&Value>,
    name: &str,
) -> Result<num_bigint::BigInt, String> {
    let Some(Value::Str(decimal)) = value else {
        return Err(format!(
            "Sema rational codec {name} must be a decimal string"
        ));
    };
    let integer = Value::parse_integer(decimal)
        .map_err(|error| format!("invalid Sema rational codec {name}: {error}"))?
        .as_bigint()
        .expect("integer parser returns an integer");
    if integer.to_string() != decimal.as_str() {
        return Err(format!(
            "Sema rational codec {name} must use canonical decimal notation"
        ));
    }
    Ok(integer)
}

fn decode_float(payload: Value) -> Result<Value, String> {
    let Value::Str(tag) = payload else {
        return Err("Sema float codec payload must be a string".into());
    };
    match tag.as_str() {
        "nan" => Ok(Value::Float(f64::NAN)),
        "+infinity" => Ok(Value::Float(f64::INFINITY)),
        "-infinity" => Ok(Value::Float(f64::NEG_INFINITY)),
        _ => match parse(&tag) {
            Ok(Value::Float(value)) if value.is_finite() => Ok(Value::Float(value)),
            _ => Err("invalid finite Sema float codec payload".into()),
        },
    }
}

fn decode_escaped_dict(payload: Value) -> Result<Value, String> {
    let Value::List(entries) = payload else {
        return Err("Sema dict codec payload must be an array".into());
    };
    let entries = entries.borrow();
    let mut map = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Value::List(pair) = entry else {
            return Err(format!("Sema dict codec entry {index} must be a pair"));
        };
        let pair = pair.borrow();
        if pair.len() != 2 {
            return Err(format!(
                "Sema dict codec entry {index} must contain two values"
            ));
        }
        let Value::Str(key) = &pair[0] else {
            return Err(format!("Sema dict codec key {index} must be a string"));
        };
        if map
            .insert(key.as_str().to_string(), pair[1].clone())
            .is_some()
        {
            return Err(format!("duplicate Sema dict codec key '{}'", escape(key)));
        }
    }
    Value::try_dict(map).map_err(|error| format!("invalid Sema dict codec payload: {error}"))
}

fn decode_typed_map(payload: Value) -> Result<Value, String> {
    let Value::List(entries) = payload else {
        return Err("Sema typed-map codec payload must be an array".into());
    };
    let entries = entries.borrow();
    let mut map = DictVal::new();
    let mut previous: Option<DictKey> = None;
    for (index, entry) in entries.iter().enumerate() {
        let Value::List(pair) = entry else {
            return Err(format!("Sema typed-map codec entry {index} must be a pair"));
        };
        let pair = pair.borrow();
        if pair.len() != 2 {
            return Err(format!(
                "Sema typed-map codec entry {index} must contain two values"
            ));
        }
        let representative = decode_typed_map_key(&pair[0])?;
        let key = DictKey::from_value(&representative)
            .map_err(|error| format!("invalid Sema typed-map key {index}: {error}"))?;
        if previous.as_ref().is_some_and(|previous| previous >= &key) {
            return Err(format!(
                "Sema typed-map codec keys must be unique and in canonical order at entry {index}"
            ));
        }
        previous = Some(key);
        if map
            .try_insert(representative, pair[1].clone())
            .map_err(|error| format!("invalid Sema typed-map entry {index}: {error}"))?
            .is_some()
        {
            return Err(format!(
                "duplicate canonical Sema typed-map key at entry {index}"
            ));
        }
    }
    Ok(Value::Dict(Rc::new(RefCell::new(map))))
}

fn decode_typed_map_key(encoded: &Value) -> Result<Value, String> {
    let Value::List(parts) = encoded else {
        return Err("Sema typed-map key must be a tagged array".into());
    };
    let parts = parts.borrow();
    let Some(Value::Str(tag)) = parts.first() else {
        return Err("Sema typed-map key tag must be a string".into());
    };
    let arity = |expected| {
        if parts.len() == expected {
            Ok(())
        } else {
            Err(format!(
                "Sema typed-map '{tag}' key must contain {expected} elements"
            ))
        }
    };
    match tag.as_str() {
        "none" => {
            arity(1)?;
            Ok(Value::None)
        }
        "bool" => {
            arity(2)?;
            match &parts[1] {
                Value::Bool(value) => Ok(Value::Bool(*value)),
                _ => Err("Sema typed-map bool key payload must be a bool".into()),
            }
        }
        "int" => {
            arity(2)?;
            match &parts[1] {
                Value::Int(value) => Ok(Value::Int(*value)),
                _ => Err("Sema typed-map int key payload must be an i64 integer".into()),
            }
        }
        "bigint" => {
            arity(2)?;
            let integer = decode_key_integer(parts.get(1), "bigint")?;
            Ok(Value::BigInt(Rc::new(integer)))
        }
        "rational" => {
            arity(3)?;
            let numerator = decode_key_integer(parts.get(1), "rational numerator")?;
            let denominator = decode_key_integer(parts.get(2), "rational denominator")?;
            if !denominator.is_positive() {
                return Err("Sema typed-map rational denominator must be positive".into());
            }
            let value = Value::rational(numerator.clone(), denominator.clone())
                .map_err(|error| format!("invalid Sema typed-map rational key: {error}"))?;
            let Value::Rational(canonical) = &value else {
                unreachable!("rational constructor preserves the rational variant")
            };
            if canonical.numer() != &numerator || canonical.denom() != &denominator {
                return Err("Sema typed-map rational key must be canonical and reduced".into());
            }
            Ok(value)
        }
        "float" | "sim" => {
            arity(2)?;
            let value = decode_key_float_bits(parts.get(1), tag)?;
            Ok(if tag.as_str() == "float" {
                Value::Float(value)
            } else {
                Value::Sim(value)
            })
        }
        "str" => {
            arity(2)?;
            match &parts[1] {
                Value::Str(value) => Ok(Value::Str(value.clone())),
                _ => Err("Sema typed-map str key payload must be a string".into()),
            }
        }
        "tuple" => {
            arity(2)?;
            let Value::List(items) = &parts[1] else {
                return Err("Sema typed-map tuple key payload must be an array".into());
            };
            let values = items
                .borrow()
                .iter()
                .map(decode_typed_map_key)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::tuple(values))
        }
        "enum" => {
            arity(4)?;
            let (Value::Str(enum_name), Value::Str(variant), Value::List(items)) =
                (&parts[1], &parts[2], &parts[3])
            else {
                return Err(
                    "Sema typed-map enum key requires string names and an array payload".into(),
                );
            };
            let values = items
                .borrow()
                .iter()
                .map(decode_typed_map_key)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::enum_val(enum_name, variant, values))
        }
        _ => Err(format!("unknown Sema typed-map key tag '{tag}'")),
    }
}

fn decode_key_integer(value: Option<&Value>, label: &str) -> Result<num_bigint::BigInt, String> {
    let Some(Value::Str(decimal)) = value else {
        return Err(format!(
            "Sema typed-map {label} key payload must be a decimal string"
        ));
    };
    let integer = Value::parse_integer(decimal)
        .map_err(|error| format!("invalid Sema typed-map {label} key: {error}"))?
        .as_bigint()
        .expect("integer parser returns an integer");
    if integer.to_string() != decimal.as_str() {
        return Err(format!(
            "Sema typed-map {label} key must use canonical decimal notation"
        ));
    }
    Ok(integer)
}

fn decode_key_float_bits(value: Option<&Value>, label: &str) -> Result<f64, String> {
    let Some(Value::Str(bits)) = value else {
        return Err(format!(
            "Sema typed-map {label} key payload must be a 16-digit bit string"
        ));
    };
    if bits.len() != 16
        || !bits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(format!(
            "Sema typed-map {label} key payload must use canonical lowercase f64 bits"
        ));
    }
    u64::from_str_radix(bits, 16)
        .map(f64::from_bits)
        .map_err(|_| format!("invalid Sema typed-map {label} key bit pattern"))
}

pub fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\t' => output.push_str("\\t"),
            '\r' => output.push_str("\\r"),
            character if (character as u32) < 0x20 => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output
}

/// Append the JSON string escape of `value` to `output` without allocating.
/// Clean inputs (the overwhelmingly common journal case) take one scan plus
/// one `push_str`; only inputs containing escapable bytes walk char-by-char.
pub fn escape_into(output: &mut String, value: &str) {
    let clean = value
        .bytes()
        .all(|byte| byte >= 0x20 && byte != b'"' && byte != b'\\');
    if clean {
        output.push_str(value);
        return;
    }
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\t' => output.push_str("\\t"),
            '\r' => output.push_str("\\r"),
            character if (character as u32) < 0x20 => {
                let _ = write!(output, "\\u{:04x}", character as u32);
            }
            character => output.push(character),
        }
    }
}

pub fn float_to_json(value: f64) -> String {
    if !value.is_finite() {
        let tag = if value.is_nan() {
            "nan"
        } else if value.is_sign_positive() {
            "+infinity"
        } else {
            "-infinity"
        };
        return codec_envelope("float", &format!("\"{tag}\""));
    }

    let mut encoded = value.to_string();
    if !encoded.contains(['.', 'e', 'E']) {
        encoded.push_str(".0");
    }
    encoded
}

fn codec_envelope(kind: &str, payload: &str) -> String {
    format!(
        "{{\"{CODEC_KEY}\":{SEMA_CODEC_VERSION},\"{TYPE_KEY}\":\"{kind}\",\"{VALUE_KEY}\":{payload}}}"
    )
}

/// Serialize a runtime value as bounded JSON with the same limits accepted by
/// [`parse`]. Structs become field objects; enums retain the established wire
/// representation. Unsupported runtime objects fail explicitly.
pub fn try_to_json(value: &Value) -> Result<String, JsonEncodeError> {
    try_to_json_with_limits(value, DEFAULT_LIMITS)
}

/// Faithful bounded encoding shared by replay keys, memo artifacts, and worker
/// transport. No diagnostic rendering or lossy public JSON conversion.
pub(crate) fn try_to_durable_json(value: &Value) -> Result<String, JsonEncodeError> {
    try_to_json_with_mode(value, DEFAULT_LIMITS, &mut |_| None, true)
}

pub fn try_to_json_with_limits(
    value: &Value,
    limits: JsonLimits,
) -> Result<String, JsonEncodeError> {
    try_to_json_with(value, limits, &mut |_| None)
}

/// Encode one dictionary key with the same canonical typed-map key codec used
/// on the public wire. Replay uses this to keep distinct key domains
/// collision-free without inventing a second key representation.
pub(crate) fn try_to_json_key(value: &Value) -> Result<String, JsonEncodeError> {
    let mut extension = |_: &Value| None;
    let mut encoder = Encoder {
        output: String::with_capacity(128),
        limits: DEFAULT_LIMITS,
        members: 0,
        active: HashSet::new(),
        extension: &mut extension,
        durable: false,
    };
    encoder.key(value, 0)?;
    Ok(encoder.output)
}

/// Use the canonical codec recursively while allowing an internal transport to
/// replace an otherwise non-wire value, such as a Python object handle. The
/// replacement is a `Value`, not raw JSON, so extensions cannot bypass limits
/// or inject malformed codec envelopes.
pub(crate) fn try_to_json_with<F>(
    value: &Value,
    limits: JsonLimits,
    extension: &mut F,
) -> Result<String, JsonEncodeError>
where
    F: FnMut(&Value) -> Option<Value>,
{
    try_to_json_with_mode(value, limits, extension, false)
}

fn try_to_json_with_mode<F>(
    value: &Value,
    limits: JsonLimits,
    extension: &mut F,
    durable: bool,
) -> Result<String, JsonEncodeError>
where
    F: FnMut(&Value) -> Option<Value>,
{
    let mut encoder = Encoder {
        output: String::with_capacity(limits.bytes.min(4096)),
        limits,
        members: 0,
        active: HashSet::new(),
        extension,
        durable,
    };
    encoder.value(value, 0, true)?;
    Ok(encoder.output)
}

struct Encoder<'a, F> {
    output: String,
    limits: JsonLimits,
    members: usize,
    active: HashSet<(u8, usize)>,
    extension: &'a mut F,
    durable: bool,
}

impl<F> Encoder<'_, F>
where
    F: FnMut(&Value) -> Option<Value>,
{
    fn value(
        &mut self,
        value: &Value,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        if allow_extension {
            if let Some(replacement) = (self.extension)(value) {
                return self.value(&replacement, depth, false);
            }
        }

        let identity = aggregate_identity(value);
        if let Some(identity) = identity {
            if !self.active.insert(identity) {
                return Err(JsonEncodeError::Cycle);
            }
        }
        let result = self.value_inner(value, depth, allow_extension);
        if let Some(identity) = identity {
            self.active.remove(&identity);
        }
        result
    }

    fn value_inner(
        &mut self,
        value: &Value,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        if self.durable {
            if let Some(result) = self.durable_value(value, depth, allow_extension) {
                return result;
            }
        }
        match value {
            Value::None => self.push("null"),
            Value::Bool(value) => self.push(if *value { "true" } else { "false" }),
            Value::Int(value) => self.push(&value.to_string()),
            Value::BigInt(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(3)?;
                self.push("{\"$sema.codec\":1,\"$sema.type\":\"int\",\"$sema.value\":")?;
                self.string(&value.to_string())?;
                self.push("}")
            }
            Value::Rational(value) => {
                self.check_depth(depth + 2)?;
                self.add_members(5)?;
                self.push(
                    "{\"$sema.codec\":1,\"$sema.type\":\"rational\",\"$sema.value\":{\"numerator\":",
                )?;
                self.string(&value.numer().to_string())?;
                self.push(",\"denominator\":")?;
                self.string(&value.denom().to_string())?;
                self.push("}}")
            }
            Value::Domain(value) => match &**value {
                DomainVal::Algebraic(value) => {
                    self.check_depth(depth + 3)?;
                    self.add_members(8 + value.coefficients().len())?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"algebraic\",\"$sema.value\":{\"coefficients\":[",
                    )?;
                    for (index, coefficient) in value.coefficients().iter().enumerate() {
                        if index != 0 {
                            self.push(",")?;
                        }
                        self.string(&coefficient.to_string())?;
                    }
                    self.push("],\"lower_numerator\":")?;
                    self.string(&value.lower().numer().to_string())?;
                    self.push(",\"lower_denominator\":")?;
                    self.string(&value.lower().denom().to_string())?;
                    self.push(",\"upper_numerator\":")?;
                    self.string(&value.upper().numer().to_string())?;
                    self.push(",\"upper_denominator\":")?;
                    self.string(&value.upper().denom().to_string())?;
                    self.push("}}")
                }
                DomainVal::Complex(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(5)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"complex\",\"$sema.value\":{\"re\":",
                    )?;
                    self.float(value.real(), depth + 2)?;
                    self.push(",\"im\":")?;
                    self.float(value.imag(), depth + 2)?;
                    self.push("}}")
                }
                DomainVal::Interval(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(5)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"interval\",\"$sema.value\":{\"lo\":",
                    )?;
                    self.float(value.lower(), depth + 2)?;
                    self.push(",\"hi\":")?;
                    self.float(value.upper(), depth + 2)?;
                    self.push("}}")
                }
                DomainVal::Quaternion(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(7)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"quaternion\",\"$sema.value\":{\"w\":",
                    )?;
                    self.float(value.w(), depth + 2)?;
                    self.push(",\"x\":")?;
                    self.float(value.x(), depth + 2)?;
                    self.push(",\"y\":")?;
                    self.float(value.y(), depth + 2)?;
                    self.push(",\"z\":")?;
                    self.float(value.z(), depth + 2)?;
                    self.push("}}")
                }
                DomainVal::ModInt(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(5)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"modint\",\"$sema.value\":{\"value\":",
                    )?;
                    self.string(&value.value().to_string())?;
                    self.push(",\"modulus\":")?;
                    self.string(&value.modulus().to_string())?;
                    self.push("}}")
                }
                DomainVal::Quantity(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(5)?;
                    let (magnitude, unit) = quantity_codec_pair(value);
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"quantity\",\"$sema.value\":{\"value\":",
                    )?;
                    self.float(magnitude, depth + 2)?;
                    self.push(",\"unit\":")?;
                    self.string(&unit)?;
                    self.push("}}")
                }
                DomainVal::RealBall(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(5)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"real_ball\",\"$sema.value\":{\"lo\":",
                    )?;
                    self.float(value.lower(), depth + 2)?;
                    self.push(",\"hi\":")?;
                    self.float(value.upper(), depth + 2)?;
                    self.push("}}")
                }
                DomainVal::Decimal(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(7)?;
                    self.push(
                        "{\"$sema.codec\":1,\"$sema.type\":\"decimal\",\"$sema.value\":{\"value\":",
                    )?;
                    self.string(&value.canonical())?;
                    self.push(",\"precision\":")?;
                    self.push(&value.precision().to_string())?;
                    self.push(",\"rounding\":")?;
                    self.string(value.rounding().name())?;
                    self.push("}}")
                }
            },
            Value::Float(value) | Value::Sim(value) => self.float(*value, depth),
            Value::Str(value) => self.string(value),
            Value::List(items) => self.sequence(items.borrow().as_slice(), depth, allow_extension),
            Value::Tuple(items) => self.sequence(items, depth, allow_extension),
            Value::Embedding(items) => self.float_sequence(items, depth),
            Value::Dict(map) => self.dict(&map.borrow(), depth, allow_extension),
            Value::Struct(value) => self.string_map(&value.fields.borrow(), depth, allow_extension),
            Value::SparseMatrix(matrix) => self.sparse_matrix(matrix, depth),
            Value::Enum(value) if value.payload.is_empty() => self.string(&value.variant),
            Value::Enum(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(1)?;
                self.push("{")?;
                self.string(&value.variant)?;
                self.push(":")?;
                self.sequence(&value.payload, depth + 1, allow_extension)?;
                self.push("}")
            }
            Value::Error(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("{\"error\":")?;
                self.string(&value.kind)?;
                self.push(",\"message\":")?;
                self.string(&value.message)?;
                self.push("}")
            }
            Value::Bytes(_) => Err(JsonEncodeError::ByteSequence),
            other => Err(JsonEncodeError::Unsupported {
                type_name: unsupported_type_name(other),
            }),
        }
    }

    fn durable_bits(
        &mut self,
        kind: &str,
        value: f64,
        depth: usize,
    ) -> Result<(), JsonEncodeError> {
        self.durable_header(kind, depth)?;
        self.bits_string(value)?;
        self.push("}")
    }

    fn bits_string(&mut self, value: f64) -> Result<(), JsonEncodeError> {
        let mut digits = [b'0'; 16];
        let bits = value.to_bits();
        for (index, digit) in digits.iter_mut().enumerate() {
            *digit = b"0123456789abcdef"[((bits >> ((15 - index) * 4)) & 15) as usize];
        }
        self.string(std::str::from_utf8(&digits).expect("hexadecimal digits are ASCII"))
    }

    fn durable_header(&mut self, kind: &str, depth: usize) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.add_members(3)?;
        self.push("{\"$sema.codec\":3,\"$sema.type\":")?;
        self.string(kind)?;
        self.push(",\"$sema.value\":")
    }

    fn durable_value(
        &mut self,
        value: &Value,
        depth: usize,
        extension: bool,
    ) -> Option<Result<(), JsonEncodeError>> {
        let kind = match value {
            Value::Sim(_) => "sim_bits",
            Value::Tuple(_) => "tuple",
            Value::Embedding(_) => "embedding",
            Value::Struct(_) => "struct",
            Value::Enum(_) => "enum",
            Value::Error(_) => "error",
            Value::Domain(domain) if matches!(&**domain, DomainVal::Quantity(_)) => "quantity_si",
            Value::SparseMatrix(_) => "csr",
            _ => return None,
        };
        Some((|| {
            if let Value::Sim(value) = value {
                return self.durable_bits(kind, *value, depth);
            }
            self.durable_header(kind, depth)?;
            match value {
                Value::Tuple(values) => self.sequence(values, depth + 1, extension)?,
                Value::Embedding(values) => self.float_sequence(values, depth + 1)?,
                Value::SparseMatrix(matrix) => self.sparse_matrix(matrix, depth + 1)?,
                Value::Struct(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(2)?;
                    self.push("{\"name\":")?;
                    self.string(&value.ty)?;
                    self.push(",\"fields\":")?;
                    self.string_map(&value.fields.borrow(), depth + 2, extension)?;
                    self.push("}")?;
                }
                Value::Enum(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(3)?;
                    self.push("{\"name\":")?;
                    self.string(&value.enum_name)?;
                    self.push(",\"variant\":")?;
                    self.string(&value.variant)?;
                    self.push(",\"payload\":")?;
                    self.sequence(&value.payload, depth + 2, extension)?;
                    self.push("}")?;
                }
                Value::Error(value) => {
                    self.check_depth(depth + 2)?;
                    self.add_members(4)?;
                    self.push("{\"kind\":")?;
                    self.string(&value.kind)?;
                    self.push(",\"message\":")?;
                    self.string(&value.message)?;
                    self.push(",\"evidence\":")?;
                    self.sequence(&value.evidence, depth + 2, extension)?;
                    self.push(",\"fields\":[")?;
                    self.check_depth(depth + 4)?;
                    self.add_members(value.fields.len().saturating_mul(3))?;
                    for (index, (name, field)) in value.fields.iter().enumerate() {
                        if index > 0 {
                            self.push(",")?;
                        }
                        self.push("[")?;
                        self.string(name)?;
                        self.push(",")?;
                        self.value(field, depth + 4, extension)?;
                        self.push("]")?;
                    }
                    self.push("]}")?;
                }
                Value::Domain(domain) => {
                    let DomainVal::Quantity(value) = &**domain else {
                        unreachable!()
                    };
                    self.check_depth(depth + 3)?;
                    self.add_members(10)?;
                    self.push("{\"si\":")?;
                    self.float(value.value_si(), depth + 2)?;
                    self.push(",\"dimensions\":[")?;
                    for (index, dimension) in value.dimensions().iter().enumerate() {
                        if index > 0 {
                            self.push(",")?;
                        }
                        self.push(&dimension.to_string())?;
                    }
                    self.push("],\"unit\":")?;
                    match &value.unit {
                        Some(unit) => self.string(unit)?,
                        None => self.push("null")?,
                    }
                    self.push("}")?;
                }
                _ => unreachable!(),
            }
            self.push("}")
        })())
    }

    fn sequence(
        &mut self,
        items: &[Value],
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.add_members(items.len())?;
        self.push("[")?;
        for (index, value) in items.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.value(value, depth + 1, allow_extension)?;
        }
        self.push("]")
    }

    fn float_sequence(&mut self, items: &[f64], depth: usize) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.add_members(items.len())?;
        self.push("[")?;
        for (index, value) in items.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            if self.durable {
                self.bits_string(*value)?;
            } else {
                self.float(*value, depth + 1)?;
            }
        }
        self.push("]")
    }

    fn sparse_matrix(
        &mut self,
        matrix: &sema_math::CsrMatrix,
        depth: usize,
    ) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 2)?;
        self.add_members(
            8 + matrix.indptr().len() + matrix.indices().len() + matrix.values().len(),
        )?;
        self.push("{\"cols\":")?;
        self.push(&matrix.cols().to_string())?;
        self.push(",\"format\":\"csr\",\"indices\":[")?;
        for (index, value) in matrix.indices().iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.push(&value.to_string())?;
        }
        self.push("],\"indptr\":[")?;
        for (index, value) in matrix.indptr().iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.push(&value.to_string())?;
        }
        self.push("],\"nnz\":")?;
        self.push(&matrix.nnz().to_string())?;
        self.push(",\"rows\":")?;
        self.push(&matrix.rows().to_string())?;
        self.push(",\"schema\":\"sema.sparse-matrix/v1\",\"values\":[")?;
        for (index, value) in matrix.values().iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            if self.durable {
                self.bits_string(*value)?;
            } else {
                self.float(*value, depth + 2)?;
            }
        }
        self.push("]}")
    }

    fn string_map(
        &mut self,
        map: &BTreeMap<String, Value>,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        if map.keys().any(|key| key.starts_with(RESERVED_PREFIX)) {
            return self.escaped_map(map, depth, allow_extension);
        }
        self.check_depth(depth + 1)?;
        self.add_members(map.len())?;
        self.push("{")?;
        for (index, (key, value)) in map.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.string(key)?;
            self.push(":")?;
            self.value(value, depth + 1, allow_extension)?;
        }
        self.push("}")
    }

    fn dict(
        &mut self,
        map: &DictVal,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        if !map.is_string_only() {
            return self.typed_map(map, depth, allow_extension);
        }
        let entries = map
            .string_entries()
            .expect("string-only dictionary has string representatives");
        if entries
            .iter()
            .any(|(key, _)| key.starts_with(RESERVED_PREFIX))
        {
            return self.escaped_entries(&entries, depth, allow_extension);
        }
        self.check_depth(depth + 1)?;
        self.add_members(entries.len())?;
        self.push("{")?;
        for (index, (key, value)) in entries.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.string(key)?;
            self.push(":")?;
            self.value(value, depth + 1, allow_extension)?;
        }
        self.push("}")
    }

    fn typed_map(
        &mut self,
        map: &DictVal,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.check_depth(depth + 2)?;
        self.add_members(3 + map.len() * 3)?;
        self.push("{\"$sema.codec\":2,\"$sema.type\":\"map\",\"$sema.value\":[")?;
        for (index, (_, key, value)) in map.canonical_entries().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.check_depth(depth + 3)?;
            self.push("[")?;
            self.key(key, depth + 3)?;
            self.push(",")?;
            self.value(value, depth + 3, allow_extension)?;
            self.push("]")?;
        }
        self.push("]}")
    }

    fn key(&mut self, key: &Value, depth: usize) -> Result<(), JsonEncodeError> {
        match key {
            Value::None => {
                self.check_depth(depth + 1)?;
                self.add_members(1)?;
                self.push("[\"none\"]")
            }
            Value::Bool(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push(if *value {
                    "[\"bool\",true]"
                } else {
                    "[\"bool\",false]"
                })
            }
            Value::Int(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("[\"int\",")?;
                self.push(&value.to_string())?;
                self.push("]")
            }
            Value::BigInt(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("[\"bigint\",")?;
                self.string(&value.to_string())?;
                self.push("]")
            }
            Value::Rational(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(3)?;
                self.push("[\"rational\",")?;
                self.string(&value.numer().to_string())?;
                self.push(",")?;
                self.string(&value.denom().to_string())?;
                self.push("]")
            }
            Value::Float(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("[\"float\",")?;
                self.string(&format!("{:016x}", value.to_bits()))?;
                self.push("]")
            }
            Value::Sim(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("[\"sim\",")?;
                self.string(&format!("{:016x}", value.to_bits()))?;
                self.push("]")
            }
            Value::Str(value) => {
                self.check_depth(depth + 1)?;
                self.add_members(2)?;
                self.push("[\"str\",")?;
                self.string(value)?;
                self.push("]")
            }
            Value::Tuple(items) => {
                self.check_depth(depth + 2)?;
                self.add_members(2 + items.len())?;
                self.push("[\"tuple\",")?;
                self.push("[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.push(",")?;
                    }
                    self.key(item, depth + 2)?;
                }
                self.push("]]")
            }
            Value::Enum(value) => {
                self.check_depth(depth + 2)?;
                self.add_members(4 + value.payload.len())?;
                self.push("[\"enum\",")?;
                self.string(&value.enum_name)?;
                self.push(",")?;
                self.string(&value.variant)?;
                self.push(",[")?;
                for (index, item) in value.payload.iter().enumerate() {
                    if index > 0 {
                        self.push(",")?;
                    }
                    self.key(item, depth + 2)?;
                }
                self.push("]]")
            }
            other => Err(JsonEncodeError::Unsupported {
                type_name: unsupported_type_name(other),
            }),
        }
    }

    fn escaped_map(
        &mut self,
        map: &BTreeMap<String, Value>,
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.add_members(3)?;
        self.push("{\"$sema.codec\":1,\"$sema.type\":\"dict\",\"$sema.value\":")?;
        self.check_depth(depth + 2)?;
        self.add_members(map.len())?;
        self.push("[")?;
        for (index, (key, value)) in map.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.check_depth(depth + 3)?;
            self.add_members(2)?;
            self.push("[")?;
            self.string(key)?;
            self.push(",")?;
            self.value(value, depth + 3, allow_extension)?;
            self.push("]")?;
        }
        self.push("]}")
    }

    fn escaped_entries(
        &mut self,
        entries: &[(&str, &Value)],
        depth: usize,
        allow_extension: bool,
    ) -> Result<(), JsonEncodeError> {
        self.check_depth(depth + 1)?;
        self.check_depth(depth + 2)?;
        self.add_members(3 + entries.len() * 3)?;
        self.push("{\"$sema.codec\":1,\"$sema.type\":\"dict\",\"$sema.value\":[")?;
        for (index, (key, value)) in entries.iter().enumerate() {
            if index > 0 {
                self.push(",")?;
            }
            self.check_depth(depth + 3)?;
            self.push("[")?;
            self.string(key)?;
            self.push(",")?;
            self.value(value, depth + 3, allow_extension)?;
            self.push("]")?;
        }
        self.push("]}")
    }

    fn float(&mut self, value: f64, depth: usize) -> Result<(), JsonEncodeError> {
        if self.durable {
            return self.durable_bits("float_bits", value, depth);
        }
        if value.is_finite() {
            return self.push(&float_to_json(value));
        }
        self.check_depth(depth + 1)?;
        self.add_members(3)?;
        let tag = if value.is_nan() {
            "nan"
        } else if value.is_sign_positive() {
            "+infinity"
        } else {
            "-infinity"
        };
        self.push("{\"$sema.codec\":1,\"$sema.type\":\"float\",\"$sema.value\":")?;
        self.string(tag)?;
        self.push("}")
    }

    fn string(&mut self, value: &str) -> Result<(), JsonEncodeError> {
        if value.len() > self.limits.string_bytes {
            return Err(JsonEncodeError::StringBytes {
                limit: self.limits.string_bytes,
            });
        }
        self.push("\"")?;
        for character in value.chars() {
            match character {
                '"' => self.push("\\\"")?,
                '\\' => self.push("\\\\")?,
                '\n' => self.push("\\n")?,
                '\t' => self.push("\\t")?,
                '\r' => self.push("\\r")?,
                '\u{0008}' => self.push("\\b")?,
                '\u{000c}' => self.push("\\f")?,
                character if (character as u32) < 0x20 => {
                    self.push(&format!("\\u{:04x}", character as u32))?;
                }
                character => {
                    let mut bytes = [0; 4];
                    self.push(character.encode_utf8(&mut bytes))?;
                }
            }
        }
        self.push("\"")
    }

    fn check_depth(&self, depth: usize) -> Result<(), JsonEncodeError> {
        if depth > self.limits.depth {
            return Err(JsonEncodeError::Depth {
                limit: self.limits.depth,
            });
        }
        Ok(())
    }

    fn add_members(&mut self, count: usize) -> Result<(), JsonEncodeError> {
        self.members = self
            .members
            .checked_add(count)
            .ok_or(JsonEncodeError::Members {
                limit: self.limits.members,
            })?;
        if self.members > self.limits.members {
            return Err(JsonEncodeError::Members {
                limit: self.limits.members,
            });
        }
        Ok(())
    }

    fn push(&mut self, text: &str) -> Result<(), JsonEncodeError> {
        let bytes = self
            .output
            .len()
            .checked_add(text.len())
            .ok_or(JsonEncodeError::Bytes {
                limit: self.limits.bytes,
            })?;
        if bytes > self.limits.bytes {
            return Err(JsonEncodeError::Bytes {
                limit: self.limits.bytes,
            });
        }
        self.output.push_str(text);
        Ok(())
    }
}

fn unsupported_type_name(value: &Value) -> &'static str {
    match value {
        Value::Fn(_) => "function",
        Value::Lambda(_) => "lambda",
        Value::Builtin(_) => "builtin function",
        Value::Bound(_) => "bound method",
        Value::Model(_) => "model",
        Value::Policy(_) => "policy",
        Value::Tensor(_) => "tensor",
        Value::Task(_) => "task",
        Value::Agent(_) => "agent",
        Value::Circuit(_) => "circuit",
        Value::Code(_) => "code",
        Value::Prompt(_) => "prompt",
        Value::Type(_) => "type",
        Value::Module(_) => "module",
        Value::Suite(_) => "suite",
        Value::Bridge(_) => "bridge",
        Value::Equation(_) => "equation",
        Value::Bytes(_) => "bytes",
        Value::Decorated(_) => "decorated function",
        _ => "unsupported runtime value",
    }
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;

    use super::*;

    fn assert_object_parser_equivalent(input: &str) {
        let direct = parse_object_with_limits(input, DEFAULT_LIMITS).unwrap();
        let Value::Dict(generic) = parse_with_limits(input, DEFAULT_LIMITS).unwrap() else {
            panic!("generic parser did not return an object for {input}");
        };
        let generic = generic.borrow();
        assert_eq!(direct.len(), generic.len());
        for (key, value) in direct {
            assert!(
                generic
                    .get(&key)
                    .is_some_and(|expected| expected.eq_val(&value)),
                "field {key:?} differs"
            );
        }
    }

    #[test]
    fn direct_object_parser_matches_generic_nested_decoding() {
        assert_object_parser_equivalent(
            r#"{"a":1,"nested":{"$sema.codec":1,"$sema.type":"int","$sema.value":"9223372036854775808"},"items":[true,{"x":"y"}]}"#,
        );

        let mut escaped = BTreeMap::new();
        escaped.insert(CODEC_KEY.into(), Value::Int(SEMA_CODEC_VERSION));
        escaped.insert(TYPE_KEY.into(), Value::str("user-value"));
        escaped.insert("ordinary".into(), Value::Bool(true));
        let encoded = try_to_json(&Value::dict(escaped)).unwrap();
        assert_object_parser_equivalent(&encoded);
    }

    #[test]
    fn direct_object_parser_preserves_adversarial_failures_and_limits() {
        for input in [
            r#"{"a":1,"a":2}"#,
            r#"{"nested":{"$sema.unknown":1}}"#,
            r#"{"nested":{"$sema.codec":1,"$sema.type":"float"}}"#,
            "[] trailing",
            "1x",
            r#""unterminated"#,
        ] {
            assert_eq!(
                parse_object_with_limits(input, DEFAULT_LIMITS).unwrap_err(),
                parse_with_limits(input, DEFAULT_LIMITS).unwrap_err(),
            );
        }
        for input in ["[]", "[1]", "null", "true", "1", r#""text""#] {
            assert_eq!(
                parse_object_with_limits(input, DEFAULT_LIMITS).unwrap_err(),
                "JSON document must be an object"
            );
        }
        let tagged_scalar = codec_envelope("float", r#""nan""#);
        assert_eq!(
            parse_object_with_limits(&tagged_scalar, DEFAULT_LIMITS).unwrap_err(),
            "JSON document must be an object"
        );

        let limits = JsonLimits {
            bytes: 64,
            depth: 2,
            members: 2,
            string_bytes: 8,
        };
        for input in [r#"{"a":[{"b":1}]}"#, r#"{"a":1,"b":2,"c":3}"#] {
            assert_eq!(
                parse_object_with_limits(input, limits).unwrap_err(),
                parse_with_limits(input, limits).unwrap_err(),
            );
        }
    }

    #[test]
    fn accepts_rfc_strings_and_utf16_surrogate_pairs() {
        let Value::Str(value) = parse(r#""Grüße \"\\\/\b\f\n\r\t \u20ac \ud83d\ude80""#).unwrap()
        else {
            panic!("expected string");
        };
        assert_eq!(value.as_str(), "Grüße \"\\/\u{0008}\u{000c}\n\r\t € 🚀");
    }

    #[test]
    fn rejects_invalid_escapes_controls_and_surrogates() {
        for input in [
            r#""\v""#,
            r#""\u12xz""#,
            r#""\u123""#,
            r#""\ud800""#,
            r#""\ud800\u0041""#,
            r#""\udc00""#,
            "\"line\nraw\"",
            "\"\u{0001}\"",
        ] {
            assert!(parse(input).is_err(), "accepted {input:?}");
        }
    }

    #[test]
    fn enforces_rfc_number_grammar_and_range() {
        for input in [
            "+1", "01", "-01", "00.1", "-.1", "1.", "1e", "1e+", "--1", "1e400",
        ] {
            assert!(parse(input).is_err(), "accepted {input}");
        }
        assert!(matches!(parse("-0").unwrap(), Value::Int(0)));
        assert!(matches!(
            parse("9223372036854775808").unwrap(),
            Value::BigInt(_)
        ));
        assert!(parse(&"9".repeat(crate::value::MAX_EXACT_INTEGER_DECIMAL_DIGITS + 1)).is_err());
        assert!(matches!(parse("1.0").unwrap(), Value::Float(value) if value == 1.0));
        assert!(matches!(parse("-1.25E+2").unwrap(), Value::Float(value) if value == -125.0));
    }

    #[test]
    fn only_rfc_whitespace_is_accepted() {
        assert!(parse(" \t\r\nnull \n").is_ok());
        assert!(parse("\u{00a0}null").is_err());
    }

    #[test]
    fn finite_float_round_trip_preserves_type_and_bits() {
        for value in [
            0.0,
            -0.0,
            1.0,
            -1.0,
            f64::MIN_POSITIVE,
            f64::MAX,
            1.234_567_890_123_456_7,
        ] {
            let encoded = float_to_json(value);
            let Value::Float(decoded) = parse(&encoded).unwrap() else {
                panic!("{encoded} did not decode as float");
            };
            assert_eq!(decoded.to_bits(), value.to_bits(), "encoded as {encoded}");
        }
        assert_eq!(float_to_json(1.0), "1.0");
        assert_eq!(float_to_json(-0.0), "-0.0");
    }

    #[test]
    fn non_finite_floats_use_versioned_envelopes() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let encoded = try_to_json(&Value::Float(value)).unwrap();
            assert!(encoded.contains(r#""$sema.codec":1"#));
            let Value::Float(decoded) = parse(&encoded).unwrap() else {
                panic!("expected tagged float");
            };
            assert!(decoded.to_bits() == value.to_bits() || decoded.is_nan() && value.is_nan());
        }
    }

    #[test]
    fn versioned_finite_float_payloads_preserve_type_and_bits() {
        for (payload, bits) in [("1.0", 1.0_f64.to_bits()), ("-0.0", (-0.0_f64).to_bits())] {
            let encoded = codec_envelope("float", &format!("\"{payload}\""));
            let Value::Float(value) = parse(&encoded).unwrap() else {
                panic!("expected tagged finite float");
            };
            assert_eq!(value.to_bits(), bits);
        }
        for payload in ["1", "+1.0", "01.0", "1e400", "NaN", "Infinity"] {
            let encoded = codec_envelope("float", &format!("\"{payload}\""));
            assert!(parse(&encoded).is_err(), "accepted {payload}");
        }
    }

    #[test]
    fn malformed_unknown_and_legacy_tags_fail_explicitly() {
        for input in [
            r#"{"$sema.float":"nan"}"#,
            r#"{"$sema.unknown":1}"#,
            r#"{"$sema.codec":1,"$sema.type":"float"}"#,
            r#"{"$sema.codec":2,"$sema.type":"float","$sema.value":"nan"}"#,
            r#"{"$sema.codec":1,"$sema.type":"future","$sema.value":null}"#,
            r#"{"$sema.codec":1,"$sema.type":"float","$sema.value":"bogus"}"#,
            r#"{"$sema.codec":1,"$sema.type":"float","$sema.value":"nan","extra":0}"#,
        ] {
            assert!(parse(input).is_err(), "accepted {input}");
        }
    }

    #[test]
    fn reserved_user_keys_round_trip_without_tag_collisions() {
        let mut map = BTreeMap::new();
        map.insert(CODEC_KEY.into(), Value::Int(SEMA_CODEC_VERSION));
        map.insert(TYPE_KEY.into(), Value::str("float"));
        map.insert(VALUE_KEY.into(), Value::str("nan"));
        map.insert("ordinary".into(), Value::Bool(true));
        let encoded = try_to_json(&Value::dict(map)).unwrap();
        assert!(encoded.contains(r#""$sema.type":"dict""#));

        let Value::Dict(decoded) = parse(&encoded).unwrap() else {
            panic!("expected escaped user dictionary");
        };
        let decoded = decoded.borrow();
        assert!(matches!(decoded.get(CODEC_KEY), Some(Value::Int(1))));
        assert!(
            matches!(decoded.get(TYPE_KEY), Some(Value::Str(value)) if value.as_str() == "float")
        );
        assert!(
            matches!(decoded.get(VALUE_KEY), Some(Value::Str(value)) if value.as_str() == "nan")
        );
        assert!(matches!(decoded.get("ordinary"), Some(Value::Bool(true))));
    }

    #[test]
    fn arbitrary_precision_integers_round_trip_through_tagged_wire_values() {
        let decimal = "1234567890123456789012345678901234567890";
        let parsed = parse(decimal).unwrap();
        assert!(matches!(parsed, Value::BigInt(_)));
        let encoded = try_to_json(&parsed).unwrap();
        assert_eq!(
            encoded,
            format!(r#"{{"$sema.codec":1,"$sema.type":"int","$sema.value":"{decimal}"}}"#)
        );
        assert!(parse(&encoded).unwrap().eq_val(&parsed));
        assert!(parse(r#"{"$sema.codec":1,"$sema.type":"int","$sema.value":"01"}"#).is_err());

        let near_ceiling = Value::integer(BigInt::from(2_u8).pow(16_000)).unwrap();
        assert!(parse(&near_ceiling.display())
            .unwrap()
            .eq_val(&near_ceiling));
        let encoded = try_to_json(&near_ceiling).unwrap();
        assert!(parse(&encoded).unwrap().eq_val(&near_ceiling));
    }

    #[test]
    fn canonical_rationals_round_trip_through_tagged_wire_values() {
        let value = Value::rational(BigInt::from(-2), BigInt::from(-4)).unwrap();
        assert_eq!(value.display(), "1/2");
        let encoded = try_to_json(&value).unwrap();
        assert_eq!(
            encoded,
            r#"{"$sema.codec":1,"$sema.type":"rational","$sema.value":{"numerator":"1","denominator":"2"}}"#
        );
        let decoded = parse(&encoded).unwrap();
        assert!(matches!(decoded, Value::Rational(_)));
        assert!(decoded.eq_val(&value));

        let integer_rational = Value::rational(BigInt::from(7), BigInt::from(1)).unwrap();
        let decoded = parse(&try_to_json(&integer_rational).unwrap()).unwrap();
        assert!(matches!(decoded, Value::Rational(_)));
        assert!(decoded.eq_val(&Value::Int(7)));
    }

    #[test]
    fn rational_codec_rejects_noncanonical_duplicate_and_invalid_encodings() {
        let envelope = |payload: &str| {
            format!(r#"{{"$sema.codec":1,"$sema.type":"rational","$sema.value":{payload}}}"#)
        };
        for payload in [
            r#"{"numerator":"2","denominator":"4"}"#,
            r#"{"numerator":"-1","denominator":"-2"}"#,
            r#"{"numerator":"0","denominator":"2"}"#,
            r#"{"numerator":"1","denominator":"0"}"#,
            r#"{"numerator":"01","denominator":"2"}"#,
            r#"{"numerator":"-0","denominator":"1"}"#,
            r#"{"numerator":1,"denominator":"2"}"#,
            r#"{"numerator":"1"}"#,
            r#"{"numerator":"1","denominator":"2","extra":"x"}"#,
        ] {
            assert!(parse(&envelope(payload)).is_err(), "accepted {payload}");
        }
        assert!(parse(&envelope(
            r#"{"numerator":"1","numerator":"1","denominator":"2"}"#
        ))
        .is_err());

        let oversized =
            (BigInt::from(1_u8) << (crate::value::MAX_EXACT_INTEGER_BITS + 1)).to_string();
        assert!(parse(&envelope(&format!(
            r#"{{"numerator":"{oversized}","denominator":"1"}}"#
        )))
        .is_err());
    }

    #[test]
    fn duplicate_object_and_escaped_dict_keys_are_rejected() {
        assert!(parse(r#"{"a":1,"a":2}"#).is_err());
        assert!(
            parse(r#"{"$sema.codec":1,"$sema.type":"dict","$sema.value":[["a",1],["a",2]]}"#)
                .is_err()
        );
    }

    #[test]
    fn typed_maps_round_trip_with_key_domains_and_first_representatives() {
        let mut map = DictVal::new();
        map.try_insert(Value::Float(1.0), Value::str("one"))
            .unwrap();
        map.try_insert(
            Value::rational(BigInt::from(1), BigInt::from(1)).unwrap(),
            Value::str("overwritten"),
        )
        .unwrap();
        map.try_insert(Value::Bool(true), Value::str("bool"))
            .unwrap();
        map.try_insert(
            Value::tuple(vec![Value::Int(2), Value::Bool(false)]),
            Value::str("tuple"),
        )
        .unwrap();
        map.try_insert(Value::some(Value::Int(3)), Value::str("enum"))
            .unwrap();
        map.try_insert(Value::Sim(0.25), Value::str("sim")).unwrap();
        let value = Value::Dict(Rc::new(RefCell::new(map)));
        let encoded = try_to_json(&value).unwrap();
        assert!(encoded.contains(r#""$sema.codec":2"#));
        assert!(encoded.contains(r#""$sema.type":"map""#));
        assert!(encoded.contains(r#"["tuple","#));
        assert!(encoded.contains(r#"["enum","#));
        assert!(encoded.contains(r#"["sim","#));

        let decoded = parse(&encoded).unwrap();
        assert!(decoded.eq_val(&value));
        let Value::Dict(decoded) = decoded else {
            panic!("typed-map envelope did not decode to a dictionary")
        };
        let decoded = decoded.borrow();
        assert!(matches!(
            decoded.get_value(&Value::Int(1)).unwrap(),
            Some(Value::Str(value)) if value.as_str() == "overwritten"
        ));
        assert!(decoded
            .keys()
            .any(|key| matches!(key, Value::Float(value) if *value == 1.0)));
        assert!(decoded.keys().any(|key| matches!(key, Value::Sim(0.25))));
    }

    #[test]
    fn typed_map_codec_rejects_duplicate_unordered_and_unhashable_keys() {
        for input in [
            r#"{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["int",1],"a"],[["float","3ff0000000000000"],"b"]]}"#,
            r#"{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["int",2],"a"],[["int",1],"b"]]}"#,
            r#"{"$sema.codec":2,"$sema.type":"map","$sema.value":[[[1],"a"]]}"#,
            r#"{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["float","7ff8000000000000"],"a"]]}"#,
        ] {
            assert!(
                parse(input).is_err(),
                "accepted malformed typed map: {input}"
            );
        }
    }

    #[test]
    fn key_only_codec_envelopes_are_rejected_outside_typed_maps() {
        for input in [
            r#"{"$sema.codec":2,"$sema.type":"tuple-key","$sema.value":[]}"#,
            r#"{"$sema.codec":2,"$sema.type":"enum-key","$sema.value":["Color","red",[]]}"#,
            r#"{"$sema.codec":2,"$sema.type":"sim-key","$sema.value":0.5}"#,
        ] {
            let error = parse(input).unwrap_err();
            assert!(error.contains("unknown Sema JSON codec type"), "{error}");
        }
    }

    #[test]
    fn typed_map_v2_has_stable_mixed_domain_wire_order() {
        let mut map = DictVal::new();
        for (key, value) in [
            (Value::str("s"), Value::str("s")),
            (Value::some(Value::Sim(0.25)), Value::str("e")),
            (Value::Float(f64::INFINITY), Value::str("+i")),
            (Value::None, Value::str("n")),
            (
                Value::parse_integer("9223372036854775808").unwrap(),
                Value::str("z"),
            ),
            (Value::Bool(true), Value::str("b")),
            (Value::Float(f64::NEG_INFINITY), Value::str("-i")),
            (
                Value::tuple(vec![Value::Int(2), Value::Bool(false)]),
                Value::str("t"),
            ),
            (
                Value::rational(BigInt::from(1), BigInt::from(2)).unwrap(),
                Value::str("q"),
            ),
        ] {
            map.try_insert(key, value).unwrap();
        }
        let golden = r#"{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["none"],"n"],[["bool",true],"b"],[["float","fff0000000000000"],"-i"],[["rational","1","2"],"q"],[["bigint","9223372036854775808"],"z"],[["float","7ff0000000000000"],"+i"],[["str","s"],"s"],[["tuple",[["int",2],["bool",false]]],"t"],[["enum","Option","Some",[["sim","3fd0000000000000"]]],"e"]]}"#;
        let encoded = try_to_json(&Value::Dict(Rc::new(RefCell::new(map)))).unwrap();
        assert_eq!(encoded, golden);
        assert_eq!(try_to_json(&parse(golden).unwrap()).unwrap(), golden);
    }

    #[test]
    fn custom_member_limits_cannot_bypass_dictionary_entry_limit() {
        let entries = crate::dict::MAX_DICT_ENTRIES + 1;
        let mut normal = String::from("{");
        let mut escaped = String::from(r#"{"$sema.codec":1,"$sema.type":"dict","$sema.value":["#);
        for index in 0..entries {
            if index > 0 {
                normal.push(',');
                escaped.push(',');
            }
            normal.push_str(&format!(r#""k{index}":0"#));
            escaped.push_str(&format!(r#"["k{index}",0]"#));
        }
        normal.push('}');
        escaped.push_str("]}");
        for input in [&normal, &escaped] {
            let error = parse_with_limits(
                input,
                JsonLimits {
                    bytes: input.len(),
                    depth: DEFAULT_LIMITS.depth,
                    members: entries * 4,
                    string_bytes: DEFAULT_LIMITS.string_bytes,
                },
            )
            .unwrap_err();
            assert!(error.contains("100000-entry limit"), "{error}");
        }
    }

    #[test]
    fn parser_limits_bytes_depth_members_and_decoded_string_bytes() {
        let limits = JsonLimits {
            bytes: 32,
            depth: 2,
            members: 3,
            string_bytes: 2,
        };
        assert!(parse_with_limits("[0,1,2]", limits).is_ok());
        assert!(parse_with_limits("[0,1,2,3]", limits).is_err());
        assert!(parse_with_limits("[[0]]", limits).is_ok());
        assert!(parse_with_limits("[[[0]]]", limits).is_err());
        assert!(parse_with_limits(r#""ab""#, limits).is_ok());
        assert!(parse_with_limits(r#""é""#, limits).is_ok());
        assert!(parse_with_limits(r#""€""#, limits).is_err());
        assert!(parse_with_limits(r#""\u0061\u0062""#, limits).is_ok());
        assert!(parse_with_limits(r#""abc""#, limits).is_err());
        assert!(parse_with_limits(&" ".repeat(33), limits).is_err());
    }

    #[test]
    fn encoder_rejects_cycles_but_accepts_shared_acyclic_values() {
        let cyclic = Value::list(Vec::new());
        let Value::List(items) = &cyclic else {
            unreachable!();
        };
        items.borrow_mut().push(cyclic.clone());
        assert_eq!(try_to_json(&cyclic), Err(JsonEncodeError::Cycle));

        let shared = Value::list(vec![Value::Int(7)]);
        let encoded = try_to_json(&Value::list(vec![shared.clone(), shared])).unwrap();
        assert_eq!(encoded, "[[7],[7]]");
    }

    #[test]
    fn encoder_enforces_bytes_depth_members_and_string_limits() {
        let limits = JsonLimits {
            bytes: 64,
            depth: 2,
            members: 3,
            string_bytes: 2,
        };
        assert!(try_to_json_with_limits(&Value::list(vec![Value::Int(0); 3]), limits).is_ok());
        assert!(matches!(
            try_to_json_with_limits(&Value::list(vec![Value::Int(0); 4]), limits),
            Err(JsonEncodeError::Members { limit: 3 })
        ));
        assert!(matches!(
            try_to_json_with_limits(
                &Value::list(vec![Value::list(vec![Value::list(vec![])])]),
                limits
            ),
            Err(JsonEncodeError::Depth { limit: 2 })
        ));
        assert!(matches!(
            try_to_json_with_limits(&Value::str("abc"), limits),
            Err(JsonEncodeError::StringBytes { limit: 2 })
        ));
        assert!(matches!(
            try_to_json_with_limits(&Value::str("ab"), JsonLimits { bytes: 3, ..limits }),
            Err(JsonEncodeError::Bytes { limit: 3 })
        ));
    }

    #[test]
    fn encoder_counts_codec_envelope_structure_against_limits() {
        let mut map = BTreeMap::new();
        map.insert("$sema.user".to_string(), Value::Int(1));
        let value = Value::dict(map);
        let exact = JsonLimits {
            bytes: 256,
            depth: 3,
            members: 6,
            string_bytes: 32,
        };
        let encoded = try_to_json_with_limits(&value, exact).unwrap();
        assert!(parse_with_limits(&encoded, exact).is_ok());
        assert!(matches!(
            try_to_json_with_limits(
                &value,
                JsonLimits {
                    members: 5,
                    ..exact
                }
            ),
            Err(JsonEncodeError::Members { limit: 5 })
        ));
        assert!(matches!(
            try_to_json_with_limits(&value, JsonLimits { depth: 2, ..exact }),
            Err(JsonEncodeError::Depth { limit: 2 })
        ));
    }

    #[test]
    fn encoder_rejects_runtime_objects_instead_of_stringifying_them() {
        for value in [
            Value::Builtin(Rc::<str>::from("print")),
            Value::Tensor(Rc::new(crate::value::TensorVal {
                shape: vec![1],
                data: crate::value::TensorData::F64(vec![1.0]),
            })),
        ] {
            assert!(matches!(
                try_to_json(&value),
                Err(JsonEncodeError::Unsupported { .. })
            ));
        }
    }
}

/// The `(magnitude, unit)` a quantity serializes as: its own unit when the
/// (12-digit rounded) magnitude reproduces the SI value exactly, otherwise
/// the SI value in the coherent SI spelling (scale 1), so decoding is exact.
fn quantity_codec_pair(value: &crate::domains::QuantityVal) -> (f64, String) {
    let unit = value.unit_text();
    if let Ok((scale, _)) = sema_core::units::resolve(&unit) {
        let magnitude = sema_core::units::round_magnitude(value.value_si() / scale);
        if magnitude * scale == value.value_si() {
            return (magnitude, unit);
        }
        let raw = value.value_si() / scale;
        if raw * scale == value.value_si() {
            return (raw, unit);
        }
    }
    (
        value.value_si(),
        sema_core::units::canonical_unit(value.dimensions()),
    )
}

#[cfg(test)]
mod durable_codec_tests {
    use super::*;
    use crate::value::{EnumVal, ErrorVal, StructVal};

    fn round_trip(value: &Value) -> Value {
        let encoded = try_to_durable_json(value).unwrap();
        let decoded = parse_durable(&encoded).unwrap();
        assert_eq!(try_to_durable_json(&decoded).unwrap(), encoded);
        decoded
    }

    #[test]
    fn recursively_tagged_values_do_not_collapse_public_json_shapes() {
        let tuple = Value::list(vec![Value::tuple(vec![Value::Int(1), Value::Int(2)])]);
        let list = Value::list(vec![Value::list(vec![Value::Int(1), Value::Int(2)])]);
        assert_eq!(try_to_json(&tuple).unwrap(), try_to_json(&list).unwrap());
        assert_ne!(
            try_to_durable_json(&tuple).unwrap(),
            try_to_durable_json(&list).unwrap()
        );
        let Value::List(decoded) = round_trip(&tuple) else {
            panic!("list kind lost")
        };
        assert!(matches!(&decoded.borrow()[0], Value::Tuple(_)));
        let fields = BTreeMap::from([("value".to_string(), tuple)]);
        let record = Value::Struct(Rc::new(StructVal {
            ty: "pkg.Record".to_string(),
            fields: RefCell::new(fields.clone()),
        }));
        let dict = Value::dict(fields);
        assert_eq!(try_to_json(&record).unwrap(), try_to_json(&dict).unwrap());
        assert_ne!(
            try_to_durable_json(&record).unwrap(),
            try_to_durable_json(&dict).unwrap()
        );
        assert!(matches!(round_trip(&record), Value::Struct(value) if value.ty == "pkg.Record"));
        for name in ["pkg.Left", "pkg.Right"] {
            let value = Value::Enum(Rc::new(EnumVal {
                enum_name: name.to_string(),
                variant: "Some".to_string(),
                payload: vec![list.clone()],
            }));
            assert!(
                matches!(round_trip(&value), Value::Enum(value) if value.enum_name == name && value.variant == "Some")
            );
            assert!(
                parse(&try_to_durable_json(&value).unwrap()).is_err(),
                "ordinary JSON must not forge an enum type"
            );
        }
    }

    #[test]
    fn exact_float_sim_embedding_error_and_quantity_metadata_round_trip() {
        for bits in [
            0,
            0x8000_0000_0000_0000,
            0x7ff0_0000_0000_0000,
            0xfff0_0000_0000_0000,
            0x7ff8_0000_0000_0001,
            0x7ff8_0000_0000_002a,
            1,
            0x3ff0_0000_0000_0001,
        ] {
            let value = f64::from_bits(bits);
            assert!(
                matches!(round_trip(&Value::Float(value)), Value::Float(result) if result.to_bits() == bits)
            );
            assert!(
                matches!(round_trip(&Value::Sim(value)), Value::Sim(result) if result.to_bits() == bits)
            );
            assert_ne!(
                try_to_durable_json(&Value::Float(value)).unwrap(),
                try_to_durable_json(&Value::Sim(value)).unwrap()
            );
        }
        let embedding =
            Value::Embedding(Rc::new(vec![-0.0, f64::from_bits(0x7ff8_0000_0000_002a)]));
        assert!(
            matches!(round_trip(&embedding), Value::Embedding(values) if values[0].to_bits() == (-0.0f64).to_bits() && values[1].to_bits() == 0x7ff8_0000_0000_002a)
        );
        let error = Value::Error(Rc::new(ErrorVal {
            kind: "TaskError".to_string(),
            message: "failed".to_string(),
            evidence: vec![Value::tuple(vec![Value::Sim(-0.0), Value::str("evidence")])],
            fields: vec![
                ("cause".to_string(), Value::error("Denied", "no authority")),
                (
                    "payload".to_string(),
                    Value::some(Value::list(vec![Value::Int(3)])),
                ),
            ],
        }));
        let Value::Error(decoded) = round_trip(&error) else {
            panic!("error kind lost")
        };
        assert_eq!(decoded.kind, "TaskError");
        assert!(matches!(&decoded.evidence[0], Value::Tuple(_)));
        assert!(matches!(&decoded.fields[0].1, Value::Error(cause) if cause.kind == "Denied"));
        let quantity = crate::domains::quantity(0.482, "mg").unwrap();
        let decoded = round_trip(&quantity);
        let before = crate::domains::as_quantity_val(&quantity).unwrap();
        let after = crate::domains::as_quantity_val(&decoded).unwrap();
        assert_eq!(before.value_si().to_bits(), after.value_si().to_bits());
        assert_eq!(before.dimensions(), after.dimensions());
        assert_eq!(before.unit, after.unit);
    }

    #[test]
    fn canonical_csr_survives_transport_with_exact_native_storage() {
        let matrix = sema_math::CsrMatrix::from_csr(
            2,
            3,
            vec![0, 2, 3],
            vec![0, 2, 1],
            vec![-0.0, 1.23456789012345e-300, -9.0],
        )
        .unwrap();
        let value = Value::SparseMatrix(Rc::new(matrix));
        let encoded = try_to_durable_json(&value).unwrap();
        assert!(
            parse(&encoded).is_err(),
            "ordinary JSON must not admit internal native tags"
        );
        let Value::SparseMatrix(decoded) = round_trip(&value) else {
            panic!("CSR native kind lost")
        };
        let Value::SparseMatrix(original) = value else {
            unreachable!()
        };
        assert_eq!(decoded.rows(), original.rows());
        assert_eq!(decoded.cols(), original.cols());
        assert_eq!(decoded.indptr(), original.indptr());
        assert_eq!(decoded.indices(), original.indices());
        assert_eq!(
            decoded
                .values()
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>(),
            original
                .values()
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        );
        assert!(
            sema_math::CsrMatrix::from_csr(1, 2, vec![0, 2], vec![1, 0], vec![1.0, 2.0]).is_err()
        );
        assert!(
            sema_math::CsrMatrix::from_csr(1, 2, vec![0, 3], vec![0, 1], vec![1.0, 2.0]).is_err()
        );
    }

    #[test]
    fn durable_values_remain_bounded_and_cycles_fail_closed() {
        let value = Value::list(Vec::new());
        let Value::List(values) = &value else {
            unreachable!()
        };
        values.borrow_mut().push(value.clone());
        assert_eq!(try_to_durable_json(&value), Err(JsonEncodeError::Cycle));
        let mut value = Value::None;
        for _ in 0..DEFAULT_LIMITS.depth {
            value = Value::tuple(vec![value]);
        }
        assert!(matches!(
            try_to_durable_json(&value),
            Err(JsonEncodeError::Depth { .. })
        ));
    }
}

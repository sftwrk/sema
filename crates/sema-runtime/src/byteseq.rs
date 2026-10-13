//! The `bytes` sequence value (LANGUAGE.md §3.1 "Bytes", D163): construction
//! from explicit byte sequences, the one text encoding (UTF-8), and rendering.
//! Indexing, slicing, iteration, membership and `+` live beside the list/str
//! arms they mirror in `interp.rs`, which the bytecode VM shares.

use std::fmt::Write as _;
use std::rc::Rc;

use crate::value::Value;

/// A failed conversion: the runtime error kind and its message.
pub(crate) type ByteError = (&'static str, String);

/// Values of at most this many bytes render as their constructor call; longer
/// ones render as the `bytes<N bytes>` summary.
const MAX_RENDERED_BYTES: usize = 32;

/// The bytes of an explicit byte sequence: a `bytes` value (shared — bytes are
/// immutable) or a list/tuple of ints in 0..=255. Text is refused: it has no
/// bytes until it is encoded, and the encoding is the caller's to name.
pub(crate) fn from_value(value: &Value, what: &str) -> Result<Rc<Vec<u8>>, ByteError> {
    match value {
        Value::Bytes(bytes) => Ok(Rc::clone(bytes)),
        Value::List(items) => from_ints(&items.borrow(), what).map(Rc::new),
        Value::Tuple(items) => from_ints(&items[..], what).map(Rc::new),
        Value::Str(_) => Err((
            "TypeError",
            format!(
                "{what} does not take str: text has no bytes until it is encoded — use text.encode(\"utf-8\")"
            ),
        )),
        other => Err((
            "TypeError",
            format!(
                "{what} expects bytes or a list of ints in 0..=255, got {}",
                other.type_name()
            ),
        )),
    }
}

fn from_ints(items: &[Value], what: &str) -> Result<Vec<u8>, ByteError> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| match item {
            Value::Int(value) => u8::try_from(*value).map_err(|_| {
                (
                    "ValueError",
                    format!("{what} element {index} is {value}, outside 0..=255"),
                )
            }),
            Value::BigInt(value) => Err((
                "ValueError",
                format!("{what} element {index} is {value}, outside 0..=255"),
            )),
            other => Err((
                "TypeError",
                format!(
                    "{what} element {index} must be an int in 0..=255, got {}",
                    other.type_name()
                ),
            )),
        })
        .collect()
}

/// Validate the `encoding` argument of `str.encode` / `bytes.decode`: one
/// optional positional or `encoding=` keyword naming UTF-8 (Python's spellings
/// `utf-8`/`utf8`/`utf_8`, any case). Every other encoding is a loud
/// `ValueError` — never a silent reinterpretation of the text.
pub(crate) fn check_encoding(
    method: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
) -> Result<(), ByteError> {
    if let Some((name, _)) = kwargs.iter().find(|(name, _)| name != "encoding") {
        return Err((
            "TypeError",
            format!("{method} got an unexpected keyword argument '{name}'"),
        ));
    }
    let keyword = kwargs.iter().find(|(name, _)| name == "encoding");
    let encoding = match (args, keyword) {
        ([], None) => return Ok(()),
        ([encoding], None) | ([], Some((_, encoding))) => encoding,
        _ => {
            return Err((
                "TypeError",
                format!("{method} takes at most one argument, the encoding"),
            ))
        }
    };
    let Value::Str(name) = encoding else {
        return Err((
            "TypeError",
            format!(
                "{method} encoding must be str, got {}",
                encoding.type_name()
            ),
        ));
    };
    match name.to_ascii_lowercase().replace('_', "-").as_str() {
        "utf-8" | "utf8" => Ok(()),
        _ => Err((
            "ValueError",
            format!("{method}: unsupported encoding '{name}' (only \"utf-8\" is supported)"),
        )),
    }
}

/// `bytes.decode()`: the UTF-8 text these bytes encode, or a `ValueError`
/// naming the first invalid byte offset.
pub(crate) fn decode_utf8(bytes: &[u8]) -> Result<Value, ByteError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(Value::str(text.to_string())),
        Err(error) => Err((
            "ValueError",
            format!(
                "bytes.decode: invalid UTF-8 at byte offset {}",
                error.valid_up_to()
            ),
        )),
    }
}

/// Display/repr: a short value renders as the constructor call that rebuilds
/// it (`bytes([0, 1, 255])`); a long one as the `bytes<N bytes>` summary, so
/// printing a binary frame never floods the console.
pub(crate) fn render(bytes: &[u8]) -> String {
    if bytes.len() > MAX_RENDERED_BYTES {
        return format!("bytes<{} bytes>", bytes.len());
    }
    let mut out = String::from("bytes([");
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{byte}");
    }
    out.push_str("])");
    out
}

//! External JSON/model/bridge boundaries reject malformed typed values instead
//! of manufacturing zero, false, empty-list, or missing-field defaults.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::{DictVal, Value};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("external-coercion")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "struct Packet:\n    count: int\n    enabled: bool\n    labels: list[str]\n\nenum Color:\n    red\n    blue\n\ndef value(packet: Packet) -> int !{}:\n    return packet.count\n\ndef dict_value(value: dict[str, int]) -> int !{}:\n    return len(value)\n\ndef typed_dict_value(value: dict[int, str]) -> str !{}:\n    return value[1]\n\ndef enum_dict_value(value: dict[Color, int]) -> int !{}:\n    return len(value)\n\ndef tuple_value(value: (int, int)) -> int !{}:\n    return value[0] + value[1]\n\ndef none_value(value: None) -> int !{}:\n    return 1\n\ndef unknown_value(value: Typo) -> int !{}:\n    return 1\n\ndef tensor_value(value: Tensor) -> int !{}:\n    return 1\n\ndef f16_value(value: f16) -> int !{}:\n    return 1\n",
    )
    .unwrap();
    root
}

fn reject(input: &str) -> String {
    call("value", input).unwrap_err()
}

fn call(function: &str, input: &str) -> Result<String, String> {
    let root = project();
    let mut session = sema_runtime::Session::load(&root).unwrap();
    session
        .call_json("main", function, input)
        .map(|call| call.value_json)
}

fn typed_map(entries: Vec<(Value, Value)>) -> String {
    let mut map = DictVal::new();
    for (key, value) in entries {
        map.try_insert(key, value).unwrap();
    }
    sema_runtime::encode_json(&Value::Dict(Rc::new(RefCell::new(map)))).unwrap()
}

#[test]
fn incompatible_values_never_become_zero_false_or_empty() {
    let error = reject(r#"{"count":"not-an-int","enabled":true,"labels":[]}"#);
    assert!(error.contains("exact integral int"), "{error}");

    let error = reject(r#"{"count":1,"enabled":"yes","labels":[]}"#);
    assert!(error.contains("expected bool"), "{error}");

    let error = reject(r#"{"count":1,"enabled":true,"labels":"oops"}"#);
    assert!(error.contains("expected list"), "{error}");
}

#[test]
fn missing_and_unknown_struct_fields_fail_closed() {
    let error = reject(r#"{"count":1,"enabled":true}"#);
    assert!(error.contains("missing required field `labels`"), "{error}");

    let error = reject(r#"{"count":1,"enabled":true,"labels":[],"typo":7}"#);
    assert!(error.contains("unknown field `typo`"), "{error}");
}

#[test]
fn structural_types_are_recursive_and_unknown_domains_fail_closed() {
    assert_eq!(call("dict_value", r#"{"a":1,"b":2}"#).unwrap(), "2");
    let error = call("dict_value", r#"{"a":"wrong"}"#).unwrap_err();
    assert!(error.contains("exact integral int"), "{error}");
    let error = call("dict_value", r#""attacker""#).unwrap_err();
    assert!(error.contains("expected dict"), "{error}");

    assert_eq!(call("tuple_value", "[19,23]").unwrap(), "42");
    let error = call("tuple_value", "[1]").unwrap_err();
    assert!(error.contains("tuple of length 2"), "{error}");
    let error = call("tuple_value", r#""attacker""#).unwrap_err();
    assert!(error.contains("expected tuple"), "{error}");

    assert_eq!(call("none_value", "null").unwrap(), "1");
    for (function, input, expected) in [
        ("none_value", "0", "expected None"),
        (
            "unknown_value",
            "0",
            "unsupported foreign return type `Typo`",
        ),
        ("tensor_value", r#""attacker""#, "expected Tensor"),
        ("f16_value", "1.0", "explicit f16 rounding"),
    ] {
        let error = call(function, input).unwrap_err();
        assert!(error.contains(expected), "{function}: {error}");
    }
    assert_eq!(call("tensor_value", "[1,2]").unwrap(), "1");
}

#[test]
fn session_accepts_v2_typed_maps_and_rejects_enum_forgery_or_collisions() {
    let input = typed_map(vec![(Value::Int(1), Value::str("one"))]);
    assert_eq!(call("typed_dict_value", &input).unwrap(), r#""one""#);

    let invalid_variant = typed_map(vec![(
        Value::enum_val("Color", "green", Vec::new()),
        Value::Int(1),
    )]);
    let error = call("enum_dict_value", &invalid_variant).unwrap_err();
    assert!(error.contains("expected a valid Color variant"), "{error}");

    let invalid_payload = typed_map(vec![(
        Value::enum_val("Color", "red", vec![Value::Int(1)]),
        Value::Int(1),
    )]);
    let error = call("enum_dict_value", &invalid_payload).unwrap_err();
    assert!(error.contains("expected a valid Color variant"), "{error}");

    let collision = typed_map(vec![
        (Value::str("red"), Value::Int(1)),
        (Value::enum_val("Color", "red", Vec::new()), Value::Int(2)),
    ]);
    let error = call("enum_dict_value", &collision).unwrap_err();
    assert!(error.contains("collision after type coercion"), "{error}");
}

//! Option annotations preserve canonical variants and recursively validate payloads.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::{DictVal, Value};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("option-return-coercion")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn option_map_session() -> sema_runtime::Session {
    sema_runtime::Session::load(&project(
        "def size(value: dict[Option[int], int]) -> int !{}:\n    return len(value)\n",
    ))
    .unwrap()
}

/// JSON for the one-entry map `{value: 1}`; panics when the fixture cannot be built.
fn option_key_map(value: Value) -> String {
    let mut map = DictVal::new();
    map.try_insert(value, Value::Int(1)).unwrap();
    sema_runtime::encode_json(&Value::Dict(Rc::new(RefCell::new(map)))).unwrap()
}

fn call_option_key(value: Value) -> Result<String, String> {
    let encoded = option_key_map(value);
    option_map_session()
        .call_json("main", "size", &encoded)
        .map(|call| call.value_json)
}

#[test]
fn option_some_none_and_raw_lift_are_canonical() {
    let root = project(
        "def some_value() -> Option[int] !{}:\n    return Some(7)\n\ndef none_value() -> Option[int] !{}:\n    return None\n\ndef lifted_value() -> Option[int] !{}:\n    return 9\n\ndef main() -> any !{}:\n    return (some_value(), none_value(), lifted_value())\n",
    );
    for vm in [false, true] {
        let value = sema_runtime::run_project_vm(&root, vm)
            .unwrap_or_else(|error| panic!("vm={vm}: {error}"))
            .main_result
            .display();
        assert_eq!(value, "(Some(7), None, Some(9))", "vm={vm}");
    }
}

#[test]
fn malformed_option_enums_and_payloads_fail_closed() {
    for malformed in [
        Value::enum_val("Option", "Some", Vec::new()),
        Value::enum_val("Option", "Some", vec![Value::Int(1), Value::Int(2)]),
        Value::enum_val("Option", "None", Vec::new()),
        Value::enum_val("Option", "Bogus", vec![Value::Int(1)]),
    ] {
        let error = call_option_key(malformed).unwrap_err();
        assert!(error.contains("exactly one payload or None"), "{error}");
    }

    let error = call_option_key(Value::some(Value::str("not-an-int"))).unwrap_err();
    assert!(error.contains("exact integral int"), "{error}");
}

#[test]
fn parallel_find_returns_option_struct_in_both_engines() {
    let root = project(
        "struct Row:\n    id: int\n\ndef first(rows: list[Row]) -> Option[Row] !{}:\n    return parallel rows find row => row.id == 2 ordered\n\ndef main() -> any !{}:\n    hit = first([Row(id=1), Row(id=2), Row(id=3)])\n    miss = first([Row(id=1), Row(id=3)])\n    return (hit, miss)\n",
    );
    for vm in [false, true] {
        let value = sema_runtime::run_project_vm(&root, vm)
            .unwrap_or_else(|error| panic!("vm={vm}: {error}"))
            .main_result
            .display();
        assert_eq!(value, "(Some(Row(id=2)), None)", "vm={vm}");
    }
}

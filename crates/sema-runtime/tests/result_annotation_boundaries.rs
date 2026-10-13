//! Native Result annotations validate selected payloads without detaching owners.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use sema_runtime::{DictVal, Value};

mod common;

fn project(source: &str) -> PathBuf {
    let root = common::fixture_root("result-annotation-boundaries");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn payload<'a>(value: &'a Value, variant: &str) -> &'a Value {
    let Value::Enum(result) = value else {
        panic!("expected native Result")
    };
    assert_eq!(result.enum_name, "Result");
    assert_eq!(result.variant, variant);
    assert_eq!(result.payload.len(), 1);
    &result.payload[0]
}

fn assert_rows(value: &Value, expected: &[i64]) {
    let Value::List(rows) = value else {
        panic!("expected rows")
    };
    let rows = rows.borrow();
    assert_eq!(rows.len(), expected.len());
    for (row, expected) in rows.iter().zip(expected) {
        let Value::Tuple(items) = row else {
            panic!("expected tuple row")
        };
        assert_eq!(items.len(), 1);
        assert!(matches!(&items[0], Value::Int(value) if value == expected));
    }
}

#[test]
fn direct_arguments_and_returns_coerce_only_the_selected_arm() {
    let root = project(
        r#"
def forward(value: Result[float,str]) -> Result[float,str] !{}:
    return value
def produce() -> Result[float,str] !{}:
    return Ok(1)
def failed() -> Result[str,float] !{}:
    return Err(2)
def main() -> any !{}:
    return (forward(Ok(1)),produce(),failed())
"#,
    );
    for vm in [false, true] {
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        if vm {
            assert!(outcome
                .execution_coverage
                .functions
                .iter()
                .any(|function| function.function == "forward" && function.bytecode_calls > 0));
        }
        let Value::Tuple(values) = outcome.main_result else {
            panic!("expected tuple")
        };
        assert!(matches!(payload(&values[0], "Ok"), Value::Float(value) if *value == 1.0));
        assert!(matches!(payload(&values[1], "Ok"), Value::Float(value) if *value == 1.0));
        assert!(matches!(payload(&values[2], "Err"), Value::Float(value) if *value == 2.0));
    }
}

#[test]
fn nested_struct_option_dict_and_declared_enum_results_are_validated() {
    let root = project(
        r#"
enum Failure:
    unavailable
struct Evidence:
    sites: list[int]
    bound: interval
struct Certificate:
    extrema: Result[Evidence,Failure]
enum Envelope:
    Entry(value: Result[float,str])
def success() -> Certificate !{}:
    return Certificate(extrema=Ok(Evidence(sites=[2,3],bound=interval(-1.0,1.0))))
def failure() -> Certificate !{}:
    return Certificate(extrema=Err(Failure.unavailable))
def forward(value: Certificate) -> Certificate !{}:
    return value
def nested(values: dict[str,Result[Option[float],str]], optional: Option[Result[float,str]], envelope: Envelope) -> any !{}:
    return (values,optional,envelope)
def main() -> any !{}:
    return (forward(success()),forward(failure()),nested({"value":Ok(Some(3))},Some(Ok(4)),Envelope.Entry(Ok(5))))
"#,
    );
    for vm in [false, true] {
        let Value::Tuple(values) = sema_runtime::run_project_vm(&root, vm).unwrap().main_result
        else {
            panic!("expected tuple")
        };
        let Value::Struct(success) = &values[0] else {
            panic!("expected certificate")
        };
        let fields = success.fields.borrow();
        let Value::Struct(evidence) = payload(fields.get("extrema").unwrap(), "Ok") else {
            panic!("expected evidence")
        };
        let evidence_fields = evidence.fields.borrow();
        let Value::List(sites) = evidence_fields.get("sites").unwrap() else {
            panic!("expected sites")
        };
        let sites = sites.borrow();
        assert!(matches!(sites.as_slice(), [Value::Int(2), Value::Int(3)]));
        let Value::Struct(failure) = &values[1] else {
            panic!("expected certificate")
        };
        assert!(
            matches!(payload(failure.fields.borrow().get("extrema").unwrap(), "Err"), Value::Enum(error) if error.enum_name == "Failure" && error.variant == "unavailable")
        );
        let Value::Tuple(nested) = &values[2] else {
            panic!("expected nested tuple")
        };
        let Value::Dict(map) = &nested[0] else {
            panic!("expected dict")
        };
        let map = map.borrow();
        let selected = map.get("value").unwrap();
        let Value::Enum(option) = payload(selected, "Ok") else {
            panic!("expected Some")
        };
        assert!(matches!(&option.payload[0], Value::Float(value) if *value == 3.0));
        let Value::Enum(optional) = &nested[1] else {
            panic!("expected Some")
        };
        assert!(
            matches!(payload(&optional.payload[0], "Ok"), Value::Float(value) if *value == 4.0)
        );
        let Value::Enum(envelope) = &nested[2] else {
            panic!("expected declared enum")
        };
        assert!(
            matches!(payload(&envelope.payload[0], "Ok"), Value::Float(value) if *value == 5.0)
        );
    }
}

#[test]
fn unchanged_result_wrappers_preserve_outer_owners_and_nested_tuple_mutations() {
    let root = project(
        r#"
struct Payload:
    rows: list[tuple[int]]
struct Certificate:
    value: Result[Payload,Payload]
def forward(value: Result[Payload,Payload]) -> Result[Payload,Payload] !{}:
    return value
def echo(values: list[Certificate]) -> list[Certificate] !{}:
    return values
def append(values: list[Certificate], value: Certificate) -> None !{}:
    values.append(value)
def touch(value: Result[Payload,Payload]) -> None !{}:
    match value:
        case Ok(data):
            data.rows.append((7,))
        case Err(data):
            data.rows.append((8,))
def replace(value: Certificate) -> None !{}:
    value.value = Err(Payload(rows=[(9,)]))
def main() -> any !{}:
    first_payload = Payload(rows=[(1,)])
    second_payload = Payload(rows=[(2,)])
    first = Certificate(value=Ok(first_payload))
    second = Certificate(value=Err(second_payload))
    original = [first]
    echoed = echo(original)
    append(echoed,second)
    touch(forward(first.value))
    touch(forward(second.value))
    replace(first)
    return (original,echoed,first,first_payload.rows,second_payload.rows)
"#,
    );
    for vm in [false, true] {
        let Value::Tuple(values) = sema_runtime::run_project_vm(&root, vm).unwrap().main_result
        else {
            panic!("expected tuple")
        };
        let (Value::List(original), Value::List(echoed), Value::Struct(first)) =
            (&values[0], &values[1], &values[2])
        else {
            panic!("expected owners")
        };
        assert!(Rc::ptr_eq(original, echoed));
        assert_eq!(original.borrow().len(), 2);
        assert!(matches!(&original.borrow()[0], Value::Struct(value) if Rc::ptr_eq(value, first)));
        let fields = first.fields.borrow();
        let Value::Struct(replacement) = payload(fields.get("value").unwrap(), "Err") else {
            panic!("expected replacement")
        };
        assert_rows(replacement.fields.borrow().get("rows").unwrap(), &[9]);
        assert_rows(&values[3], &[1, 7]);
        assert_rows(&values[4], &[2, 8]);
    }
}

#[test]
fn genuine_tuple_payload_conversion_detaches_only_the_changed_value() {
    for (variant, annotation) in [
        ("Ok", "Result[tuple[float],str]"),
        ("Err", "Result[str,tuple[float]]"),
    ] {
        let source = format!(
            "def convert(values: list[{annotation}]) -> list[{annotation}] !{{}}:\n    values.append({variant}((2.0,)))\n    return values\ndef main() -> any !{{}}:\n    original = [{variant}((1,))]\n    converted = convert(original)\n    return (original,converted)\n"
        );
        let root = project(&source);
        for vm in [false, true] {
            let Value::Tuple(values) = sema_runtime::run_project_vm(&root, vm).unwrap().main_result
            else {
                panic!("expected tuple")
            };
            let (Value::List(original), Value::List(converted)) = (&values[0], &values[1]) else {
                panic!("expected lists")
            };
            assert!(!Rc::ptr_eq(original, converted));
            let original = original.borrow();
            let converted = converted.borrow();
            assert_eq!(original.len(), 1);
            assert_eq!(converted.len(), 2);
            let Value::Tuple(before) = payload(&original[0], variant) else {
                panic!("expected tuple")
            };
            let Value::Tuple(after) = payload(&converted[0], variant) else {
                panic!("expected tuple")
            };
            assert!(matches!(&before[0], Value::Int(1)));
            assert!(matches!(&after[0], Value::Float(value) if *value == 1.0));
        }
    }
}

#[test]
fn immutable_bytes_and_opaque_any_payloads_do_not_detach_result_owners() {
    for (annotation, expression) in [("bytes", "bytes([1,2])"), ("any", "len")] {
        let source = format!(
            "def echo(values: list[Result[{annotation},str]]) -> list[Result[{annotation},str]] !{{}}:\n    return values\ndef main() -> any !{{}}:\n    original = [Ok({expression})]\n    echoed = echo(original)\n    echoed.append(Err(\"added\"))\n    return (original,echoed)\n"
        );
        let root = project(&source);
        for vm in [false, true] {
            let Value::Tuple(values) = sema_runtime::run_project_vm(&root, vm).unwrap().main_result
            else {
                panic!("expected tuple")
            };
            let (Value::List(original), Value::List(echoed)) = (&values[0], &values[1]) else {
                panic!("expected lists")
            };
            assert!(Rc::ptr_eq(original, echoed));
            assert_eq!(original.borrow().len(), 2);
        }
    }
}

fn native_key_expression(value: Value) -> String {
    let mut map = DictVal::new();
    map.try_insert(value, Value::Int(0)).unwrap();
    let encoded = sema_runtime::encode_json(&Value::Dict(Rc::new(RefCell::new(map)))).unwrap();
    format!(
        "json.decode({}).keys()[0]",
        serde_json::to_string(&encoded).unwrap()
    )
}

#[test]
fn invalid_native_shapes_payloads_and_annotation_arities_fail_at_the_boundary() {
    let malformed = [
        Value::enum_val("Result", "Ok", vec![]),
        Value::enum_val("Result", "Err", vec![]),
        Value::enum_val("Result", "Ok", vec![Value::Int(1), Value::Int(2)]),
        Value::enum_val("Result", "Err", vec![Value::str("a"), Value::str("b")]),
        Value::enum_val("Result", "Bogus", vec![Value::Int(1)]),
        Value::enum_val("Other", "Ok", vec![Value::Int(1)]),
        Value::some(Value::Int(1)),
        Value::ok(Value::str("wrong")),
        Value::err(Value::Int(7)),
    ];
    let mut expressions = malformed
        .into_iter()
        .map(native_key_expression)
        .collect::<Vec<_>>();
    expressions.extend(
        ["None", "7", "\"Ok\"", "[1]", "{\"Ok\":[1]}"]
            .into_iter()
            .map(str::to_string),
    );
    for expression in expressions {
        let argument = format!("def consume(value: Result[int,str]) -> int !{{}}:\n    return 17\ndef main() -> int !{{}}:\n    return consume({expression})\n");
        let returned = format!("def produce() -> Result[int,str] !{{}}:\n    return {expression}\ndef main() -> any !{{}}:\n    return produce()\n");
        for source in [argument, returned] {
            let root = project(&source);
            for vm in [false, true] {
                let error = sema_runtime::run_project_vm(&root, vm)
                    .err()
                    .expect("invalid native Result must fail");
                assert!(error.contains("TypeError"), "{error}");
            }
        }
    }
    for annotation in ["Result", "Result[int]", "Result[int,str,bool]"] {
        let root = project(&format!("def consume(value: {annotation}) -> int !{{}}:\n    return 17\ndef main() -> int !{{}}:\n    return consume(Ok(1))\n"));
        for vm in [false, true] {
            let error = sema_runtime::run_project_vm(&root, vm)
                .err()
                .expect("malformed annotation must fail");
            assert!(error.contains("TypeError"), "{error}");
        }
    }
}

#[test]
fn ordinary_json_does_not_gain_an_implicit_result_codec() {
    let root = project("def consume(value: Result[int,str]) -> int !{}:\n    return 17\n");
    let mut session = sema_runtime::Session::load(&root).unwrap();
    for input in [
        "{\"Ok\":[7]}",
        "{\"Err\":[\"problem\"]}",
        "7",
        "null",
        "\"Ok\"",
    ] {
        assert!(
            session.call_json("main", "consume", input).is_err(),
            "input={input}"
        );
    }
}

#[test]
fn generic_nominal_result_payloads_keep_the_existing_unresolved_type_policy() {
    for (declaration, value) in [
        ("struct Box[T]:\n    value: T\n", "Box(value=1)"),
        ("enum Box[T]:\n    Entry(value: T)\n", "Box.Entry(1)"),
    ] {
        let source = format!("{declaration}def forward[T](value: Result[Box[T],str]) -> Result[Box[T],str] !{{}}:\n    return value\ndef main() -> any !{{}}:\n    return forward(Ok({value}))\n");
        let root = project(&source);
        for vm in [false, true] {
            let value = sema_runtime::run_project_vm(&root, vm).unwrap().main_result;
            match payload(&value, "Ok") {
                Value::Struct(record) => assert!(matches!(
                    record.fields.borrow().get("value"),
                    Some(Value::Int(1))
                )),
                Value::Enum(record) => {
                    assert!(matches!(record.payload.as_slice(), [Value::Int(1)]))
                }
                _ => panic!("expected retained nominal payload"),
            }
        }
    }
}

#[test]
fn annotated_local_bindings_convert_result_payloads_in_bytecode() {
    let root = project(
        r#"
def local() -> any !{}:
    value: Result[float,str] = Ok(1)
    return value
def main() -> any !{}:
    return local()
"#,
    );
    for vm in [false, true] {
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        if vm {
            assert!(outcome
                .execution_coverage
                .functions
                .iter()
                .any(|function| function.function == "local" && function.bytecode_calls > 0));
        }
        assert!(
            matches!(payload(&outcome.main_result, "Ok"), Value::Float(value) if *value == 1.0)
        );
    }
}

#[test]
fn invalid_annotated_values_fail_before_following_side_effects() {
    for vm in [false, true] {
        let root = project(
            r#"
def main() -> any !{fs.write}:
    value: Result[int,str] = 7
    fs.write("after-binding.txt","unexpected")
    return value
"#,
        );
        let error = sema_runtime::run_project_vm(&root, vm)
            .err()
            .expect("invalid binding must fail");
        assert!(error.contains("TypeError"), "{error}");
        assert!(!root.join("after-binding.txt").exists());
    }
}

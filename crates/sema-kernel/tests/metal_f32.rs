//! Explicit approximate GPU lane: opt-in live-device comparisons and hermetic
//! failure boundaries. These tests do not claim f64 equivalence or GPU presence
//! on a hosted runner. Run the ignored lane explicitly on a qualified Metal host.

use std::rc::Rc;

use sema_core::{ast::DeclKind, parser};
use sema_kernel::ir::{Fn1, Node};
use sema_kernel::{metal_f32, KernelError};

fn program(source: &str) -> sema_kernel::ir::Program {
    let module = parser::parse(source).expect("valid test equation");
    let DeclKind::Equation(definition) = &module.decls[0].kind else {
        panic!("equation fixture");
    };
    metal_f32::lower(&Rc::new((**definition).clone()), &|_| None).expect("bounded lowering")
}

#[test]
fn invalid_input_shape_and_nonfinite_values_reject_before_device_work() {
    let equation = program("equation f(x: f64) -> f64:\n    return x + 1.0\n");
    assert!(matches!(
        metal_f32::execute(&equation, &[], 0),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        metal_f32::execute(&equation, &[1.0], 2),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        metal_f32::execute(&equation, &[f32::NAN], 1),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        metal_f32::execute(&equation, &[1.0], usize::MAX),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn unavailable_intrinsics_and_unrepresentable_constants_fail_explicitly() {
    let special = program("equation f(x: f64) -> f64:\n    return gamma(x)\n");
    assert!(matches!(
        metal_f32::source(&special),
        Err(KernelError::Codegen { .. })
    ));
    let overflow = program("equation f(x: f64) -> f64:\n    return x + 1e100\n");
    assert!(matches!(
        metal_f32::source(&overflow),
        Err(KernelError::Codegen { .. })
    ));
}

#[test]
fn malformed_ir_cannot_read_outside_a_batch_row() {
    let mut equation = program("equation f(x: f64) -> f64:\n    return x + 1.0\n");
    equation.nodes[0] = sema_kernel::ir::Node::Scalar(10);
    assert!(matches!(
        metal_f32::execute(&equation, &[1.0], 1),
        Err(KernelError::Codegen { .. })
    ));
}

#[test]
fn repeated_inline_expansion_stops_at_the_lowering_work_bound() {
    let mut source = String::from("equation f(x: f64) -> f64:\n    g0(y) := y + 1.0\n");
    for depth in 1..24 {
        source.push_str(&format!(
            "    g{depth}(y) := g{}(y) + g{}(y)\n",
            depth - 1,
            depth - 1
        ));
    }
    source.push_str("    return g23(x)\n");
    let module = parser::parse(&source).expect("valid bounded-size source");
    let DeclKind::Equation(definition) = &module.decls[0].kind else {
        panic!("equation fixture");
    };
    assert!(matches!(
        metal_f32::lower(&Rc::new((**definition).clone()), &|_| None),
        Err(KernelError::Unsupported { .. })
    ));
}

#[test]
#[ignore = "requires an actual qualified macOS Metal device; no CPU fallback"]
fn live_metal_batch_preserves_rows_rounding_and_buffer_reuse() {
    let equation = program(
        "equation f(x: f64, y: f64) -> Vec[f64]:\n    return [x * y + 1.0, sin(x), x - y]\n",
    );
    let rows = 257;
    let input = (0..rows)
        .flat_map(|index| [index as f32 / 256.0 - 0.5, 0.25])
        .collect::<Vec<_>>();
    let result = metal_f32::execute(&equation, &input, rows).expect("real Metal dispatch");
    assert_eq!(result.columns, 3);
    assert_eq!(result.values.len(), rows * 3);
    for (arguments, output) in input.chunks_exact(2).zip(result.values.chunks_exact(3)) {
        assert_eq!(output[0], arguments[0] * arguments[1] + 1.0);
        assert!((output[1] - arguments[0].sin()).abs() <= 8.0 * f32::EPSILON);
        assert_eq!(output[2], arguments[0] - arguments[1]);
    }
    let repeated = metal_f32::execute(&equation, &[2.0, 3.0], 1).expect("reused buffers");
    assert_eq!(repeated.values[0], 7.0);
    assert_eq!(repeated.values[2], -1.0);
    assert_eq!(repeated.buffer_bytes, result.buffer_bytes);
    let no_fusion = program("equation f(x: f64, y: f64) -> f64:\n    return x * y - 1.0\n");
    let rounded = metal_f32::execute(&no_fusion, &[1.0 + f32::EPSILON, 1.0 - f32::EPSILON], 1)
        .expect("unfused f32 expression");
    assert_eq!(rounded.values, [0.0]);
    println!(
        "device={} rows={} buffer_bytes={} allocated_bytes={} wall_seconds={}",
        result.device,
        rows,
        result.buffer_bytes,
        result.device_allocated_bytes,
        result.wall_seconds
    );
}

#[test]
#[ignore = "requires an actual qualified macOS Metal device; no CPU fallback"]
fn live_invalid_intrinsic_cannot_borrow_a_cached_pipeline() {
    let mut valid = program("equation f(x: f64) -> f64:\n    return sin(x)\n");
    let sine = Fn1 {
        name: "sin",
        f: f64::sin,
    };
    valid.nodes = vec![Node::Scalar(0), Node::Call1(sine, 0), Node::Call1(sine, 0)];
    valid.outputs = vec![1];
    let mut malformed = valid.clone();
    malformed.nodes = vec![
        Node::Scalar(0),
        Node::Call1(
            Fn1 {
                name: "sin 0\ncall1 sin",
                f: f64::sin,
            },
            0,
        ),
    ];
    // This previously collided because descriptor text can contain delimiters.
    assert_eq!(valid.semantic_hash(), malformed.semantic_hash());
    let accepted = metal_f32::execute(&valid, &[0.25], 1).expect("real cached sine");
    assert!((accepted.values[0] - 0.25_f32.sin()).abs() <= 8.0 * f32::EPSILON);
    assert!(matches!(
        metal_f32::execute(&malformed, &[0.25], 1),
        Err(KernelError::Codegen { .. })
    ));
}

#[test]
#[ignore = "requires an actual qualified macOS Metal device; no CPU fallback"]
fn live_nested_unused_aggregates_share_storage_without_exponential_expansion() {
    let mut source = String::from("equation f(x: f64) -> f64:\n    a0 := [x,x]\n");
    for depth in 1..48 {
        source.push_str(&format!(
            "    a{depth} := [a{},a{}]\n",
            depth - 1,
            depth - 1
        ));
    }
    source.push_str("    return x\n");
    let result =
        metal_f32::execute(&program(&source), &[0.75], 1).expect("bounded shared aggregates");
    assert_eq!(result.values, [0.75]);
}

#[test]
#[ignore = "requires an actual qualified macOS Metal device; no CPU fallback"]
fn live_metal_nonfinite_output_is_a_visible_failure() {
    let equation = program("equation f(x: f64) -> f64:\n    return 1.0 / (x - x)\n");
    assert!(matches!(
        metal_f32::execute(&equation, &[1.0], 1),
        Err(KernelError::Backend { .. })
    ));
}

//! Bounded geometry, sphere-manifold, and simplicial-topology parity across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-geometry-topology")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn program(body: &str) -> String {
    format!(
        "equation scalar_field(point) -> any:\n    return point[0]^2 + point[1]^2 + point[2]^2\n\nequation vector_field(point) -> any:\n    return [0 - point[1], point[0], point[2]]\n\nequation solve() -> any:\n    return ({body})\n\ndef main() -> any !{{}}:\n    return solve()\n"
    )
}

#[test]
fn geometry_manifold_and_topology_results_cross_both_engines() {
    let source = program(
        "distance([0.0, 0.0], [3.0, 4.0]), angle([1.0, 0.0], [0.0, 1.0]), geodesic([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0, 4), coordinate_transform([[0.0, -1.0], [1.0, 0.0]], [2.0, 3.0], [1.0, -1.0]), field.gradient(scalar_field, [1.0, 2.0, 3.0], 0.0001), divergence(vector_field, [1.0, 2.0, 3.0], 0.0001), curl(vector_field, [1.0, 2.0, 3.0], 0.0001), laplacian(scalar_field, [1.0, 2.0, 3.0], 0.0001), convex_hull([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]]), affine_hull([[1.0, 2.0], [2.0, 2.0], [1.0, 4.0]]), volume([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), sphere.project([2.0, 0.0, 0.0], 1.0), sphere.tangent([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], 1.0), sphere.exp([1.0, 0.0, 0.0], [0.0, 1.5707963267948966, 0.0], 1.0), sphere.log([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0), sphere.distance([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0), betti_numbers([[0, 1], [1, 2], [0, 2]]), euler_characteristic([[0, 1], [1, 2], [0, 2]]), simplicial_topology([[0, 1, 2]]),",
    );
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    for expected in [
        "5.0",
        "1.5707963267948966",
        "0.7071067811865476",
        "Tensor[2]([-2, 1])",
        "6.0",
        "0.5",
        "[1, 1]",
        "([1, 0, 0], [3, 3, 1], 1)",
    ] {
        assert!(tree.contains(expected), "missing {expected}: {tree}");
    }
}

#[test]
fn geometry_topology_limits_and_domains_fail_typed_in_both_engines() {
    let cases = [
        ("angle([0.0, 0.0], [1.0, 0.0])", "DomainError"),
        ("convex_hull([[0.0, 0.0, 0.0]])", "ShapeError"),
        ("sphere.log([1.0, 0.0], [-1.0, 0.0], 1.0)", "DomainError"),
        ("betti_numbers([[0, 0]])", "DomainError"),
        ("betti_numbers([[-1, 0]])", "DomainError"),
        (
            "geodesic([1.0, 0.0], [0.0, 1.0], 1.0, 4096)",
            "ResourceLimit",
        ),
    ];
    for (call, kind) in cases {
        let source = program(call);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{call}: {error}");
        }
    }
}

#[test]
fn geometry_aliases_share_the_same_public_kernels() {
    let source = program(
        "d([0.0, 0.0], [3.0, 4.0]), div(vector_field, [1.0, 2.0, 3.0], 0.0001), conv([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), aff([[1.0, 2.0], [2.0, 2.0], [1.0, 4.0]]), vol([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),",
    );
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("5.0"), "{tree}");
    assert!(tree.contains("0.5"), "{tree}");
}

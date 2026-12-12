//! Equation-level sparse (CSR) and dense complex linear-algebra contracts
//! across both runtime engines: construction/products/solves, boundary
//! crossings, typed failures, serialization, and dotted-name dispatch.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("equation-sparse-complex-{}", std::process::id()))
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result.display())
}

/// Whether `rendered` prints a real `Tensor[2]([a, b])` within 1e-12 of `expected`. The last digits of
/// iterative results differ between hosts (x86_64 CI prints eigh's 1 as 0.9999999999999999, aarch64 as
/// 0.9999999999999997), so values are compared numerically rather than as text.
fn has_real_pair(rendered: &str, expected: [f64; 2]) -> bool {
    rendered.split("Tensor[2]([").skip(1).any(|rest| {
        let Some((body, _)) = rest.split_once("])") else {
            return false;
        };
        let values: Vec<f64> = body
            .split(", ")
            .filter_map(|value| value.parse().ok())
            .collect();
        values.len() == 2
            && values
                .iter()
                .zip(expected)
                .all(|(value, expected)| (value - expected).abs() <= 1e-12)
    })
}

fn top_level_equation(expression: &str) -> String {
    format!(
        "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
    )
}

#[test]
fn sparse_construction_products_and_solve_cross_the_boundary() {
    let source = r#"def main() -> any !{}:
    equation:
        s := sparse(2, 2, [1, 0], [1, 0], [4.0, 2.0])
        applied := sparse.matmul(s, [1.0, 1.0])
        solved := sparse.solve(s, [2.0, 8.0])
    checks = (s.schema == "sema.sparse-matrix/v1", s.format == "csr", s.rows == 2, s.cols == 2, s.nnz == 2, s.indptr == [0, 1, 2], s.indices == [0, 1], s.values == [2.0, 4.0])
    return (checks, applied, solved)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    // Unsorted COO triplets canonicalized; record fields are all as tagged.
    assert!(
        tree.starts_with("((true, true, true, true, true, true, true, true)"),
        "{tree}"
    );
    // [[2, 0], [0, 4]] @ [1, 1] = [2, 4]; solve(..., [2, 8]) = [1, 2].
    assert!(tree.contains("Tensor[2]([2, 4])"), "{tree}");
    assert!(tree.contains("Tensor[2]([1, 2])"), "{tree}");
}

#[test]
fn sparse_matmul_dense_matrix_operand_returns_a_dense_matrix() {
    let source = r#"def main() -> any !{}:
    equation:
        s := sparse(2, 3, [0, 0, 1], [0, 2, 1], [1.0, 2.0, 3.0])
        product := sparse.matmul(s, [[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]])
    return product
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    // [[1,0,2],[0,3,0]] @ [[1,2],[3,4],[5,6]] = [[11,14],[9,12]]
    assert!(tree.contains("Tensor[2, 2]"), "{tree}");
    assert!(tree.contains("11, 14, 9, 12"), "{tree}");
}

#[test]
fn complex_dense_products_and_solve_cross_the_boundary() {
    let source = r#"def main() -> any !{}:
    a = tensor([[complex(2.0, 1.0), complex(0.0, 0.0)], [complex(0.0, 0.0), complex(1.0, -1.0)]])
    x = tensor([complex(1.0, 0.0), complex(0.0, 1.0)])
    equation:
        product := matvec(a, x)
        solved := solve(a, product)
        square := matmul(a, a)
    return (product, solved, square, dtype(product), dtype(square))
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    // product = [(2+i)*1, (1-i)*i] = [2+i, 1+i]
    assert!(tree.contains("complex(2, 1), complex(1, 1)"), "{tree}");
    // solved recovers x exactly on this diagonal system.
    assert!(tree.contains("complex(1, 0), complex(0, 1)"), "{tree}");
    // square diagonal: (2+i)^2 = 3+4i and (1-i)^2 = -2i.
    assert!(tree.contains("complex(3, 4)"), "{tree}");
    assert!(tree.contains("complex(0, -2)"), "{tree}");
    assert!(tree.ends_with("\"complex\", \"complex\")"), "{tree}");
}

#[test]
fn complex_decompositions_and_principal_matrix_functions_cross_both_engines() {
    let source = r#"def main() -> any !{}:
    a = tensor([[complex(2.0, 0.0), complex(1.0, 1.0)], [complex(1.0, -1.0), complex(3.0, 0.0)]])
    rhs = tensor([complex(1.0, 1.0), complex(2.0, -1.0)])
    positive = tensor([[complex(4.0, 0.0), complex(2.0, -2.0)], [complex(2.0, 2.0), complex(11.0, 0.0)]])
    equation:
        determinant := det(a)
        traced := trace(a)
        inverse := inv(a)
        qr_factors := qr(a)
        lu_factors := lu(a)
        lower := cholesky(positive)
        singular := svd(a)
        eigen := eigh(a)
        ranked := rank(a)
        pseudo := pinv(a)
        conditioned := cond(a)
        fitted := lstsq(a, rhs)
        exponential := matrix_exp(a)
        root := matrix_sqrt([[4.0, 0.0], [0.0, 9.0]])
        logarithm := matrix_log([[4.0, 0.0], [0.0, 9.0]])
    return (determinant, traced, inverse, qr_factors, lu_factors, lower, singular, eigen, ranked, pseudo, conditioned, fitted, exponential, root, logarithm)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(
        tree.starts_with("(complex(4.0, 0.0), complex(5.0, 0.0)"),
        "{tree}"
    );
    assert!(tree.contains("complex(0.75, 0)"), "{tree}");
    assert!(tree.contains("Tensor[complex; 2, 2]"), "{tree}");
    assert!(tree.contains(", [0, 1]), Tensor[complex; 2, 2]"), "{tree}");
    // Singular values (4, 1) and Hermitian eigenvalues (1, 4) of `a`.
    assert!(has_real_pair(&tree, [4.0, 1.0]), "{tree}");
    assert!(has_real_pair(&tree, [1.0, 4.0]), "{tree}");
    assert!(tree.contains(", 2, Tensor[complex; 2, 2]"), "{tree}");
    assert!(tree.contains("Tensor[2, 2]([2, 0, 0, 3])"), "{tree}");
    assert!(tree.contains("1.386294361"), "{tree}");
    assert!(tree.contains("2.197224577"), "{tree}");
}

#[test]
fn mixed_real_complex_operands_promote_exactly() {
    let source = r#"def main() -> any !{}:
    a = tensor([[2.0, 0.0], [0.0, 4.0]])
    b = tensor([complex(2.0, 2.0), complex(4.0, -4.0)])
    equation:
        solved := solve(a, b)
        scaled := matvec(a, b)
    return (solved, scaled)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("complex(1, 1), complex(1, -1)"), "{tree}");
    assert!(tree.contains("complex(4, 4), complex(16, -16)"), "{tree}");
}

#[test]
fn complex_matrices_flow_through_equation_function_arguments() {
    let source = r#"equation gram(a: any) -> any:
    return matmul(a, a)

def main() -> any !{}:
    a = tensor([[complex(0.0, 1.0), complex(0.0, 0.0)], [complex(0.0, 0.0), complex(1.0, 0.0)]])
    return gram(a)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    // [[i, 0], [0, 1]]^2 = [[-1, 0], [0, 1]]
    assert!(tree.contains("complex(-1, 0)"), "{tree}");
    assert!(tree.starts_with("Tensor[complex; 2, 2]"), "{tree}");
}

#[test]
fn typed_sparse_and_complex_failures_survive_both_engines() {
    for (expression, kind) in [
        // Duplicate coordinates are rejected, never summed.
        ("sparse(2, 2, [0, 0], [1, 1], [1.0, 2.0])", "ShapeError:"),
        // Out-of-bounds triplets name the offender.
        ("sparse(2, 2, [0, 5], [0, 0], [1.0, 2.0])", "ShapeError:"),
        // Non-finite values are typed.
        ("sparse(2, 2, [0], [0], [inf])", "NonFinite:"),
        // Structurally singular sparse systems carry the sparse LU verdict.
        (
            "sparse.solve(sparse(2, 2, [0], [0], [1.0]), [1.0, 1.0])",
            "SingularMatrix:",
        ),
        // matmul is strictly rank-2 x rank-2.
        ("matmul([[1.0]], [1.0])", "ShapeError:"),
        // matvec is strictly rank-2 x rank-1.
        ("matvec([1.0], [1.0])", "ShapeError:"),
    ] {
        let source = top_level_equation(expression);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
    }
}

#[test]
fn sparse_specific_dense_dispatch_failures_survive_both_engines() {
    // solve on a sparse value directs to the sparse spelling.
    let source = top_level_equation("solve(sparse(1, 1, [0], [0], [1.0]), [1.0])");
    for vm in [false, true] {
        let error = run(&source, vm).unwrap_err();
        assert!(error.contains("use sparse.solve"), "vm={vm}: {error}");
    }
    // sparse.solve refuses complex right-hand sides.
    let source = r#"def main() -> any !{}:
    b = tensor([complex(1.0, 1.0)])
    equation:
        result := sparse.solve(sparse(1, 1, [0], [0], [1.0]), b)
    return result
"#;
    for vm in [false, true] {
        let error = run(source, vm).unwrap_err();
        assert!(
            error.starts_with("NotImplemented:") && error.contains("complex right-hand side"),
            "vm={vm}: {error}"
        );
    }
}

#[test]
fn sparse_records_serialize_tagged_and_complex_tensors_reject() {
    let source = r#"def main() -> any !{}:
    equation:
        s := sparse(2, 2, [0, 1], [0, 1], [2.0, 4.0])
    return json.dumps(s)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    for fragment in [
        "sema.sparse-matrix/v1",
        "\"format\":\"csr\"",
        "\"indptr\":[0,1,2]",
        "\"indices\":[0,1]",
        "\"values\":[2.0,4.0]",
    ] {
        assert!(tree.contains(fragment), "missing {fragment} in {tree}");
    }
    // Complex tensors do not serialize: the JSON boundary rejects every
    // tensor explicitly (real and complex alike), never emitting a lossy form.
    let source = r#"def main() -> any !{}:
    c = tensor([complex(1.0, 2.0)])
    return json.dumps(c)
"#;
    for vm in [false, true] {
        let error = run(source, vm).unwrap_err();
        assert!(error.contains("tensor"), "vm={vm}: {error}");
    }
}

#[test]
fn sparse_values_reenter_equations_and_equation_functions() {
    let source = r#"def main() -> any !{}:
    equation:
        s := sparse(1, 1, [0], [0], [2.0])
    equation:
        product := sparse.matmul(s, s)
        t := sparse.matmul(product, [3.0])
    return (s.schema, s.format, s.rows, s.nnz, t)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(\"sema.sparse-matrix/v1\", \"csr\", 1, 1, Tensor[1]([12]))"
    );

    let source = r#"equation apply(m: any, x: any) -> any:
    return sparse.matmul(m, x)

def main() -> any !{}:
    equation:
        s := sparse(1, 1, [0], [0], [2.0])
    return apply(s, [4.0])
"#;
    assert_eq!(run(source, false).unwrap(), "Tensor[1]([8])");
    assert_eq!(run(source, true).unwrap(), "Tensor[1]([8])");
}

#[test]
fn sparse_factorization_iterative_and_least_squares_routes_execute() {
    let source = r#"def main() -> any !{}:
    equation:
        a := sparse(2, 2, [0, 0, 1], [0, 1, 0], [1.0, 2.0, 3.0])
        factors := sparse.lu(a)
        transposed := sparse.transpose(a)
        eigen := sparse.eigs(sparse(2, 2, [0, 1], [0, 1], [4.0, 1.0]))
        fit := sparse.lstsq(sparse(3, 2, [0, 1, 2, 2], [0, 1, 0, 1], [1.0, 1.0, 1.0, 1.0]), [1.0, 2.0, 3.0])
    return (factors, transposed, eigen, fit)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("[1, 0]"), "{tree}");
    assert!(tree.contains("true"), "{tree}");
    assert!(tree.ends_with("Tensor[2]([1, 2]))"), "{tree}");
    assert_eq!(tree.matches("SparseMatrix[2x2]").count(), 3, "{tree}");
}

#[test]
fn complex_elementary_projection_and_polar_spellings_cross_both_engines() {
    let source = r#"def main() -> any !{}:
    z = complex(3.0, 4.0)
    equation:
        projected := (conjugate(z), conj(z), overbar(z), real_part(z), Re(z), imag_part(z), Im(z), polar(z))
    return projected
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    // Scalar complex renders through the domain formatter (`complex(3.0, -4.0)`),
    // as pinned by `complex_dense_products_and_solve_cross_the_boundary` above;
    // the compact `complex(3, -4)` spelling is the tensor-ELEMENT formatter.
    assert!(
        tree.starts_with("(complex(3.0, -4.0), complex(3.0, -4.0), complex(3.0, -4.0), 3.0, 3.0"),
        "{tree}"
    );
    // atan2(4, 3) is not required to be correctly rounded, so pin its prefix.
    assert!(tree.contains(", 4.0, 4.0, (5.0, 0.927295"), "{tree}");
}

#[test]
fn dotted_arity_fails_before_argument_evaluation() {
    for (expression, expected) in [
        (
            "sparse.matmul(missing_matrix)",
            "expected 2 argument(s) for sparse.matmul",
        ),
        (
            "sparse.solve(missing_matrix)",
            "expected 2 argument(s) for sparse.solve",
        ),
        (
            "sparse(1, 1, [0], [0])",
            "expected 5 argument(s) for sparse",
        ),
        (
            "matmul(missing_matrix)",
            "expected 2 argument(s) for matmul",
        ),
    ] {
        let source = top_level_equation(expression);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.contains(expected), "{expression}, vm={vm}: {error}");
            assert!(
                !error.contains("Undefined"),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn unknown_namespaced_equation_calls_fail_typed() {
    for expression in ["sparse.qr([[1.0]])", "linalg.inverse([[1.0]])"] {
        let source = top_level_equation(expression);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            let name = expression.split('(').next().unwrap();
            assert!(
                error.starts_with("Undefined:") && error.contains(name),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn sparse_solve_crosses_the_removed_dense_ceiling() {
    let n = 129;
    let indices = (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
    let values = (0..n).map(|_| "2.0").collect::<Vec<_>>().join(", ");
    let rhs = (0..n).map(|_| "4.0").collect::<Vec<_>>().join(", ");
    let source = top_level_equation(&format!(
        "sparse.solve(sparse({n}, {n}, [{indices}], [{indices}], [{values}]), [{rhs}])"
    ));
    for vm in [false, true] {
        let output = run(&source, vm).unwrap();
        assert!(
            output.starts_with("Tensor[129]([2, 2, 2"),
            "vm={vm}: {output}"
        );
    }
}

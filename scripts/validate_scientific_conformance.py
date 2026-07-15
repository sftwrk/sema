#!/usr/bin/env python3
"""Fail-closed validator for Sema's operation-level scientific matrix."""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import tomllib
from collections import Counter, defaultdict
from pathlib import Path, PurePosixPath
from typing import Any


DOMAINS = (
    "machine_int",
    "ZZ",
    "QQ",
    "decimal",
    "algebraic",
    "real",
    "complex",
    "interval",
    "dual",
    "quaternion",
    "modular",
    "symbolic",
    "dense_tensor",
    "sparse_tensor",
    "units",
)
EVIDENCE_CLASSES = (
    "exact",
    "symbolic",
    "approximate",
    "proved",
    "disproved",
    "statistical",
    "unknown_unsupported",
)
LAYERS = ("runtime", "vm", "checker", "docs", "lsp", "tests")
EVIDENCE_FIELDS = LAYERS + ("oracle", "comparator", "benchmark", "platform")
STATES = {"implemented", "partial", "planned", "missing", "not_applicable"}
ROW_STATUSES = {"implemented", "partial", "planned"}
MACHINE_EVIDENCE_SCHEMA = "sema.scientific-machine-evidence/v2"
MAX_MACHINE_EVIDENCE_BYTES = 256 * 1024
MAX_MACHINE_REPORT_BYTES = 1024 * 1024
MACHINE_EVIDENCE_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "source_sha256",
    "tree_sha256",
    "commit_sha",
    "protocol_sha256",
    "test_sha256",
    "platforms",
}
MACHINE_PLATFORM_FIELDS = {
    "archive",
    "report",
    "report_sha256",
    "platform",
    "runner",
    "target_triple",
    "binary_sha256",
    "result",
}
MACHINE_ARCHIVE_FIELDS = {"name", "sha256", "member"}
MACHINE_REPORT_SCHEMA = "sema.scientific-machine-evidence-report/v2"
MACHINE_REPORT_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "commit_sha",
    "platform",
    "runner",
    "target_triple",
    "binary_sha256",
    "archive",
    "python",
    "cases",
}
MACHINE_PYTHON_FIELDS = {"implementation", "version", "machine", "binary_sha256"}
MACHINE_CASE_FIELDS = {"id", "result", "exit_code", "stdout", "stderr", "elapsed_ms", "error"}
MACHINE_ERROR_FIELDS = {"kind", "stage", "message", "output"}
MACHINE_CASE_IDS = (
    "version",
    "success.tree",
    "success.vm",
    "reject.tensor.tree",
    "reject.tensor.vm",
    "reject.matrix.tree",
    "reject.matrix.vm",
    "reject.bridge.tree",
    "reject.bridge.vm",
)
MACHINE_PLATFORM_POLICY = {
    "macos-arm64": ("macos-14", "aarch64-apple-darwin", {"arm64", "aarch64"}),
    "linux-x86_64": ("ubuntu-22.04", "x86_64-unknown-linux-gnu", {"x86_64", "amd64"}),
    "windows-x86_64": ("windows-2025", "x86_64-pc-windows-msvc", {"amd64", "x86_64"}),
}
MACHINE_SUCCESS_STDOUT = "4\n7\n2\n4\n"
MACHINE_REJECTIONS = {
    "tensor": ("TypeError", "modint value must be an exact integer"),
    "matrix": ("TypeError", "modint value must be an exact integer"),
    "bridge": (
        "JsonError",
        "Python bridge does not understand modint values; convert explicitly to a tagged record or str",
    ),
}
ROOT_FIELDS = {
    "schema_version",
    "scope",
    "release_profile",
    "domains",
    "evidence_classes",
    "arities",
    "shape_rules",
    "evidence_rules",
    "behaviors",
    "oracles",
    "comparators",
    "benchmarks",
    "platforms",
    "anchors",
    "status_profiles",
    "declared_overloads",
    "families",
}
DEFAULT_FIELDS = {
    "profile",
    "domains",
    "arity",
    "shape_rule",
    "evidence_rule",
    "behavior",
    "oracle",
    "comparator",
    "benchmark",
    "platform",
    "gaps",
}
OPERATION_FIELDS = {"id", "spellings"} | DEFAULT_FIELDS
REQUIRED_CATALOG = {
    "constants": ("e", "pi", "tau", "imaginary_unit", "infinity", "nan"),
    "domain_ops": (
        "construct_machine_int",
        "construct_zz",
        "construct_qq",
        "construct_decimal",
        "decimal_context",
        "construct_algebraic",
        "construct_real",
        "construct_complex",
        "construct_interval",
        "construct_dual",
        "construct_quaternion",
        "construct_modular",
        "construct_symbolic",
        "construct_dense_tensor",
        "construct_sparse_tensor",
        "construct_quantity",
        "to_machine_int",
        "to_zz",
        "to_qq",
        "to_decimal",
        "to_real",
        "to_complex",
        "to_interval",
        "to_dual",
        "to_quaternion",
        "to_modular",
        "to_symbolic",
        "to_dense_tensor",
        "to_sparse_tensor",
        "to_quantity",
        "convert",
        "promote",
        "cast",
        "domain_of",
        "is_integer",
        "is_rational",
        "is_decimal",
        "is_algebraic",
        "is_real",
        "is_complex",
        "is_finite",
        "is_nan",
        "is_infinite",
        "is_exact",
        "is_symbolic",
        "is_tensor",
        "is_quantity",
        "can_convert",
        "serialize",
        "deserialize",
        "python_interchange",
        "javascript_interchange",
        "c_interchange",
        "database_interchange",
    ),
    "arithmetic": (
        "add",
        "sub",
        "neg",
        "mul",
        "true_div",
        "floor_div",
        "modulo",
        "remainder",
        "power",
        "sqrt",
        "cbrt",
        "abs",
        "sign",
        "floor",
        "ceil",
        "round",
        "trunc",
        "fract",
        "reciprocal",
        "gcd",
        "lcm",
        "factorial",
        "binomial",
        "permutation",
        "interval_construct",
        "interval_hull",
        "interval_intersection",
        "interval_contains",
    ),
    "elementary": (
        "exp",
        "expm1",
        "log",
        "log1p",
        "log2",
        "log10",
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "atan2",
        "sinh",
        "cosh",
        "tanh",
        "asinh",
        "acosh",
        "atanh",
        "hypot",
        "degrees",
        "radians",
        "conjugate",
        "real_part",
        "imag_part",
        "polar",
    ),
    "special": (
        "gamma",
        "log_gamma",
        "beta",
        "erf",
        "erfc",
        "bessel_j",
        "bessel_y",
        "airy",
        "zeta",
        "polylog",
        "legendre",
        "hermite",
    ),
    "symbolic_algebra": (
        "normalize",
        "simplify",
        "expand",
        "collect",
        "factor",
        "cancel",
        "substitute",
        "apart",
        "together",
        "resultant",
        "groebner",
        "minimal_polynomial",
        "assumptions",
        "polynomial_roots",
    ),
    "symbolic_calculus": (
        "derivative",
        "partial_derivative",
        "integrate",
        "definite_integral",
        "limit",
        "series",
        "taylor",
        "analytic_continuation",
        "symbolic_sum",
        "symbolic_product",
    ),
    "ad": (
        "jvp",
        "vjp",
        "grad",
        "jacobian",
        "hessian",
        "higher_derivative",
        "wirtinger",
        "subgradient",
    ),
    "numerical_calculus": (
        "quadrature",
        "numerical_derivative",
        "numerical_limit",
        "root",
        "fixed_point",
    ),
    "interpolation": (
        "interpolate",
        "linear_interpolate",
        "nearest_interpolate",
        "spline",
        "cubic_spline",
        "bspline",
        "polynomial_interpolate",
        "rational_interpolate",
        "chebyshev_approximation",
        "pade_approximation",
        "fourier_approximation",
        "curve_fit",
        "surface_fit",
        "rbf_interpolate",
        "resample",
    ),
    "tensor_core": (
        "tensor_construct",
        "zeros",
        "ones",
        "full",
        "arange",
        "reshape",
        "flatten",
        "squeeze",
        "unsqueeze",
        "transpose_axes",
        "broadcast_to",
        "broadcast_arrays",
        "concatenate",
        "stack",
        "split",
        "slice",
        "index",
        "gather",
        "scatter",
        "where",
        "map",
        "reduce_sum",
        "reduce_mean",
        "reduce_product",
        "reduce_min",
        "reduce_max",
        "argmin",
        "argmax",
        "all",
        "any",
        "einsum",
        "tensordot",
        "contiguous",
        "to_device",
        "to_dtype",
    ),
    "dense_linalg": (
        "matmul",
        "matvec",
        "transpose",
        "adjoint",
        "inverse",
        "pseudoinverse",
        "determinant",
        "trace",
        "rank",
        "nullspace",
        "image",
        "span",
        "solve",
        "least_squares",
        "eig",
        "eigenvalues",
        "eigenvectors",
        "eigh",
        "svd",
        "qr",
        "lu",
        "cholesky",
        "norm",
        "inner",
        "outer",
        "kron",
        "hadamard",
        "matrix_exp",
        "matrix_log",
        "condition_number",
    ),
    "sparse_linalg": (
        "sparse_construct",
        "sparse_matmul",
        "sparse_solve",
        "sparse_transpose",
        "sparse_least_squares",
        "sparse_eigs",
        "sparse_lu",
    ),
    "number_theory": (
        "factorint",
        "is_prime",
        "next_prime",
        "prev_prime",
        "prime_nth",
        "prime_count",
        "totient",
        "divisor_count",
        "divisors",
        "mobius",
        "crt",
        "mod_inverse",
        "discrete_log",
        "diophantine",
        "continued_fraction",
        "quadratic_residues",
        "primitive_root",
        "integer_nth_root",
    ),
    "lp": ("linear_program", "simplex", "interior_point_lp"),
    "qp": ("quadratic_program",),
    "nlp": (
        "minimize",
        "maximize",
        "argmin",
        "argmax",
        "nonlinear_program",
        "least_squares_opt",
        "projection",
        "proximal",
        "multiobjective",
        "global_optimize",
    ),
    "mip": ("mixed_integer_program", "branch_and_bound"),
    "constraints": (
        "solve_constraints",
        "sat",
        "smt",
        "csp",
        "optimize_modulo_theories",
        "model",
        "unsat_core",
        "quantifier_eliminate",
    ),
    "statistics": (
        "probability",
        "conditional_probability",
        "expectation",
        "mean",
        "variance",
        "std",
        "covariance",
        "correlation",
        "moment",
        "quantile",
        "histogram",
        "entropy",
        "cross_entropy",
        "kl_divergence",
        "js_divergence",
        "mutual_information",
        "sample",
        "pdf",
        "pmf",
        "cdf",
        "ppf",
        "regression",
        "hypothesis_test",
        "bayes_update",
    ),
    "distributions": (
        "distribution_construct",
        "normal",
        "uniform",
        "bernoulli",
        "binomial",
        "poisson",
        "categorical",
        "beta",
        "gamma",
        "student_t",
        "chi_square",
        "exponential",
        "lognormal",
        "multivariate_normal",
        "mixture",
        "pdf",
        "pmf",
        "cdf",
        "survival",
        "ppf",
        "log_prob",
        "sample",
        "rsample",
        "moments",
        "fit",
        "likelihood",
    ),
    "transforms": (
        "dft",
        "fft",
        "ifft",
        "convolution",
        "cross_correlation",
        "autocorrelation",
        "laplace_transform",
        "inverse_laplace",
        "z_transform",
        "inverse_z",
        "stft",
        "wavelet",
        "hilbert",
        "radon",
    ),
    "ode": (
        "solve_ode",
        "solve_ivp",
        "solve_bvp",
        "stiff_ode",
        "ode_events",
        "ode_sensitivity",
    ),
    "dae": ("solve_dae", "dae_residual"),
    "pde": (
        "solve_pde",
        "poisson",
        "heat",
        "wave",
        "pde_boundary_conditions",
        "pde_residual",
    ),
    "geometry": (
        "distance",
        "angle",
        "geodesic",
        "rotation",
        "quaternion_product",
        "quaternion_inverse",
        "quaternion_slerp",
        "coordinate_transform",
        "gradient",
        "divergence",
        "curl",
        "laplacian",
        "convex_hull",
        "affine_hull",
        "volume",
    ),
    "manifolds": (
        "sphere_project",
        "sphere_tangent",
        "sphere_exp",
        "sphere_log",
        "sphere_distance",
    ),
    "topology": (
        "betti_numbers",
        "euler_characteristic",
        "simplicial_topology",
    ),
    "units": (
        "define_unit",
        "quantity",
        "convert_unit",
        "dimension",
        "dimension_check",
        "simplify_unit",
        "equivalent_unit",
        "base_units",
        "derived_units",
        "prefix",
        "uncertainty",
        "physical_constant",
    ),
    "sets_logic": (
        "set_construct",
        "membership",
        "nonmembership",
        "subset",
        "proper_subset",
        "superset",
        "union",
        "intersection",
        "difference",
        "symmetric_difference",
        "complement",
        "cartesian_product",
        "power_set",
        "indexed_union",
        "indexed_intersection",
        "partition",
        "equivalence_class",
        "quotient_set",
        "indicator",
        "logical_not",
        "logical_and",
        "logical_or",
        "logical_xor",
        "implies",
        "iff",
        "forall",
        "exists",
        "exists_unique",
        "equality",
        "inequality",
        "less",
        "less_equal",
        "greater",
        "greater_equal",
        "minimum",
        "maximum",
        "supremum",
        "infimum",
    ),
    "discrete": (
        "finite_sum",
        "finite_product",
        "finite_difference",
        "recurrence",
        "generating_function",
        "combinations",
        "permutations",
        "integer_partitions",
        "stirling_numbers",
        "mobius_inversion",
        "shortest_path",
        "connected_components",
        "max_flow",
        "matching",
        "coloring",
        "graph_laplacian",
        "orbit",
    ),
    "category_type": (
        "category_validate",
        "category_compose",
        "category_hom",
        "category_isomorphisms",
        "functor_validate",
        "natural_transformation_validate",
        "stlc_type",
        "stlc_check",
        "stlc_normalize",
        "stlc_definitional_equal",
    ),
    "formal": (
        "proposition",
        "prove",
        "check_proof",
        "counterexample",
        "rewrite",
        "induction",
        "entailment",
        "satisfiable",
        "theorem",
        "lemma",
        "lean_check",
        "smt_check",
        "certificate_verify",
    ),
}


def _strings(value: Any, *, allow_empty: bool = False) -> bool:
    return (
        isinstance(value, list)
        and (allow_empty or bool(value))
        and all(isinstance(item, str) and item for item in value)
    )


def _exact_fields(value: Any, fields: set[str], label: str, errors: list[str]) -> bool:
    if not isinstance(value, dict):
        errors.append(f"{label}: must be an object")
        return False
    if set(value) != fields:
        errors.append(f"{label}: fields must be exactly {sorted(fields)}")
        return False
    return True


def _validate_anchor(anchor_id: str, anchor: Any, root: Path, errors: list[str]) -> None:
    if not _exact_fields(
        anchor,
        {"path", "contains", "kinds", "operations"},
        f"anchor {anchor_id}",
        errors,
    ):
        return
    rel = anchor["path"]
    marker = anchor["contains"]
    if not isinstance(rel, str) or not rel or not isinstance(marker, str) or not marker:
        errors.append(f"anchor {anchor_id}: path and contains must be nonempty strings")
        return
    if (
        not _strings(anchor["kinds"])
        or len(anchor["kinds"]) != len(set(anchor["kinds"]))
        or not set(anchor["kinds"]).issubset(EVIDENCE_FIELDS)
    ):
        errors.append(f"anchor {anchor_id}: kinds must be unique known evidence fields")
    if (
        not _strings(anchor["operations"])
        or len(anchor["operations"]) != len(set(anchor["operations"]))
        or ("*" in anchor["operations"] and anchor["operations"] != ["*"])
    ):
        errors.append(f"anchor {anchor_id}: operations must be unique ids or the sole wildcard '*'")
    pure = PurePosixPath(rel)
    if pure.is_absolute() or ".." in pure.parts:
        errors.append(f"anchor {anchor_id}: path must stay inside the Sema root")
        return
    path = root / pure
    try:
        resolved = path.resolve()
        if not resolved.is_relative_to(root.resolve()) or not path.is_file():
            errors.append(f"anchor {anchor_id}: missing or escaping file {rel}")
            return
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        errors.append(f"anchor {anchor_id}: cannot read UTF-8 file {rel}: {exc}")
        return
    if marker not in text:
        errors.append(f"anchor {anchor_id}: marker not found in {rel}: {marker!r}")


def _lower_hex(value: Any, lengths: set[int]) -> bool:
    return (
        isinstance(value, str)
        and len(value) in lengths
        and all(character in "0123456789abcdef" for character in value)
    )


def _machine_workspace_version(root: Path, label: str, errors: list[str]) -> str | None:
    try:
        document = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
        version = document["workspace"]["package"]["version"]
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError, KeyError, TypeError) as exc:
        errors.append(f"{label}: cannot read exact workspace package version: {exc}")
        return None
    if not isinstance(version, str) or not version:
        errors.append(f"{label}: workspace package version must be a nonempty string")
        return None
    return version


def _validate_machine_report(
    raw: bytes,
    platform: dict[str, Any],
    document: dict[str, Any],
    workspace_root: Path,
    label: str,
    errors: list[str],
) -> None:
    try:
        report = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        errors.append(f"{label}: invalid UTF-8 JSON: {exc}")
        return
    if not _exact_fields(report, MACHINE_REPORT_FIELDS, label, errors):
        return
    if document["operation_id"] != "domain_ops.construct_modular":
        errors.append(f"{label}: unsupported machine-report operation {document['operation_id']!r}")
    expected_fields = {
        "schema": MACHINE_REPORT_SCHEMA,
        "operation_id": document["operation_id"],
        "result": "PASS",
        "commit_sha": document["commit_sha"],
        "platform": platform["platform"],
        "runner": platform["runner"],
        "target_triple": platform["target_triple"],
        "binary_sha256": platform["binary_sha256"],
        "archive": platform["archive"],
    }
    for field, expected in expected_fields.items():
        if report[field] != expected:
            errors.append(f"{label}: {field} does not match bound evidence")
    python = report["python"]
    if not _exact_fields(python, MACHINE_PYTHON_FIELDS, f"{label} python", errors):
        return
    policy = MACHINE_PLATFORM_POLICY.get(platform["platform"])
    if policy is None:
        errors.append(f"{label}: platform has no machine-report policy")
        return
    if python["implementation"] != "cpython" or python["version"] != "3.12.12":
        errors.append(f"{label}: Python identity must be exact CPython 3.12.12")
    if not isinstance(python["machine"], str) or python["machine"].lower() not in policy[2]:
        errors.append(f"{label}: Python architecture does not match platform")
    if not _lower_hex(python["binary_sha256"], {64}):
        errors.append(f"{label}: Python binary_sha256 must be a lowercase SHA-256")
    cases = report["cases"]
    if not isinstance(cases, list) or tuple(
        case.get("id") if isinstance(case, dict) else None for case in cases
    ) != MACHINE_CASE_IDS:
        errors.append(f"{label}: cases are incomplete or reordered")
        return
    version = _machine_workspace_version(workspace_root, label, errors)
    for case in cases:
        case_label = f"{label} case {case.get('id')}"
        if not _exact_fields(case, MACHINE_CASE_FIELDS, case_label, errors):
            continue
        if (
            case["result"] != "PASS"
            or not isinstance(case["exit_code"], int)
            or isinstance(case["exit_code"], bool)
            or not isinstance(case["stdout"], str)
            or not isinstance(case["stderr"], str)
            or not isinstance(case["elapsed_ms"], int)
            or isinstance(case["elapsed_ms"], bool)
            or case["elapsed_ms"] < 0
        ):
            errors.append(f"{case_label}: malformed result fields")
            continue
        case_id = case["id"]
        if case_id == "version":
            passed = (
                version is not None
                and case["exit_code"] == 0
                and case["stdout"] == f"sema {version}\n"
                and case["stderr"] == ""
                and case["error"] is None
            )
        elif case_id.startswith("success."):
            passed = (
                case["exit_code"] == 0
                and case["stdout"] == MACHINE_SUCCESS_STDOUT
                and case["stderr"] == ""
                and case["error"] is None
            )
        else:
            rejection, engine = case_id.split(".")[1:]
            kind, message = MACHINE_REJECTIONS[rejection]
            expected_error = {
                "kind": kind,
                "stage": f"runtime.{engine}",
                "message": message,
                "output": "stderr",
            }
            terminal = [
                line for line in case["stderr"].splitlines() if line.startswith("[sema] run failed: ")
            ]
            prefix = f"[sema] run failed: {kind}: {message} [main.sema:"
            packet = f"**{kind}** — {message} [main.sema:"
            forbidden = ("panicked at", "stack backtrace", "rust_backtrace", "thread '")
            passed = (
                case["exit_code"] == 1
                and case["stdout"] == ""
                and isinstance(case["error"], dict)
                and set(case["error"]) == MACHINE_ERROR_FIELDS
                and case["error"] == expected_error
                and len(terminal) == 1
                and terminal[0].startswith(prefix)
                and packet in case["stderr"]
                and not any(marker in case["stderr"].lower() for marker in forbidden)
            )
        if not passed:
            errors.append(f"{case_label}: semantic protocol check failed")


def _machine_evidence_identity(
    anchor_id: str,
    anchor: dict[str, Any],
    operation_id: str,
    required_platforms: list[str],
    root: Path,
    errors: list[str],
    workspace_root: Path | None = None,
) -> tuple[Any, ...] | None:
    label = f"{operation_id} machine evidence {anchor_id}"
    initial_error_count = len(errors)
    if anchor["operations"] != [operation_id]:
        errors.append(f"{label}: anchor must bind exclusively to the operation")
        return None
    path = root / PurePosixPath(anchor["path"])
    try:
        raw_document = path.read_bytes()
        if len(raw_document) > MAX_MACHINE_EVIDENCE_BYTES:
            errors.append(f"{label}: artifact exceeds {MAX_MACHINE_EVIDENCE_BYTES} bytes")
            return None
        document = json.loads(raw_document.decode("utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        errors.append(f"{label}: invalid machine-evidence JSON: {exc}")
        return None
    if not _exact_fields(document, MACHINE_EVIDENCE_FIELDS, label, errors):
        return None
    if document["schema"] != MACHINE_EVIDENCE_SCHEMA:
        errors.append(f"{label}: schema must be {MACHINE_EVIDENCE_SCHEMA!r}")
    if document["operation_id"] != operation_id:
        errors.append(f"{label}: stale operation_id {document['operation_id']!r}")
    if document["result"] != "PASS":
        errors.append(f"{label}: result must be PASS")
    for field in ("source_sha256", "tree_sha256", "protocol_sha256", "test_sha256"):
        if not _lower_hex(document[field], {64}):
            errors.append(f"{label}: {field} must be a lowercase SHA-256")
    if not _lower_hex(document["commit_sha"], {40, 64}):
        errors.append(f"{label}: commit_sha must be a lowercase 40- or 64-digit hash")
    platforms = document["platforms"]
    if not isinstance(platforms, list):
        errors.append(f"{label}: platforms must be an array")
        return None
    platform_ids = []
    if all(
        isinstance(platform, dict)
        and isinstance(platform.get("platform"), str)
        and platform["platform"]
        for platform in platforms
    ):
        platform_ids = [platform["platform"] for platform in platforms]
    if not platform_ids or Counter(platform_ids) != Counter(required_platforms):
        errors.append(
            f"{label}: platforms must contain each required platform exactly once: "
            f"{required_platforms}"
        )
    normalized_platforms = []
    valid_platforms = True
    for index, platform in enumerate(platforms):
        platform_label = f"{label} platform {index}"
        if not _exact_fields(platform, MACHINE_PLATFORM_FIELDS, platform_label, errors):
            valid_platforms = False
            continue
        platform_name = platform["platform"]
        if not isinstance(platform_name, str) or not platform_name:
            errors.append(f"{platform_label}: platform must be a nonempty string")
            valid_platforms = False
        policy = MACHINE_PLATFORM_POLICY.get(platform_name) if isinstance(platform_name, str) else None
        if policy is None:
            errors.append(f"{platform_label}: platform has no exact release policy")
            valid_platforms = False
        if platform["result"] != "PASS":
            errors.append(f"{platform_label}: result must be PASS")
            valid_platforms = False
        if not isinstance(platform["runner"], str) or not platform["runner"]:
            errors.append(f"{platform_label}: runner must be a nonempty string")
            valid_platforms = False
        if not isinstance(platform["target_triple"], str) or not platform["target_triple"]:
            errors.append(f"{platform_label}: target_triple must be a nonempty string")
            valid_platforms = False
        if policy is not None and (platform["runner"], platform["target_triple"]) != policy[:2]:
            errors.append(f"{platform_label}: runner/target does not match exact release policy")
            valid_platforms = False
        if not _lower_hex(platform["binary_sha256"], {64}):
            errors.append(f"{platform_label}: binary_sha256 must be a lowercase SHA-256")
            valid_platforms = False
        archive = platform["archive"]
        archive_label = f"{platform_label} archive"
        if not _exact_fields(archive, MACHINE_ARCHIVE_FIELDS, archive_label, errors):
            valid_platforms = False
            continue
        archive_name = archive["name"]
        if (
            not isinstance(archive_name, str)
            or not archive_name
            or "/" in archive_name
            or "\\" in archive_name
            or not archive_name.endswith((".tar.xz", ".tar.gz", ".zip"))
        ):
            errors.append(f"{archive_label}: name must be a safe supported archive basename")
            valid_platforms = False
        if not _lower_hex(archive["sha256"], {64}):
            errors.append(f"{archive_label}: sha256 must be a lowercase SHA-256")
            valid_platforms = False
        report_name = platform["report"]
        if (
            not isinstance(report_name, str)
            or not report_name
            or "/" in report_name
            or "\\" in report_name
        ):
            errors.append(f"{platform_label}: report must be a basename-only path")
            valid_platforms = False
        elif not _lower_hex(platform["report_sha256"], {64}):
            errors.append(f"{platform_label}: report_sha256 must be a lowercase SHA-256")
            valid_platforms = False
        else:
            report_path = root / report_name
            try:
                report_bytes = report_path.read_bytes()
            except OSError as exc:
                errors.append(f"{platform_label}: cannot read bound report: {exc}")
                valid_platforms = False
            else:
                if len(report_bytes) > MAX_MACHINE_REPORT_BYTES:
                    errors.append(
                        f"{platform_label}: report exceeds {MAX_MACHINE_REPORT_BYTES} bytes"
                    )
                    valid_platforms = False
                elif hashlib.sha256(report_bytes).hexdigest() != platform["report_sha256"]:
                    errors.append(f"{platform_label}: report digest mismatch")
                    valid_platforms = False
                else:
                    report_error_count = len(errors)
                    _validate_machine_report(
                        report_bytes,
                        platform,
                        document,
                        workspace_root or root,
                        f"{platform_label} report",
                        errors,
                    )
                    if len(errors) != report_error_count:
                        valid_platforms = False
        member = archive["member"]
        member_parts = member.split("/") if isinstance(member, str) else []
        expected_binary = "sema.exe" if platform["platform"] == "windows-x86_64" else "sema"
        if (
            not member_parts
            or any(part in {"", ".", ".."} for part in member_parts)
            or "\\" in member
            or member_parts[-1] != expected_binary
        ):
            errors.append(
                f"{archive_label}: member must be a safe path ending in {expected_binary!r}"
            )
            valid_platforms = False
        normalized_platforms.append(
            (
                platform["platform"],
                platform["runner"],
                platform["target_triple"],
                archive["name"],
                archive["sha256"],
                archive["member"],
                platform["report"],
                platform["report_sha256"],
                platform["binary_sha256"],
                platform["result"],
            )
        )
    if not valid_platforms or len(errors) != initial_error_count:
        return None
    return (
        document["source_sha256"],
        document["tree_sha256"],
        document["commit_sha"],
        document["protocol_sha256"],
        document["test_sha256"],
        tuple(sorted(normalized_platforms)),
    )


def _validate_shipping_machine_evidence(
    data: dict[str, Any],
    profile: dict[str, Any],
    operation_id: str,
    required_platforms: list[str],
    root: Path,
    errors: list[str],
) -> None:
    benchmark_refs = profile["evidence"]["benchmark"]
    platform_refs = profile["evidence"]["platform"]
    for field, refs in (("benchmark", benchmark_refs), ("platform", platform_refs)):
        if not refs:
            errors.append(f"{operation_id}: shipping {field} lacks machine evidence")
        if len(refs) != len(set(refs)):
            errors.append(f"{operation_id}: shipping {field} machine evidence has duplicate refs")
    identities = []
    for anchor_id in dict.fromkeys(benchmark_refs + platform_refs):
        identity = _machine_evidence_identity(
            anchor_id,
            data["anchors"][anchor_id],
            operation_id,
            required_platforms,
            root,
            errors,
        )
        if identity is not None:
            identities.append(identity)
    if len(set(identities)) > 1:
        errors.append(
            f"{operation_id}: shipping benchmark/platform machine evidence is mixed-source"
        )


def _validate_registries(data: dict[str, Any], errors: list[str]) -> None:
    arities = data.get("arities", {})
    if not isinstance(arities, dict) or not arities:
        errors.append("arities must be a nonempty object")
    else:
        for name, arity in arities.items():
            if not _exact_fields(arity, {"min", "max"}, f"arity {name}", errors):
                continue
            minimum, maximum = arity["min"], arity["max"]
            if not isinstance(minimum, int) or isinstance(minimum, bool) or minimum < 0:
                errors.append(f"arity {name}: min must be a nonnegative integer")
            if maximum is not None and (
                not isinstance(maximum, int) or isinstance(maximum, bool) or maximum < minimum
            ):
                errors.append(f"arity {name}: max must be null or an integer >= min")

    shape_rules = data.get("shape_rules", {})
    if not isinstance(shape_rules, dict) or not shape_rules:
        errors.append("shape_rules must be a nonempty object")
    else:
        for name, rule in shape_rules.items():
            if _exact_fields(rule, {"scalar", "tensor", "matrix"}, f"shape {name}", errors):
                if not all(isinstance(rule[field], str) and rule[field] for field in rule):
                    errors.append(f"shape {name}: every rule must be a nonempty string")

    evidence_rules = data.get("evidence_rules", {})
    if not isinstance(evidence_rules, dict) or not evidence_rules:
        errors.append("evidence_rules must be a nonempty object")
    else:
        for name, rule in evidence_rules.items():
            if not _exact_fields(rule, {"default", "overrides"}, f"evidence rule {name}", errors):
                continue
            if rule["default"] not in EVIDENCE_CLASSES:
                errors.append(f"evidence rule {name}: invalid default {rule['default']!r}")
            if not isinstance(rule["overrides"], dict):
                errors.append(f"evidence rule {name}: overrides must be an object")
                continue
            for domain, evidence_class in rule["overrides"].items():
                if domain not in DOMAINS or evidence_class not in EVIDENCE_CLASSES:
                    errors.append(
                        f"evidence rule {name}: invalid override {domain!r}: {evidence_class!r}"
                    )

    behaviors = data.get("behaviors", {})
    if not isinstance(behaviors, dict) or not behaviors:
        errors.append("behaviors must be a nonempty object")
    else:
        for name, behavior in behaviors.items():
            if _exact_fields(behavior, {"nonfinite", "errors"}, f"behavior {name}", errors):
                if not isinstance(behavior["nonfinite"], str) or not behavior["nonfinite"]:
                    errors.append(f"behavior {name}: nonfinite must be a nonempty string")
                if not _strings(behavior["errors"]):
                    errors.append(f"behavior {name}: errors must be nonempty typed verdicts")

    for registry, fields in (
        ("oracles", {"engine", "status", "contract"}),
        ("comparators", {"kind", "status", "contract"}),
        ("benchmarks", {"status", "cases", "gate"}),
        ("platforms", {"status", "required", "verified"}),
    ):
        entries = data.get(registry, {})
        if not isinstance(entries, dict) or not entries:
            errors.append(f"{registry} must be a nonempty object")
            continue
        for name, entry in entries.items():
            if not _exact_fields(entry, fields, f"{registry}.{name}", errors):
                continue
            if entry.get("status") not in STATES:
                errors.append(f"{registry}.{name}: invalid status {entry.get('status')!r}")
            for field in fields - {"status", "required", "verified"}:
                if not isinstance(entry.get(field), str) or not entry[field]:
                    errors.append(f"{registry}.{name}: {field} must be a nonempty string")
            if registry == "platforms":
                if not _strings(entry["required"]):
                    errors.append(f"platforms.{name}: required must be a nonempty string array")
                elif len(entry["required"]) != len(set(entry["required"])):
                    errors.append(f"platforms.{name}: required platforms must be unique")
                if not _strings(entry["verified"], allow_empty=True):
                    errors.append(f"platforms.{name}: verified must be a string array")
                elif len(entry["verified"]) != len(set(entry["verified"])):
                    errors.append(f"platforms.{name}: verified platforms must be unique")
                elif not set(entry["verified"]).issubset(entry["required"]):
                    errors.append(f"platforms.{name}: verified must be a subset of required")


def _validate_profiles(data: dict[str, Any], errors: list[str]) -> None:
    profiles = data.get("status_profiles", {})
    if not isinstance(profiles, dict) or not profiles:
        errors.append("status_profiles must be a nonempty object")
        return
    anchors = data.get("anchors", {})
    for name, profile in profiles.items():
        if not _exact_fields(
            profile,
            {"status", "shipping", "implementation", "evidence"},
            f"status profile {name}",
            errors,
        ):
            continue
        status, shipping = profile["status"], profile["shipping"]
        if status not in ROW_STATUSES:
            errors.append(f"status profile {name}: invalid status {status!r}")
        if not isinstance(shipping, bool):
            errors.append(f"status profile {name}: shipping must be boolean")
        elif shipping != (status == "implemented"):
            errors.append(
                f"status profile {name}: shipping must be true exactly when status is implemented"
            )
        if not _exact_fields(
            profile["implementation"], set(LAYERS), f"status profile {name}.implementation", errors
        ):
            continue
        if not _exact_fields(
            profile["evidence"], set(EVIDENCE_FIELDS), f"status profile {name}.evidence", errors
        ):
            continue
        for layer, state in profile["implementation"].items():
            if state not in STATES:
                errors.append(f"status profile {name}: invalid {layer} state {state!r}")
            refs = profile["evidence"][layer]
            if not _strings(refs, allow_empty=True):
                errors.append(f"status profile {name}: evidence.{layer} must be a string array")
            elif state in {"implemented", "partial"} and not refs:
                errors.append(f"status profile {name}: {state} {layer} lacks evidence")
            elif state in {"planned", "missing", "not_applicable"} and refs:
                errors.append(f"status profile {name}: {state} {layer} cannot claim evidence")
        for field, refs in profile["evidence"].items():
            if field not in LAYERS and not _strings(refs, allow_empty=True):
                errors.append(f"status profile {name}: evidence.{field} must be a string array")
            for ref in refs if isinstance(refs, list) else []:
                if ref not in anchors:
                    errors.append(f"status profile {name}: unknown evidence anchor {ref!r}")
                elif not isinstance(anchors[ref], dict):
                    errors.append(
                        f"status profile {name}: evidence anchor {ref!r} must be an object"
                    )
                elif field not in anchors[ref].get("kinds", []):
                    errors.append(f"status profile {name}: anchor {ref!r} cannot evidence {field}")


def _spelling_specs(value: Any, operation_id: str, errors: list[str]) -> list[dict[str, str]]:
    if not isinstance(value, list) or not value:
        errors.append(f"{operation_id}: spellings must be a nonempty array")
        return []
    specs = []
    for index, item in enumerate(value):
        if isinstance(item, str) and item:
            specs.append({"text": item})
            continue
        if not _exact_fields(
            item,
            {"text", "profile"},
            f"{operation_id} spelling {index}",
            errors,
        ):
            continue
        if not isinstance(item["text"], str) or not item["text"]:
            errors.append(f"{operation_id} spelling {index}: text must be nonempty")
            continue
        if not isinstance(item["profile"], str) or not item["profile"]:
            errors.append(f"{operation_id} spelling {index}: profile must be nonempty")
            continue
        specs.append(dict(item))
    texts = [spec["text"] for spec in specs]
    if len(texts) != len(set(texts)):
        errors.append(f"{operation_id}: spelling texts must be unique")
    return specs


def _has_bound_evidence(
    data: dict[str, Any], refs: list[str], operation_id: str, *, exclusive: bool = False
) -> bool:
    for ref in refs:
        operations = data["anchors"][ref]["operations"]
        if exclusive and operations == [operation_id]:
            return True
        if not exclusive and operation_id in operations:
            return True
    return False


def _resolve_rows(
    data: dict[str, Any], root: Path, errors: list[str]
) -> tuple[list[dict[str, Any]], dict[str, set[str]]]:
    rows = []
    used = defaultdict(set)
    validated_shipping = set()
    families = data.get("families")
    if not isinstance(families, list):
        errors.append("families must be an array")
        return rows, used
    family_ids = []
    operation_ids = []
    for family_index, family in enumerate(families):
        label = f"family {family_index}"
        if not _exact_fields(family, {"id", "defaults", "operations"}, label, errors):
            continue
        family_id = family["id"]
        if not isinstance(family_id, str) or not family_id:
            errors.append(f"{label}: id must be a nonempty string")
            continue
        family_ids.append(family_id)
        defaults = family["defaults"]
        if not _exact_fields(defaults, DEFAULT_FIELDS, f"family {family_id}.defaults", errors):
            continue
        operations = family["operations"]
        if not isinstance(operations, list) or not operations:
            errors.append(f"family {family_id}: operations must be a nonempty array")
            continue
        for operation_index, operation in enumerate(operations):
            op_label = f"family {family_id} operation {operation_index}"
            if not isinstance(operation, dict):
                errors.append(f"{op_label}: must be an object")
                continue
            unknown = set(operation) - OPERATION_FIELDS
            if unknown or not {"id", "spellings"}.issubset(operation):
                errors.append(
                    f"{op_label}: requires id/spellings and only allows {sorted(OPERATION_FIELDS)}"
                )
                continue
            local_id = operation["id"]
            if not isinstance(local_id, str) or not local_id:
                errors.append(f"{op_label}: id must be a nonempty string")
                continue
            operation_id = f"{family_id}.{local_id}"
            operation_ids.append(operation_id)
            spellings = _spelling_specs(operation["spellings"], operation_id, errors)
            if not spellings:
                continue
            resolved = dict(defaults)
            resolved.update(
                {key: value for key, value in operation.items() if key in DEFAULT_FIELDS}
            )
            domains = resolved["domains"]
            if not _strings(domains) or len(domains) != len(set(domains)):
                errors.append(f"{operation_id}: domains must be unique nonempty strings")
                continue
            unknown_domains = set(domains) - set(DOMAINS)
            if unknown_domains:
                errors.append(f"{operation_id}: unknown domains {sorted(unknown_domains)}")
            gaps = resolved["gaps"]
            if not _strings(gaps, allow_empty=True):
                errors.append(f"{operation_id}: gaps must be a string array")
                gaps = []
            if resolved["profile"] not in data["status_profiles"]:
                errors.append(
                    f"{operation_id}: unknown default status profile {resolved['profile']!r}"
                )
                continue
            refs = {
                "arities": resolved["arity"],
                "shape_rules": resolved["shape_rule"],
                "evidence_rules": resolved["evidence_rule"],
                "behaviors": resolved["behavior"],
                "oracles": resolved["oracle"],
                "comparators": resolved["comparator"],
                "benchmarks": resolved["benchmark"],
                "platforms": resolved["platform"],
            }
            missing_ref = False
            for registry, ref in refs.items():
                if not isinstance(ref, str) or ref not in data.get(registry, {}):
                    errors.append(f"{operation_id}: unknown {registry} reference {ref!r}")
                    missing_ref = True
                else:
                    used[registry].add(ref)
            if missing_ref:
                continue
            evidence_rule = data["evidence_rules"][resolved["evidence_rule"]]
            evidence_by_domain = {
                domain: evidence_rule["overrides"].get(domain, evidence_rule["default"])
                for domain in domains
            }
            behavior = data["behaviors"][resolved["behavior"]]
            oracle = data["oracles"][resolved["oracle"]]
            comparator = data["comparators"][resolved["comparator"]]
            benchmark = data["benchmarks"][resolved["benchmark"]]
            platform = data["platforms"][resolved["platform"]]
            common = {
                "operation_id": operation_id,
                "family": family_id,
                "domains": list(domains),
                "arity": copy.deepcopy(data["arities"][resolved["arity"]]),
                "shape_rule": copy.deepcopy(data["shape_rules"][resolved["shape_rule"]]),
                "evidence_class": evidence_by_domain,
                "nonfinite": behavior["nonfinite"],
                "errors": list(behavior["errors"]),
                "oracle": copy.deepcopy(oracle),
                "comparator": copy.deepcopy(comparator),
                "benchmark": copy.deepcopy(benchmark),
                "platform": copy.deepcopy(platform),
                "gaps": list(gaps),
            }
            for spelling_index, spelling in enumerate(spellings):
                profile_name = spelling.get("profile", resolved["profile"])
                if profile_name not in data["status_profiles"]:
                    errors.append(
                        f"{operation_id} spelling {spelling_index}: "
                        f"unknown status profile {profile_name!r}"
                    )
                    continue
                used["status_profiles"].add(profile_name)
                profile = data["status_profiles"][profile_name]
                row_id = f"{operation_id}#{spelling_index}"
                if profile["status"] in {"partial", "planned"} and not gaps:
                    errors.append(f"{row_id}: {profile['status']} spelling must name a gap")
                if profile["status"] == "implemented" and gaps:
                    errors.append(f"{row_id}: implemented spelling cannot retain gaps")
                for layer, state in profile["implementation"].items():
                    if (
                        state in {"implemented", "partial"}
                        and layer != "docs"
                        and not _has_bound_evidence(data, profile["evidence"][layer], operation_id)
                    ):
                        errors.append(f"{row_id}: {state} {layer} lacks operation-bound evidence")
                if profile["shipping"]:
                    incomplete = {
                        layer: state
                        for layer, state in profile["implementation"].items()
                        if state != "implemented"
                    }
                    if incomplete:
                        errors.append(f"{row_id}: shipping has incomplete layers {incomplete}")
                    for name, cell in (
                        ("oracle", oracle),
                        ("comparator", comparator),
                        ("benchmark", benchmark),
                        ("platform", platform),
                    ):
                        if cell["status"] != "implemented":
                            errors.append(f"{row_id}: shipping {name} is not implemented")
                    for field, evidence_refs in profile["evidence"].items():
                        if not _has_bound_evidence(
                            data, evidence_refs, operation_id, exclusive=True
                        ):
                            errors.append(
                                f"{row_id}: shipping {field} lacks exclusive "
                                "operation-bound evidence"
                            )
                    if set(platform["verified"]) != set(platform["required"]):
                        errors.append(f"{row_id}: shipping platform matrix is incomplete")
                    shipping_key = (operation_id, profile_name)
                    if shipping_key not in validated_shipping:
                        validated_shipping.add(shipping_key)
                        _validate_shipping_machine_evidence(
                            data,
                            profile,
                            operation_id,
                            platform["required"],
                            root,
                            errors,
                        )
                row = copy.deepcopy(common)
                row.update(
                    id=row_id,
                    spelling=spelling["text"],
                    status_profile=profile_name,
                    status=profile["status"],
                    shipping=profile["shipping"],
                    implementation=copy.deepcopy(profile["implementation"]),
                    evidence=copy.deepcopy(profile["evidence"]),
                )
                rows.append(row)

    if len(family_ids) != len(set(family_ids)):
        errors.append("family ids must be unique")
    if len(operation_ids) != len(set(operation_ids)):
        errors.append("operation ids must be unique")
    actual = set(operation_ids)
    for family_id, local_ids in REQUIRED_CATALOG.items():
        for local_id in local_ids:
            required = f"{family_id}.{local_id}"
            if required not in actual:
                errors.append(f"broad_cas catalog is missing required operation {required}")
    return rows, used


def validate_inventory(data: Any, root: Path) -> tuple[list[str], list[dict[str, Any]]]:
    """Return validation errors and fully resolved per-spelling rows."""
    errors = []
    if not isinstance(data, dict):
        return ["inventory root must be an object"], []
    if set(data) != ROOT_FIELDS:
        errors.append(f"root fields must be exactly {sorted(ROOT_FIELDS)}")
    if data.get("schema_version") != 1:
        errors.append("schema_version must be exactly 1")
    if not isinstance(data.get("scope"), str) or not data.get("scope"):
        errors.append("scope must be a nonempty string")
    if data.get("domains") != list(DOMAINS):
        errors.append("domains must exactly match the broad-CAS domain catalog")
    if data.get("evidence_classes") != list(EVIDENCE_CLASSES):
        errors.append("evidence_classes must exactly match the scientific contract")
    profile = data.get("release_profile")
    if _exact_fields(
        profile,
        {"id", "required_domains", "required_families"},
        "release_profile",
        errors,
    ):
        if profile["id"] != "broad_cas":
            errors.append("release_profile.id must be broad_cas")
        if profile["required_domains"] != list(DOMAINS):
            errors.append("release_profile.required_domains must match the domain catalog")
        if profile["required_families"] != list(REQUIRED_CATALOG):
            errors.append("release_profile.required_families must match the broad-CAS catalog")

    anchors = data.get("anchors")
    if not isinstance(anchors, dict) or not anchors:
        errors.append("anchors must be a nonempty object")
        anchors = {}
    for anchor_id, anchor in anchors.items():
        _validate_anchor(anchor_id, anchor, root, errors)
    _validate_registries(data, errors)
    _validate_profiles(data, errors)
    if errors:
        return errors, []
    rows, used = _resolve_rows(data, root, errors)

    for registry in (
        "status_profiles",
        "arities",
        "shape_rules",
        "evidence_rules",
        "behaviors",
        "oracles",
        "comparators",
        "benchmarks",
        "platforms",
    ):
        entries = data.get(registry, {})
        if isinstance(entries, dict):
            unused = set(entries) - used[registry]
            if unused:
                errors.append(f"unused {registry}: {sorted(unused)}")

    spellings = defaultdict(list)
    for row in rows:
        spellings[row["spelling"]].append(row["operation_id"])
    actual_overloads = {
        spelling: sorted(set(operation_ids))
        for spelling, operation_ids in spellings.items()
        if len(set(operation_ids)) > 1
    }
    declared = data.get("declared_overloads")
    if not isinstance(declared, dict):
        errors.append("declared_overloads must be an object")
        declared = {}
    else:
        for spelling, operation_ids in declared.items():
            if not isinstance(spelling, str) or not spelling or not _strings(operation_ids):
                errors.append("declared_overloads entries require a spelling and operation ids")
            elif operation_ids != sorted(set(operation_ids)) or len(operation_ids) < 2:
                errors.append(f"declared overload {spelling!r} must be sorted unique ids")
    if declared != actual_overloads:
        errors.append(
            f"declared_overloads must exactly match real duplicate spellings: {actual_overloads}"
        )

    referenced_anchors = set()
    for row in rows:
        for refs in row["evidence"].values():
            referenced_anchors.update(refs)
    known_operations = {row["operation_id"] for row in rows}
    for anchor_id, anchor in anchors.items():
        unknown_bindings = set(anchor["operations"]) - {"*"} - known_operations
        if unknown_bindings:
            errors.append(
                f"anchor {anchor_id}: unknown operation bindings {sorted(unknown_bindings)}"
            )
    unused_anchors = set(anchors) - referenced_anchors
    if unused_anchors:
        errors.append(f"unused anchors: {sorted(unused_anchors)}")

    if len({row["id"] for row in rows}) != len(rows):
        errors.append("expanded row ids must be unique")
    covered_domains = {domain for row in rows for domain in row["domains"]}
    if covered_domains != set(DOMAINS):
        errors.append(
            f"expanded rows do not cover domains {sorted(set(DOMAINS) - covered_domains)}"
        )
    return errors, rows


def load_and_validate(path: Path, root: Path) -> tuple[list[str], list[dict[str, Any]]]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return [f"inventory not found: {path}"], []
    except UnicodeDecodeError:
        return [f"inventory is not UTF-8: {path}"], []
    except OSError as exc:
        return [f"cannot read inventory {path}: {exc}"], []
    except json.JSONDecodeError as exc:
        return [f"invalid JSON at {exc.lineno}:{exc.colno}: {exc.msg}"], []
    return validate_inventory(data, root)


def summarize(rows: list[dict[str, Any]]) -> str:
    operation_count = len({row["operation_id"] for row in rows})
    family_count = len({row["family"] for row in rows})
    statuses = Counter(row["status"] for row in rows)
    status_text = ", ".join(f"{name}={statuses[name]}" for name in sorted(statuses))
    return f"{family_count} families, {operation_count} operations, {len(rows)} spelling rows ({status_text})"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    root = Path(__file__).resolve().parents[1]
    parser.add_argument(
        "inventory",
        nargs="?",
        type=Path,
        default=root / "impl" / "scientific-conformance.json",
    )
    parser.add_argument("--root", type=Path, default=root)
    parser.add_argument("--dump-expanded", type=Path)
    args = parser.parse_args()
    errors, rows = load_and_validate(args.inventory.resolve(), args.root.resolve())
    if errors:
        for error in errors:
            print(f"scientific-conformance: error: {error}")
        return 1
    if args.dump_expanded:
        args.dump_expanded.write_text(
            json.dumps(rows, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
    print(f"scientific-conformance: valid: {summarize(rows)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

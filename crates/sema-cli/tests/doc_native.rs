//! `sema doc` emits reflected native-module signatures (release contract §W3):
//! the registry-driven pages must appear beside the project's own module docs
//! and carry the rendered signatures the checker/LSP agree on.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn project() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sema-doc-native-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "\"\"\"Fixture module with $x^2$ and <img src=\"https://example.invalid/collect\">.\"\"\"\n\nimport math\n\ndef main(value: float) -> any !{}:\n    return math.sqrt(value)\n",
    )
    .unwrap();
    root
}

#[test]
fn canonical_stdlib_docs_reflect_supplemental_imports_without_changing_project_shadows() {
    let root = project();
    let out = root.join("canonical");
    let status = Command::new(env!("CARGO_BIN_EXE_sema"))
        .args(["doc", "--stdlib", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let page = fs::read_to_string(out.join("json.md")).unwrap();
    assert!(page.contains("json.dumps(value) -> str"), "{page}");
    assert!(
        page.contains("encode(value: any) -> str"),
        "source wrapper lost: {page}"
    );
    assert!(
        !page.contains("json.encode(value) -> str"),
        "overlap must retain source signature: {page}"
    );
    assert!(page.contains("- keywords: Rejected") && page.contains("- positional arity: 1..1"));
    assert!(page.contains("- effects: `fs.read`") && page.contains("- effects: `pure`"));
    fs::write(
        root.join("src/json.sema"),
        "pub def custom() -> int !{}:\n    return 17\n",
    )
    .unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("doc")
        .arg(&root)
        .status()
        .unwrap()
        .success());
    let shadow = fs::read_to_string(root.join("docs/api/json.md")).unwrap();
    assert!(
        shadow.contains("custom") && !shadow.contains("dumps"),
        "{shadow}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn doc_emits_native_registry_pages() {
    let root = project();
    let out = root.join("docs/api");
    let status = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("doc")
        .arg(&root)
        .arg("--html")
        .status()
        .unwrap();
    assert!(status.success(), "sema doc failed: {status}");

    let math = fs::read_to_string(out.join("native-math.md")).unwrap();
    for expected in [
        "### `math.atan2(y, x) -> float | Tensor`",
        "### `math.log(x, base?) -> float | Tensor`",
        "### `math.gcd(values...) -> int`",
        "### `math.pi: float`",
        "- domain: x >= 0",
        "- example: `math.factorial(12)`",
    ] {
        assert!(
            math.contains(expected),
            "native-math.md missing {expected:?}"
        );
    }

    let builtins = fs::read_to_string(out.join("native-builtins.md")).unwrap();
    for expected in [
        "### `QQ(value, denominator?) -> rational`",
        "### `embed(text) -> Tensor`",
        "- effects: `model.embed`",
        "### `shape(value) -> list[int]`",
        "### `dimension(value) -> list[int]`",
        "### `dimension_check(left, right) -> bool`",
        "### `simplify_unit(value) -> str`",
        "### `base_units() -> any`",
        "### `derived_units() -> any`",
        "### `unit_prefix(prefix) -> float`",
        "### `quantity_uncertainty(center, uncertainty) -> tuple[quantity, quantity]`",
        "### `physical_constant(name) -> quantity`",
    ] {
        assert!(
            builtins.contains(expected),
            "native-builtins.md missing {expected:?}"
        );
    }

    let lean = fs::read_to_string(out.join("native-lean.md")).unwrap();
    for expected in [
        "### `lean.check(source) -> LeanCheckResult`",
        "- effects: `proc.run`",
        "exact Lean 4.10.0",
    ] {
        assert!(
            lean.contains(expected),
            "native-lean.md missing {expected:?}"
        );
    }

    let smt = fs::read_to_string(out.join("native-smt.md")).unwrap();
    for expected in [
        "### `smt.solve(claim, logic) -> SmtResult`",
        "### `smt.check(claim, logic) -> SmtResult`",
        "### `smt.prove(claim, logic) -> SmtResult`",
        "### `smt.verify(claim, proof) -> SmtResult`",
        "solver-independent exhaustive native replay",
        "- effects: `proc.run`",
        "external unsat is explicitly unverified",
    ] {
        assert!(smt.contains(expected), "native-smt.md missing {expected:?}");
    }

    let cas = fs::read_to_string(out.join("native-cas.md")).unwrap();
    for expected in [
        "### `cas.simplify(source) -> CasResult`",
        "### `cas.differentiate(source, variable) -> CasResult`",
        "### `cas.integrate(source, variable) -> CasResult`",
        "### `cas.limit(source, variable, point) -> CasResult`",
        "### `cas.series(source, variable, point, order) -> CasResult`",
        "### `cas.laplace_transform(source, variable, target) -> CasResult`",
        "- effects: `proc.run`",
        "External CAS output is unverified",
        "SymPy 1.14.0",
    ] {
        assert!(cas.contains(expected), "native-cas.md missing {expected:?}");
    }

    let latex = fs::read_to_string(out.join("native-latex.md")).unwrap();
    for expected in [
        "### `latex.render(source) -> str`",
        "### `latex.of(value) -> str`",
        "pinned txm 0.1.4",
        "latex.render(latex.of(x)) is the pretty-print path",
    ] {
        assert!(
            latex.contains(expected),
            "native-latex.md missing {expected:?}"
        );
    }

    let equation = fs::read_to_string(out.join("native-equation.md")).unwrap();
    for expected in [
        "### `floor(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx`",
        "### `ceil(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx`",
        "### `round(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx`",
        "### `trunc(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx`",
        "### `fract(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx`",
        "### `jacobian(target) -> Matrix`",
        "### `hessian(target) -> Matrix`",
        "### `ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]`",
        "### `dae(residual, t0, y0, ydot0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]`",
        "### `poisson(source, x0, x1, left, right) -> Approx[Vec]`",
        "### `heat_equation(initial, diffusivity, dx, dt, steps, left, right) -> Approx[Vec]`",
        "### `wave_equation(initial, velocity, wave_speed, dx, dt, steps, left, right) -> Approx[Vec]`",
        "### `distance(left, right) -> float`",
        "### `geodesic(start, target, radius, segments) -> Matrix`",
        "### `coordinate_transform(matrix, point, offset) -> Vec`",
        "### `field.gradient(field, point, step) -> Vec`",
        "### `divergence(field, point, step) -> float`",
        "### `curl(field, point, step) -> Vec`",
        "### `laplacian(field, point, step) -> float`",
        "### `convex_hull(points) -> Matrix`",
        "### `affine_hull(points) -> Matrix`",
        "### `volume(vertices) -> float`",
        "### `sphere.exp(point, tangent, radius) -> Vec`",
        "### `betti_numbers(facets) -> list[int]`",
        "### `euler_characteristic(facets) -> int`",
        "### `simplicial_topology(facets) -> tuple[list[int], list[int], int]`",
        "### `finite_difference(values, order) -> list[int]`",
        "### `recurrence(initial, coefficients, count) -> list[int]`",
        "### `combinations(values, choose) -> list[list[int]]`",
        "### `permutations(values, length) -> list[list[int]]`",
        "### `integer_partitions(value) -> list[list[int]]`",
        "### `stirling_numbers(n, k, kind) -> int`",
        "### `mobius_inversion(values) -> list[int]`",
        "### `shortest_path(adjacency, source, target) -> tuple[float, list[int]]`",
        "### `connected_components(adjacency) -> list[list[int]]`",
        "### `max_flow(capacity, source, sink) -> float`",
        "### `matching(adjacency) -> list[list[int]]`",
        "### `coloring(adjacency) -> list[int]`",
        "### `graph_laplacian(adjacency) -> Matrix`",
        "### `orbit(update, initial, steps) -> Matrix`",
        "### `csp(domains, relations, max_solutions) -> list[list[int]]`",
        "### `solve_constraints(domains, relations, max_solutions) -> list[list[int]]`",
        "### `sat(domains, relations) -> bool`",
        "### `category_validate(category) -> bool`",
        "### `category_compose(category, after, before) -> int`",
        "### `category_hom(category, source, target) -> list[int]`",
        "### `category_isomorphisms(category) -> list[list[int]]`",
        "### `functor_validate(source, target, object_map, morphism_map) -> bool`",
        "### `natural_transformation_validate(source, target, left_objects, left_morphisms, right_objects, right_morphisms, components) -> bool`",
        "### `stlc_type(term, context) -> any`",
        "### `stlc_check(term, context, expected) -> bool`",
        "### `stlc_normalize(term, max_steps) -> any`",
        "### `stlc_definitional_equal(left, right, max_steps) -> bool`",
        "### `quadratic_program(quadratic, linear, coefficients, rhs, max_active_sets?) -> OptimizationResult`",
        "### `qp(quadratic, linear, coefficients, rhs, max_active_sets?) -> OptimizationResult`",
        "### `nonlinear_program(objective, initial, lower, upper, max_iterations, tolerance, method) -> OptimizationResult`",
        "### `nlp(objective, initial, lower, upper, max_iterations, tolerance, method) -> OptimizationResult`",
        "### `mixed_integer_program(objective, coefficients, rhs, integer_indices, max_nodes?) -> OptimizationResult`",
        "### `mip(objective, coefficients, rhs, integer_indices, max_nodes?) -> OptimizationResult`",
        "### `mod_inverse(value, modulus) -> int`",
        "### `crt(moduli, residues) -> tuple[int, int]`",
        "### `totient(value) -> int`",
        "### `divisors(value) -> list[int]`",
        "### `mobius(value) -> int`",
        "### `prove_bezout(left, right) -> ProofResult`",
        "### `verify_bezout(left, right, gcd, left_coefficient, right_coefficient) -> ProofResult`",
        "### `expectation(values) -> float`",
        "### `E(values) -> float`",
        "### `mean(values) -> float`",
        "### `variance(values) -> float`",
        "### `Var(values) -> float`",
        "### `std(values) -> float`",
        "### `covariance(left, right) -> float`",
        "### `Cov(left, right) -> float`",
        "### `correlation(left, right) -> float`",
        "### `Corr(left, right) -> float`",
        "### `entropy(values) -> float`",
        "### `H(values) -> float`",
        "### `cross_entropy(left, right) -> float`",
        "### `kl_divergence(left, right) -> float`",
        "### `D_KL(left, right) -> float`",
        "### `js_divergence(left, right) -> float`",
        "### `JS(left, right) -> float`",
        "### `dft(signal) -> Vec[float | complex]`",
        "### `DFT(signal) -> Vec[float | complex]`",
        "### `fft(signal) -> Vec[float | complex]`",
        "### `FFT(signal) -> Vec[float | complex]`",
        "### `ifft(signal) -> Vec[float | complex]`",
        "### `IFFT(signal) -> Vec[float | complex]`",
        "### `autocorrelation(signal) -> Vec[float | complex]`",
        "### `stft(signal, window_size, hop_size) -> Matrix[float | complex]`",
        "### `STFT(signal, window_size, hop_size) -> Matrix[float | complex]`",
        "### `wavelet(signal, levels) -> Vec[float | complex]`",
        "### `hilbert_transform(signal) -> Vec[float | complex]`",
        "### `radon_transform(image, angles) -> Matrix`",
        "### `convolution(left, right) -> Vec`",
        "### `convolve(left, right) -> Vec`",
        "### `cross_correlation(left, right) -> Vec`",
        "### `correlate(left, right) -> Vec`",
        "### `normal_pdf(x, loc, scale) -> float`",
        "### `normal_logpdf(x, loc, scale) -> float`",
        "### `normal_cdf(x, loc, scale) -> float`",
        "### `normal_sf(x, loc, scale) -> float`",
        "### `normal_logcdf(x, loc, scale) -> float`",
        "### `normal_logsf(x, loc, scale) -> float`",
        "### `normal_ppf(p, loc, scale) -> float`",
        "### `normal_logppf(log_p, loc, scale) -> float`",
        "### `normal_sample(loc, scale, count, seed) -> Vec`",
        "### `normal_moments(loc, scale) -> Vec`",
        "### `normal_fit(samples) -> Vec`",
        "### `normal_log_likelihood(samples, loc, scale) -> float`",
        "### `bernoulli_pmf(outcome, probability) -> float`",
        "### `bernoulli_cdf(outcome, probability) -> float`",
        "### `bernoulli_ppf(quantile, probability) -> int`",
        "### `bernoulli_sample(probability, count, seed) -> list[int]`",
        "### `bernoulli_moments(probability) -> Vec`",
        "### `bernoulli_fit(samples) -> float`",
        "### `bernoulli_log_likelihood(samples, probability) -> float`",
        "### `uniform_pdf(value, low, high) -> float`",
        "### `uniform_cdf(value, low, high) -> float`",
        "### `uniform_ppf(quantile, low, high) -> float`",
        "### `uniform_sample(low, high, count, seed) -> Vec`",
        "### `uniform_moments(low, high) -> Vec`",
        "### `uniform_fit(samples) -> Vec`",
        "### `uniform_log_likelihood(samples, low, high) -> float`",
        "### `exponential_pdf(value, rate) -> float`",
        "### `exponential_cdf(value, rate) -> float`",
        "### `exponential_ppf(quantile, rate) -> float`",
        "### `exponential_sample(rate, count, seed) -> Vec`",
        "### `exponential_moments(rate) -> Vec`",
        "### `exponential_fit(samples) -> float`",
        "### `exponential_log_likelihood(samples, rate) -> float`",
        "### `poisson_pmf(outcome, rate) -> float`",
        "### `poisson_cdf(outcome, rate) -> float`",
        "### `poisson_ppf(quantile, rate) -> int`",
        "### `poisson_sample(rate, count, seed) -> list[int]`",
        "### `poisson_moments(rate) -> Vec`",
        "### `poisson_fit(samples) -> float`",
        "### `poisson_log_likelihood(samples, rate) -> float`",
        "### `linear_regression(xs, ys) -> Vec`",
        "### `pearson_test(left, right) -> Vec`",
        "### `spearman_test(left, right) -> Vec`",
        "### `t_test_1samp(samples, expected_mean) -> Vec`",
        "### `t_test_ind(left, right) -> Vec`",
        "### `t_test_rel(left, right) -> Vec`",
        "### `chi_square_test(observed, expected) -> Vec`",
        "### `anova_oneway(groups) -> Vec`",
        "### `mann_whitney_u(left, right) -> Vec`",
        "### `ks_normal_test(samples, loc, scale) -> Vec`",
        "### `prime_nth(index) -> int`",
        "### `prime(index) -> int`",
        "### `prime_count(value) -> int`",
        "### `primepi(value) -> int`",
        "### `interpolate(xs, ys, x) -> int | rational | float`",
        "### `polynomial_interpolate(xs, ys) -> list[int | rational | float]`",
        "### `svd(matrix) -> tuple[Matrix[float | complex], Vec[float], Matrix[float | complex]]`",
        "### `rank(matrix) -> int`",
        "### `pinv(matrix) -> Matrix[float | complex]`",
        "### `least_squares(matrix, rhs) -> tuple[Vec[float | complex], float, int, Vec[float]]`",
        "### `cond(matrix) -> float`",
        "### `eigh(matrix) -> tuple[Vec[float], Matrix[float | complex]]`",
        "### `qr(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex]]`",
        "### `lu(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex], list[int]]`",
        "### `cholesky(matrix) -> Matrix[float | complex]`",
        "### `matrix_exp(matrix) -> Matrix[float | complex]`",
        "### `matrix_sqrt(matrix) -> Matrix[float | complex]`",
        "### `matrix_log(matrix) -> Matrix[float | complex]`",
        "### `solve(matrix, rhs) -> Vec[float | complex]`",
        "### `matmul(a, b) -> Matrix[float | complex]`",
        "### `matvec(a, x) -> Vec[float | complex]`",
        "### `sparse(rows, cols, row_indices, col_indices, values) -> SparseMatrix`",
        "### `sparse.matmul(matrix, operand) -> SparseMatrix | Vec | Matrix`",
        "### `sparse.solve(matrix, rhs) -> Vec`",
        "equation:` blocks",
    ] {
        assert!(
            equation.contains(expected),
            "native-equation.md missing {expected:?}"
        );
    }

    // The index links the native pages beside the project's own modules.
    let index = fs::read_to_string(out.join("index.md")).unwrap();
    assert!(index.contains("(main.md)"), "index missing project module");
    assert!(
        index.contains("## Native modules")
            && index.contains("(native-math.md)")
            && index.contains("(native-lean.md)")
            && index.contains("(native-smt.md)")
            && index.contains("(native-latex.md)"),
        "index missing native section: {index}"
    );

    let html = fs::read_to_string(out.join("main.html")).unwrap();
    for expected in [
        "Content-Security-Policy",
        "default-src 'none'; script-src 'none'",
        "<style id=\"sema-doc-style\">",
        "<pre><code class=\"language-sema\">",
        "<span class=\"math\" role=\"math\">x^2</span>",
        "<table>",
        "&lt;img src=&quot;[remote URL omitted]&quot;&gt;",
    ] {
        assert!(html.contains(expected), "main.html missing {expected:?}");
    }
    assert!(
        !html.contains("<script"),
        "main.html contains executable code"
    );
    for entry in fs::read_dir(&out).unwrap().flatten() {
        if entry
            .path()
            .extension()
            .is_some_and(|extension| extension == "html")
        {
            let rendered = fs::read_to_string(entry.path()).unwrap();
            assert!(
                !rendered.contains("http://") && !rendered.contains("https://"),
                "generated HTML contains a remote reference"
            );
        }
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn doc_reflects_executed_callback_parameter_metadata() {
    let root = project();
    let status = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("doc")
        .arg(&root)
        .status()
        .unwrap();
    assert!(status.success());
    let out = root.join("docs/api");
    let manifest = fs::read_to_string(out.join("native-signatures.json")).unwrap();
    let sema_runtime::Value::Dict(manifest) = sema_runtime::parse_json(&manifest).unwrap() else {
        panic!("manifest object")
    };
    let manifest = manifest.borrow();
    let sema_runtime::Value::List(rows) = manifest.get("signatures").unwrap() else {
        panic!("signature rows")
    };
    let rows = rows.borrow();
    for (name, expected) in [
        ("sorted", r#"{"kind":"keyword","name":"key"}"#),
        (
            "map",
            r#"{"index":0,"kind":"positional","name":"callback"}"#,
        ),
        (
            "filter",
            r#"{"index":0,"kind":"positional","name":"callback"}"#,
        ),
        (
            "stream.map",
            r#"{"index":1,"kind":"positional","name":"callback"}"#,
        ),
        (
            "Tensor.map",
            r#"{"index":0,"kind":"positional","name":"callback"}"#,
        ),
        ("math.sqrt", "null"),
    ] {
        let row = rows
            .iter()
            .find_map(|row| {
                let sema_runtime::Value::Dict(row) = row else {
                    return None;
                };
                let row = row.borrow();
                (row.get("qualified_name").unwrap().display() == name)
                    .then(|| row.get("callback_parameter").unwrap().clone())
            })
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(sema_runtime::encode_json(&row).unwrap(), expected, "{name}");
    }
}

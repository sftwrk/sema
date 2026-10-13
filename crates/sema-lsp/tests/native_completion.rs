//! Scripted LSP session over the real `sema-lsp` binary (stdio framing):
//! `math.` completions must come from the native signature registry (release
//! contract §W3) with signature `detail` and one-line `documentation`, and
//! must not fire without an `import math`.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

fn launch() -> (Child, ChildStdin, Receiver<Value>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sema-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sema-lsp");
    let stdin = child.stdin.take().expect("lsp stdin");
    let mut stdout = child.stdout.take().expect("lsp stdout");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        while let Some(message) = read_message(&mut stdout) {
            if sender.send(message).is_err() {
                break;
            }
        }
    });
    (child, stdin, receiver)
}

/// Parse one `Content-Length: N\r\n\r\n<body>` frame.
fn read_message(reader: &mut impl Read) -> Option<Value> {
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() > 4096 {
            return None;
        }
        reader.read_exact(&mut byte).ok()?;
        header.push(byte[0]);
    }
    let length: usize = std::str::from_utf8(&header)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length:"))
        .and_then(|value| value.trim().parse().ok())?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn send(stdin: &mut ChildStdin, message: Value) {
    let body = message.to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    stdin.flush().unwrap();
}

/// Wait for the response with this request id, skipping notifications.
fn response(receiver: &Receiver<Value>, id: i64) -> Value {
    loop {
        let message = receiver
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("timed out waiting for response {id}"));
        if message["id"].as_i64() == Some(id) {
            return message["result"].clone();
        }
    }
}

fn open_doc(stdin: &mut ChildStdin, uri: &str, text: &str) {
    send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "text": text}},
        }),
    );
}

fn complete(stdin: &mut ChildStdin, id: i64, uri: &str, line: u32, character: u32) {
    send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            },
        }),
    );
}

#[test]
fn embedded_json_completion_uses_actual_import_origin_and_stored_value_facts() {
    let root = std::env::temp_dir().join(format!(
        "sema-json-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    // A sibling's unfinished edit must not erase facts for the repaired buffer.
    std::fs::write(root.join("src/unfinished.sema"), "def unfinished(").unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let uri = format!("file://{}/src/main.sema", root.display());
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{"rootUri":format!("file://{}",root.display())}}),
    );
    response(&receiver, 1);
    let cases = [
        ("import json\ndef main() -> any !{}:\n    value = json.\n    return value\n", 2, "dumps"),
        ("import std.json as j\ndef main() -> any !{}:\n    value = j.\n    return value\n", 2, "dumps"),
        ("import json as j\ndef main() -> any !{}:\n    saved = j\n    value = saved.\n    return value\n", 3, "dumps"),
        ("from json import dumps as pack\ndef main() -> any !{}:\n    text = pack({})\n    value = text.\n    return value\n", 3, "upper"),
        ("from std.json import dumps\ndef main() -> any !{}:\n    saved = dumps\n    text = saved({})\n    value = text.\n    return value\n", 4, "upper"),
    ];
    for (index, (text, line, expected)) in cases.into_iter().enumerate() {
        std::fs::write(root.join("src/main.sema"), text).unwrap();
        open_doc(&mut stdin, &uri, text);
        let id = index as i64 + 2;
        complete(
            &mut stdin,
            id,
            &uri,
            line,
            text.lines().nth(line as usize).unwrap().len() as u32,
        );
        let result = response(&receiver, id);
        let items = result.as_array().unwrap();
        assert!(
            items.iter().any(|item| item["label"] == expected),
            "{text}\n{result}"
        );
        if expected == "dumps" {
            let wrapper = items.iter().find(|item| item["label"] == "encode").unwrap();
            assert!(
                wrapper["detail"].as_str().unwrap().contains("value: any"),
                "{wrapper}"
            );
            assert!(
                items
                    .iter()
                    .any(|item| item["detail"] == "json.dumps(value) -> str"),
                "{result}"
            );
        }
    }
    let text = "import json\ndef main(json: dict[str, int]) -> any !{}:\n    value = json.\n    return value\n";
    open_doc(&mut stdin, &uri, text);
    complete(
        &mut stdin,
        20,
        &uri,
        2,
        text.lines().nth(2).unwrap().len() as u32,
    );
    let result = response(&receiver, 20);
    assert!(
        !result
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "dumps"),
        "lexical shadow: {result}"
    );
    std::fs::write(root.join("src/json.sema"), "pub def own() -> int !{}:\n    return 17\ndef dumps(value: any) -> str !{}:\n    return \"private\"\n").unwrap();
    let text = "import json\ndef main() -> any !{}:\n    value = json.\n    return value\n";
    open_doc(&mut stdin, &uri, text);
    complete(
        &mut stdin,
        21,
        &uri,
        2,
        text.lines().nth(2).unwrap().len() as u32,
    );
    let result = response(&receiver, 21);
    assert!(
        !result
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "dumps"),
        "project/private shadow: {result}"
    );
    // An invalid provider still occupies its physical name; skipping its AST
    // must not turn either import spelling into the embedded JSON namespace.
    std::fs::write(root.join("src/json.sema"), "pub def unfinished(").unwrap();
    for (id, text) in [
        (
            22,
            "import json\ndef main() -> any !{}:\n    value = json.\n    return value\n",
        ),
        (
            23,
            "import std.json as j\ndef main() -> any !{}:\n    value = j.\n    return value\n",
        ),
    ] {
        open_doc(&mut stdin, &uri, text);
        complete(
            &mut stdin,
            id,
            &uri,
            2,
            text.lines().nth(2).unwrap().len() as u32,
        );
        let result = response(&receiver, id);
        assert!(
            !result
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == "dumps"),
            "invalid project provider gained an embedded export: {result}"
        );
    }
    std::fs::create_dir_all(root.join(".sema/packages/vendor/src")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join(".sema"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
    }
    std::fs::write(
        root.join(".sema/packages/vendor/src/json.sema"),
        "pub def unfinished(",
    )
    .unwrap();
    let text =
        "import vendor.json as json\ndef main() -> any !{}:\n    value = json.\n    return value\n";
    open_doc(&mut stdin, &uri, text);
    complete(
        &mut stdin,
        24,
        &uri,
        2,
        text.lines().nth(2).unwrap().len() as u32,
    );
    let result = response(&receiver, 24);
    assert!(
        !result
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "dumps"),
        "invalid installed provider gained an embedded export: {result}"
    );
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "id":30, "method":"shutdown", "params":{}}),
    );
    response(&receiver, 30);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "method":"exit", "params":{}}),
    );
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn math_completions_come_from_the_registry() {
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    response(&receiver, 1);

    // Cursor right after `math.` in a document that imports math.
    let uri = "file:///native-completion/src/main.sema";
    let text = "import math\n\ndef main() -> any !{}:\n    x = math.\n    return x\n";
    open_doc(&mut stdin, uri, text);
    complete(&mut stdin, 2, uri, 3, 13);
    let items = response(&receiver, 2);
    let items = items.as_array().expect("completion items array");

    let math_members =
        sema_runtime::native_registry::members(sema_runtime::native_registry::NativeModule::Math)
            .count();
    assert_eq!(
        items.len(),
        math_members,
        "expected exactly the registry's math rows"
    );

    let sqrt = items
        .iter()
        .find(|item| item["label"] == "sqrt")
        .expect("sqrt item");
    assert_eq!(sqrt["detail"], "math.sqrt(x) -> float | Tensor");
    assert_eq!(sqrt["documentation"], "Square root.");
    assert_eq!(sqrt["kind"], 3, "functions use CompletionItemKind.Function");

    let pi = items
        .iter()
        .find(|item| item["label"] == "pi")
        .expect("pi item");
    assert_eq!(pi["detail"], "math.pi: float");
    assert_eq!(pi["kind"], 21, "constants use CompletionItemKind.Constant");

    let atan2 = items
        .iter()
        .find(|item| item["label"] == "atan2")
        .expect("atan2 item");
    assert_eq!(atan2["detail"], "math.atan2(y, x) -> float | Tensor");

    // Without `import math` the member completion must not fire: the generic
    // keyword/symbol list comes back instead (no registry `sqrt` item).
    let unimported = "def main() -> any !{}:\n    x = math.\n    return x\n";
    let uri2 = "file:///native-completion/src/other.sema";
    open_doc(&mut stdin, uri2, unimported);
    complete(&mut stdin, 3, uri2, 1, 13);
    let fallback = response(&receiver, 3);
    let fallback = fallback.as_array().expect("fallback items array");
    assert!(
        fallback.iter().any(|item| item["label"] == "def"),
        "fallback should be the keyword list"
    );
    assert!(
        !fallback.iter().any(|item| item["label"] == "sqrt"),
        "registry items must not leak without the import"
    );

    // Ambient registry-backed constructors ride the general completion list.
    assert!(
        fallback
            .iter()
            .any(|item| item["label"] == "QQ"
                && item["detail"] == "QQ(value, denominator?) -> rational"),
        "QQ constructor missing from general completions"
    );
    for (label, detail) in [
        ("modint", "modint(value, modulus) -> modint"),
        ("Modular", "Modular(value, modulus) -> modint"),
    ] {
        let item = fallback
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("{label} constructor missing from general completions"));
        assert_eq!(item["detail"], detail);
        assert_eq!(item["kind"], 4);
        assert_eq!(
            item["documentation"],
            "Canonical exact residue class with checked same-modulus arithmetic, inverses, and powers."
        );
    }
    for (label, detail) in [
        ("dimension", "dimension(value) -> list[int]"),
        ("dimension_check", "dimension_check(left, right) -> bool"),
        ("simplify_unit", "simplify_unit(value) -> str"),
        ("base_units", "base_units() -> any"),
        ("derived_units", "derived_units() -> any"),
        ("unit_prefix", "unit_prefix(prefix) -> float"),
        (
            "quantity_uncertainty",
            "quantity_uncertainty(center, uncertainty) -> tuple[quantity, quantity]",
        ),
        ("physical_constant", "physical_constant(name) -> quantity"),
    ] {
        let item = fallback
            .iter()
            .find(|item| item["label"] == label)
            .unwrap_or_else(|| panic!("{label} unit API missing from general completions"));
        assert_eq!(item["detail"], detail);
    }
    for (label, detail) in [
        (
            "floor",
            "floor(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx",
        ),
        (
            "ceil",
            "ceil(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx",
        ),
        (
            "round",
            "round(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx",
        ),
        (
            "trunc",
            "trunc(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx",
        ),
        (
            "fract",
            "fract(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx",
        ),
        ("dft", "dft(signal) -> Vec[float | complex]"),
        ("DFT", "DFT(signal) -> Vec[float | complex]"),
        ("fft", "fft(signal) -> Vec[float | complex]"),
        ("FFT", "FFT(signal) -> Vec[float | complex]"),
        ("ifft", "ifft(signal) -> Vec[float | complex]"),
        ("IFFT", "IFFT(signal) -> Vec[float | complex]"),
        (
            "autocorrelation",
            "autocorrelation(signal) -> Vec[float | complex]",
        ),
        (
            "stft",
            "stft(signal, window_size, hop_size) -> Matrix[float | complex]",
        ),
        (
            "STFT",
            "STFT(signal, window_size, hop_size) -> Matrix[float | complex]",
        ),
        ("wavelet", "wavelet(signal, levels) -> Vec[float | complex]"),
        (
            "hilbert_transform",
            "hilbert_transform(signal) -> Vec[float | complex]",
        ),
        (
            "radon_transform",
            "radon_transform(image, angles) -> Matrix",
        ),
        ("convolution", "convolution(left, right) -> Vec"),
        ("convolve", "convolve(left, right) -> Vec"),
        ("cross_correlation", "cross_correlation(left, right) -> Vec"),
        ("correlate", "correlate(left, right) -> Vec"),
        ("normal_pdf", "normal_pdf(x, loc, scale) -> float"),
        ("normal_logpdf", "normal_logpdf(x, loc, scale) -> float"),
        ("normal_cdf", "normal_cdf(x, loc, scale) -> float"),
        ("normal_sf", "normal_sf(x, loc, scale) -> float"),
        ("normal_logcdf", "normal_logcdf(x, loc, scale) -> float"),
        ("normal_logsf", "normal_logsf(x, loc, scale) -> float"),
        ("normal_ppf", "normal_ppf(p, loc, scale) -> float"),
        ("normal_logppf", "normal_logppf(log_p, loc, scale) -> float"),
        (
            "normal_sample",
            "normal_sample(loc, scale, count, seed) -> Vec",
        ),
        ("normal_moments", "normal_moments(loc, scale) -> Vec"),
        ("normal_fit", "normal_fit(samples) -> Vec"),
        (
            "normal_log_likelihood",
            "normal_log_likelihood(samples, loc, scale) -> float",
        ),
        (
            "bernoulli_pmf",
            "bernoulli_pmf(outcome, probability) -> float",
        ),
        (
            "bernoulli_cdf",
            "bernoulli_cdf(outcome, probability) -> float",
        ),
        (
            "bernoulli_ppf",
            "bernoulli_ppf(quantile, probability) -> int",
        ),
        (
            "bernoulli_sample",
            "bernoulli_sample(probability, count, seed) -> list[int]",
        ),
        ("bernoulli_moments", "bernoulli_moments(probability) -> Vec"),
        ("bernoulli_fit", "bernoulli_fit(samples) -> float"),
        (
            "bernoulli_log_likelihood",
            "bernoulli_log_likelihood(samples, probability) -> float",
        ),
        ("uniform_pdf", "uniform_pdf(value, low, high) -> float"),
        ("uniform_cdf", "uniform_cdf(value, low, high) -> float"),
        ("uniform_ppf", "uniform_ppf(quantile, low, high) -> float"),
        (
            "uniform_sample",
            "uniform_sample(low, high, count, seed) -> Vec",
        ),
        ("uniform_moments", "uniform_moments(low, high) -> Vec"),
        ("uniform_fit", "uniform_fit(samples) -> Vec"),
        (
            "uniform_log_likelihood",
            "uniform_log_likelihood(samples, low, high) -> float",
        ),
        ("exponential_pdf", "exponential_pdf(value, rate) -> float"),
        ("exponential_cdf", "exponential_cdf(value, rate) -> float"),
        (
            "exponential_ppf",
            "exponential_ppf(quantile, rate) -> float",
        ),
        (
            "exponential_sample",
            "exponential_sample(rate, count, seed) -> Vec",
        ),
        ("exponential_moments", "exponential_moments(rate) -> Vec"),
        ("exponential_fit", "exponential_fit(samples) -> float"),
        (
            "exponential_log_likelihood",
            "exponential_log_likelihood(samples, rate) -> float",
        ),
        ("poisson_pmf", "poisson_pmf(outcome, rate) -> float"),
        ("poisson_cdf", "poisson_cdf(outcome, rate) -> float"),
        ("poisson_ppf", "poisson_ppf(quantile, rate) -> int"),
        (
            "poisson_sample",
            "poisson_sample(rate, count, seed) -> list[int]",
        ),
        ("poisson_moments", "poisson_moments(rate) -> Vec"),
        ("poisson_fit", "poisson_fit(samples) -> float"),
        (
            "poisson_log_likelihood",
            "poisson_log_likelihood(samples, rate) -> float",
        ),
        ("linear_regression", "linear_regression(xs, ys) -> Vec"),
        ("pearson_test", "pearson_test(left, right) -> Vec"),
        ("spearman_test", "spearman_test(left, right) -> Vec"),
        (
            "t_test_1samp",
            "t_test_1samp(samples, expected_mean) -> Vec",
        ),
        ("t_test_ind", "t_test_ind(left, right) -> Vec"),
        ("t_test_rel", "t_test_rel(left, right) -> Vec"),
        (
            "chi_square_test",
            "chi_square_test(observed, expected) -> Vec",
        ),
        ("anova_oneway", "anova_oneway(groups) -> Vec"),
        ("mann_whitney_u", "mann_whitney_u(left, right) -> Vec"),
        (
            "ks_normal_test",
            "ks_normal_test(samples, loc, scale) -> Vec",
        ),
        ("prime_nth", "prime_nth(index) -> int"),
        ("prime", "prime(index) -> int"),
        ("prime_count", "prime_count(value) -> int"),
        ("primepi", "primepi(value) -> int"),
        (
            "interpolate",
            "interpolate(xs, ys, x) -> int | rational | float",
        ),
        (
            "polynomial_interpolate",
            "polynomial_interpolate(xs, ys) -> list[int | rational | float]",
        ),
        (
            "svd",
            "svd(matrix) -> tuple[Matrix[float | complex], Vec[float], Matrix[float | complex]]",
        ),
        ("rank", "rank(matrix) -> int"),
        ("pinv", "pinv(matrix) -> Matrix[float | complex]"),
        (
            "least_squares",
            "least_squares(matrix, rhs) -> tuple[Vec[float | complex], float, int, Vec[float]]",
        ),
        ("cond", "cond(matrix) -> float"),
        (
            "eigh",
            "eigh(matrix) -> tuple[Vec[float], Matrix[float | complex]]",
        ),
        (
            "qr",
            "qr(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex]]",
        ),
        (
            "lu",
            "lu(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex], list[int]]",
        ),
        ("cholesky", "cholesky(matrix) -> Matrix[float | complex]"),
        (
            "matrix_exp",
            "matrix_exp(matrix) -> Matrix[float | complex]",
        ),
        (
            "matrix_sqrt",
            "matrix_sqrt(matrix) -> Matrix[float | complex]",
        ),
        (
            "matrix_log",
            "matrix_log(matrix) -> Matrix[float | complex]",
        ),
        ("solve", "solve(matrix, rhs) -> Vec[float | complex]"),
        ("matmul", "matmul(a, b) -> Matrix[float | complex]"),
        ("matvec", "matvec(a, x) -> Vec[float | complex]"),
        (
            "sparse",
            "sparse(rows, cols, row_indices, col_indices, values) -> SparseMatrix",
        ),
        (
            "sparse.matmul",
            "sparse.matmul(matrix, operand) -> SparseMatrix | Vec | Matrix",
        ),
        ("sparse.solve", "sparse.solve(matrix, rhs) -> Vec"),
        (
            "dae",
            "dae(residual, t0, y0, ydot0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]",
        ),
        (
            "poisson",
            "poisson(source, x0, x1, left, right) -> Approx[Vec]",
        ),
        (
            "heat_equation",
            "heat_equation(initial, diffusivity, dx, dt, steps, left, right) -> Approx[Vec]",
        ),
        (
            "wave_equation",
            "wave_equation(initial, velocity, wave_speed, dx, dt, steps, left, right) -> Approx[Vec]",
        ),
        ("distance", "distance(left, right) -> float"),
        (
            "geodesic",
            "geodesic(start, target, radius, segments) -> Matrix",
        ),
        (
            "coordinate_transform",
            "coordinate_transform(matrix, point, offset) -> Vec",
        ),
        (
            "field.gradient",
            "field.gradient(field, point, step) -> Vec",
        ),
        ("divergence", "divergence(field, point, step) -> float"),
        ("curl", "curl(field, point, step) -> Vec"),
        ("laplacian", "laplacian(field, point, step) -> float"),
        ("convex_hull", "convex_hull(points) -> Matrix"),
        ("affine_hull", "affine_hull(points) -> Matrix"),
        ("volume", "volume(vertices) -> float"),
        (
            "sphere.exp",
            "sphere.exp(point, tangent, radius) -> Vec",
        ),
        ("betti_numbers", "betti_numbers(facets) -> list[int]"),
        (
            "euler_characteristic",
            "euler_characteristic(facets) -> int",
        ),
        (
            "simplicial_topology",
            "simplicial_topology(facets) -> tuple[list[int], list[int], int]",
        ),
        (
            "finite_difference",
            "finite_difference(values, order) -> list[int]",
        ),
        (
            "recurrence",
            "recurrence(initial, coefficients, count) -> list[int]",
        ),
        (
            "combinations",
            "combinations(values, choose) -> list[list[int]]",
        ),
        (
            "permutations",
            "permutations(values, length) -> list[list[int]]",
        ),
        (
            "integer_partitions",
            "integer_partitions(value) -> list[list[int]]",
        ),
        ("stirling_numbers", "stirling_numbers(n, k, kind) -> int"),
        (
            "mobius_inversion",
            "mobius_inversion(values) -> list[int]",
        ),
        (
            "shortest_path",
            "shortest_path(adjacency, source, target) -> tuple[float, list[int]]",
        ),
        (
            "connected_components",
            "connected_components(adjacency) -> list[list[int]]",
        ),
        ("max_flow", "max_flow(capacity, source, sink) -> float"),
        ("matching", "matching(adjacency) -> list[list[int]]"),
        ("coloring", "coloring(adjacency) -> list[int]"),
        (
            "graph_laplacian",
            "graph_laplacian(adjacency) -> Matrix",
        ),
        ("orbit", "orbit(update, initial, steps) -> Matrix"),
        (
            "csp",
            "csp(domains, relations, max_solutions) -> list[list[int]]",
        ),
        (
            "solve_constraints",
            "solve_constraints(domains, relations, max_solutions) -> list[list[int]]",
        ),
        ("sat", "sat(domains, relations) -> bool"),
        (
            "category_validate",
            "category_validate(category) -> bool",
        ),
        (
            "category_compose",
            "category_compose(category, after, before) -> int",
        ),
        (
            "category_hom",
            "category_hom(category, source, target) -> list[int]",
        ),
        (
            "category_isomorphisms",
            "category_isomorphisms(category) -> list[list[int]]",
        ),
        (
            "functor_validate",
            "functor_validate(source, target, object_map, morphism_map) -> bool",
        ),
        (
            "natural_transformation_validate",
            "natural_transformation_validate(source, target, left_objects, left_morphisms, right_objects, right_morphisms, components) -> bool",
        ),
        ("stlc_type", "stlc_type(term, context) -> any"),
        (
            "stlc_check",
            "stlc_check(term, context, expected) -> bool",
        ),
        (
            "stlc_normalize",
            "stlc_normalize(term, max_steps) -> any",
        ),
        (
            "stlc_definitional_equal",
            "stlc_definitional_equal(left, right, max_steps) -> bool",
        ),
        (
            "quadratic_program",
            "quadratic_program(quadratic, linear, coefficients, rhs, max_active_sets?) -> OptimizationResult",
        ),
        (
            "qp",
            "qp(quadratic, linear, coefficients, rhs, max_active_sets?) -> OptimizationResult",
        ),
        (
            "nonlinear_program",
            "nonlinear_program(objective, initial, lower, upper, max_iterations, tolerance, method) -> OptimizationResult",
        ),
        (
            "nlp",
            "nlp(objective, initial, lower, upper, max_iterations, tolerance, method) -> OptimizationResult",
        ),
        (
            "mixed_integer_program",
            "mixed_integer_program(objective, coefficients, rhs, integer_indices, max_nodes?) -> OptimizationResult",
        ),
        (
            "mip",
            "mip(objective, coefficients, rhs, integer_indices, max_nodes?) -> OptimizationResult",
        ),
    ] {
        assert!(
            fallback
                .iter()
                .any(|item| item["label"] == label && item["detail"] == detail),
            "{label} missing from registry-backed completions"
        );
    }
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "ode"
                && item["detail"]
                    == "ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]"
        }),
        "parameterized ODE operator missing from registry-backed general completions"
    );
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "jvp" && item["detail"] == "jvp(target, tangent) -> float | Vec"
        }),
        "JVP equation operator missing from registry-backed general completions"
    );
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "linear_program"
                && item["detail"]
                    == "linear_program(objective, coefficients, rhs, max_iterations?) -> LinearProgramResult"
        }) && fallback.iter().any(|item| {
            item["label"] == "lp"
                && item["detail"]
                    == "lp(objective, coefficients, rhs, max_iterations?) -> LinearProgramResult"
        }),
        "bounded LP operators missing from registry-backed general completions"
    );
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "crt" && item["detail"] == "crt(moduli, residues) -> tuple[int, int]"
        }) && fallback.iter().any(|item| {
            item["label"] == "mod_inverse" && item["detail"] == "mod_inverse(value, modulus) -> int"
        }) && fallback.iter().any(|item| {
            item["label"] == "totient" && item["detail"] == "totient(value) -> int"
        }) && fallback.iter().any(|item| {
            item["label"] == "next_prime" && item["detail"] == "next_prime(value) -> int"
        }) && fallback.iter().any(|item| {
            item["label"] == "prev_prime" && item["detail"] == "prev_prime(value) -> int"
        }) && fallback.iter().any(|item| {
            item["label"] == "divisors" && item["detail"] == "divisors(value) -> list[int]"
        }) && fallback.iter().any(|item| {
            item["label"] == "divisor_count" && item["detail"] == "divisor_count(value) -> int"
        }) && fallback
            .iter()
            .any(|item| { item["label"] == "mobius" && item["detail"] == "mobius(value) -> int" }),
        "bounded number-theory operators missing from registry-backed completions"
    );
    for (label, detail) in [
        ("expectation", "expectation(values) -> float"),
        ("E", "E(values) -> float"),
        ("mean", "mean(values) -> float"),
        ("variance", "variance(values) -> float"),
        ("Var", "Var(values) -> float"),
        ("std", "std(values) -> float"),
        ("covariance", "covariance(left, right) -> float"),
        ("Cov", "Cov(left, right) -> float"),
        ("correlation", "correlation(left, right) -> float"),
        ("Corr", "Corr(left, right) -> float"),
        ("entropy", "entropy(values) -> float"),
        ("H", "H(values) -> float"),
        ("cross_entropy", "cross_entropy(left, right) -> float"),
        ("kl_divergence", "kl_divergence(left, right) -> float"),
        ("D_KL", "D_KL(left, right) -> float"),
        ("js_divergence", "js_divergence(left, right) -> float"),
        ("JS", "JS(left, right) -> float"),
    ] {
        assert!(
            fallback
                .iter()
                .any(|item| item["label"] == label && item["detail"] == detail),
            "{label} missing from registry-backed completions"
        );
    }
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "prove_bezout"
                && item["detail"] == "prove_bezout(left, right) -> ProofResult"
        }),
        "Bézout proof operator missing from registry-backed completions"
    );
    assert!(
        fallback.iter().any(|item| {
            item["label"] == "verify_bezout"
                && item["detail"]
                    == "verify_bezout(left, right, gcd, left_coefficient, right_coefficient) -> ProofResult"
        }),
        "Bézout certificate replay operator missing from registry-backed completions"
    );

    let lean_uri = "file:///native-completion/src/lean.sema";
    let lean_text =
        "import lean\n\ndef main() -> any !{proc.run}:\n    result = lean.\n    return result\n";
    open_doc(&mut stdin, lean_uri, lean_text);
    complete(&mut stdin, 4, lean_uri, 3, 18);
    let lean_items = response(&receiver, 4);
    let lean_items = lean_items.as_array().expect("Lean completion items array");
    assert_eq!(lean_items.len(), 2, "Lean registry has two public members");
    assert_eq!(lean_items[0]["label"], "check");
    assert_eq!(
        lean_items[0]["detail"],
        "lean.check(source) -> LeanCheckResult"
    );
    assert_eq!(lean_items[0]["kind"], 3);
    assert_eq!(lean_items[1]["label"], "is_verified");
    assert_eq!(
        lean_items[1]["detail"],
        "lean.is_verified(evidence) -> bool"
    );
    assert_eq!(lean_items[1]["kind"], 3);

    let smt_uri = "file:///native-completion/src/smt.sema";
    let smt_text =
        "import smt\n\ndef main() -> any !{proc.run}:\n    result = smt.\n    return result\n";
    open_doc(&mut stdin, smt_uri, smt_text);
    complete(&mut stdin, 5, smt_uri, 3, 17);
    let smt_items = response(&receiver, 5);
    let smt_items = smt_items.as_array().expect("SMT completion items array");
    assert_eq!(smt_items.len(), 4, "SMT registry has four public members");
    assert_eq!(smt_items[0]["label"], "solve");
    assert_eq!(
        smt_items[0]["detail"],
        "smt.solve(claim, logic) -> SmtResult"
    );
    assert_eq!(smt_items[1]["label"], "check");
    assert_eq!(
        smt_items[1]["detail"],
        "smt.check(claim, logic) -> SmtResult"
    );
    assert_eq!(smt_items[2]["label"], "prove");
    assert_eq!(
        smt_items[2]["detail"],
        "smt.prove(claim, logic) -> SmtResult"
    );
    assert_eq!(smt_items[3]["label"], "verify");
    assert_eq!(
        smt_items[3]["detail"],
        "smt.verify(claim, proof) -> SmtResult"
    );

    let cas_uri = "file:///native-completion/src/cas.sema";
    let cas_text =
        "import cas\n\ndef main() -> any !{proc.run}:\n    result = cas.\n    return result\n";
    open_doc(&mut stdin, cas_uri, cas_text);
    complete(&mut stdin, 6, cas_uri, 3, 17);
    let cas_items = response(&receiver, 6);
    let cas_items = cas_items.as_array().expect("CAS completion items array");
    assert_eq!(cas_items.len(), 19, "CAS registry has 19 public members");
    assert_eq!(cas_items[0]["label"], "simplify");
    assert_eq!(cas_items[0]["detail"], "cas.simplify(source) -> CasResult");
    assert_eq!(cas_items[5]["label"], "differentiate");
    assert_eq!(
        cas_items[5]["detail"],
        "cas.differentiate(source, variable) -> CasResult"
    );
    assert_eq!(cas_items[18]["label"], "product");
    assert_eq!(
        cas_items[18]["detail"],
        "cas.product(source, variable, lower, upper) -> CasResult"
    );

    let latex_uri = "file:///native-completion/src/latex.sema";
    let latex_text =
        "import latex\n\ndef main() -> any !{}:\n    block = latex.\n    return block\n";
    open_doc(&mut stdin, latex_uri, latex_text);
    complete(&mut stdin, 7, latex_uri, 3, 18);
    let latex_items = response(&receiver, 7);
    let latex_items = latex_items
        .as_array()
        .expect("latex completion items array");
    assert_eq!(
        latex_items.len(),
        2,
        "latex registry has two public members"
    );
    assert_eq!(latex_items[0]["label"], "render");
    assert_eq!(latex_items[0]["detail"], "latex.render(source) -> str");
    assert_eq!(latex_items[0]["kind"], 3);
    assert_eq!(latex_items[1]["label"], "of");
    assert_eq!(latex_items[1]["detail"], "latex.of(value) -> str");
    assert_eq!(latex_items[1]["kind"], 3);

    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": {}}),
    );
    response(&receiver, 9);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "exit", "params": {}}),
    );
    let status = child.wait().expect("lsp exit");
    assert!(status.success(), "sema-lsp exited with {status}");
}

#[test]
fn native_completion_tracks_aliases_receivers_and_lexical_shadows() {
    let (mut child, mut stdin, receiver) = launch();
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{}}),
    );
    response(&receiver, 1);
    let cases = [
        ("import math as m\n\ndef main() -> any !{}:\n    value = m.\n    return value\n", 3, Some("sin")),
        ("def main() -> any !{}:\n    value = fs.\n    return value\n", 1, Some("write")),
        ("def main() -> any !{}:\n    value = log.\n    return value\n", 1, Some("info")),
        ("def main() -> any !{}:\n    q = 2s\n    value = q.\n    return value\n", 2, Some("value_in")),
        ("import physics as p\n\ndef main() -> any !{}:\n    value = p.\n    return value\n", 3, Some("particles")),
        ("def main() -> any !{}:\n    values = [1, 2]\n    value = values.\n    return value\n", 2, Some("append")),
        ("import math\n\ndef use(math: any) -> any !{}:\n    value = math.\n    return value\ndef main() -> None !{}:\n    return None\n", 3, None),
        ("import math\n\ndef main(flag: bool) -> any !{}:\n    if flag:\n        math = {}\n    value = math.\n    return value\n", 5, None),
        ("import math\n\ndef main() -> any !{}:\n    for value in []:\n        math = {}\n    value = math.\n    return value\n", 5, None),
    ];
    for (index, (text, line, expected)) in cases.iter().enumerate() {
        let uri = format!("file:///native-closure/{index}.sema");
        open_doc(&mut stdin, &uri, text);
        let id = index as i64 + 2;
        let character = text.lines().nth(*line as usize).unwrap().len() as u32;
        complete(&mut stdin, id, &uri, *line, character);
        let result = response(&receiver, id);
        let items = result.as_array().unwrap();
        assert!(
            !items.iter().any(|item| item["label"] == "*"),
            "schema wildcard is not a valid inserted member: {result}"
        );
        if let Some(expected) = expected {
            assert!(
                items.iter().any(|item| item["label"] == *expected),
                "{text}\n{result}"
            );
        } else {
            assert!(
                !items.iter().any(|item| item["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.starts_with("math."))),
                "{result}"
            );
        }
    }
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "id":20, "method":"shutdown", "params":{}}),
    );
    response(&receiver, 20);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0", "method":"exit", "params":{}}),
    );
    assert!(child.wait().unwrap().success());
}

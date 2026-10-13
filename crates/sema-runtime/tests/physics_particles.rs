//! `physics.particles` end to end (docs/PHYSICS.md §5): the Sema fixture
//! project (tests/fixtures/particles) in the tree-walker and the VM, typed
//! boundary errors, and `sema check` reporting non-kernel pair energies.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/particles")
}

/// A fresh project under the target tmp dir with the given `main.sema`.
fn project(main: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("physics-particles")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::copy(fixture().join("sema.toml"), root.join("sema.toml")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    root
}

/// A scalar of the displayed result (first `"key": value` occurrence).
fn get(out: &str, key: &str) -> String {
    let pat = format!("\"{key}\": ");
    let at = out
        .find(&pat)
        .unwrap_or_else(|| panic!("no key {key} in {out}"))
        + pat.len();
    let rest = &out[at..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    rest[..end].trim().trim_matches('"').to_string()
}

fn num(out: &str, key: &str) -> f64 {
    get(out, key)
        .parse()
        .unwrap_or_else(|_| panic!("{key} is not a number in {out}"))
}

fn run(root: &Path, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(root, vm).map(|o| o.main_result.display())
}

#[test]
fn fixture_drives_molecular_and_granule_particles_in_tree_and_vm() {
    let main = fs::read_to_string(fixture().join("src/main.sema")).unwrap();
    let mut outputs = Vec::new();
    for vm in [false, true] {
        let out = run(&project(&main), vm).unwrap_or_else(|e| panic!("vm={vm}: {e}"));
        assert_eq!(get(&out, "mono_code"), "0", "{out}");
        assert_eq!(get(&out, "dimer_code"), "1");
        assert_eq!(get(&out, "placed"), "400");
        // λ from Erban–Chapman Eq. 31 and back to k_on = 1e8 /M/s.
        assert!(num(&out, "lambda_per_s") > 1e6, "{out}");
        assert!(
            (num(&out, "k_roundtrip_M") / 1e8 - 1.0).abs() < 1e-9,
            "{out}"
        );
        // monomer + 2 dimer is conserved by the reactions.
        assert_eq!(num(&out, "insulin_residual"), 0.0);
        assert_eq!(num(&out, "insulin"), 400.0);
        assert_eq!(num(&out, "steps"), 50.0);
        assert_eq!(get(&out, "frame_kind"), "particles");
        assert_eq!(get(&out, "frame_step"), "50");
        assert_eq!(get(&out, "pos_unit"), "nm");
        assert_eq!(get(&out, "has_events"), "true");
        assert_eq!(get(&out, "track"), "0");
        assert!(num(&out, "supplied") > 0.0, "{out}");
        assert!(num(&out, "docked_or_primed") > 0.0);
        assert!(num(&out, "primed_events") > 0.0, "{out}");
        assert_eq!(num(&out, "ca"), 20.0);
        assert_eq!(get(&out, "removed"), "3");
        assert_eq!(num(&out, "left"), 305.0);
        outputs.push(out);
    }
    assert_eq!(
        outputs[0], outputs[1],
        "tree-walker and VM runs are identical"
    );
}

#[test]
fn particle_boundary_errors_are_typed() {
    let setup = "sim = physics.particles(box=physics.periodic(50nm, 50nm, 50nm), dynamics=physics.brownian(310K, 1ns))\n    sim.species(\"a\", 1nm, diffusion=Quantity(1.0e-10, \"m^2/s\"))\n    ";
    let cases = [
        ("physics.particles(box=physics.periodic(50nm, 50nm, 1s), dynamics=physics.brownian(310K, 1ns))", "DimensionError", "lz must be a"),
        ("physics.brownian(310K, 1nm)", "DimensionError", "dt must be a"),
        ("physics.particles(box=physics.periodic(50nm, 50nm, 50nm), dynamics=physics.brownian(310K, 1ns)).species(\"a\", 1nm)", "TypeError", "diffusion="),
        ("physics.doi_rate(Quantity(1.0e12, \"1/(M*s)\"), Quantity(1.0e-10, \"m^2/s\"), Quantity(1.0e-10, \"m^2/s\"), 1nm)", "ValueError", "Smoluchowski"),
        ("physics.doi_rate(5nm, Quantity(1.0e-10, \"m^2/s\"), Quantity(1.0e-10, \"m^2/s\"), 1nm)", "DimensionError", "k_on"),
        ("SETUPsim.pair(\"a\", \"b\", energy=lj, params={\"eps\": 1.0, \"sigma\": 1nm}, cutoff=2nm)", "ValueError", "no species `b`"),
        ("SETUPsim.pair(\"a\", \"a\", energy=lj, params={\"eps\": 1.0}, cutoff=2nm)", "ValueError", "`sigma` of `lj` is unbound"),
        ("SETUPsim.pair(\"a\", \"a\", energy=lj, params={\"eps\": 1.0, \"sigma\": 1nm}, cutoff=40nm)", "ValueError", "half the periodic box"),
        ("SETUPsim.pair(\"a\", \"a\", energy=not_kernel, params={}, cutoff=2nm)", "KernelError", "kernel-able"),
        ("SETUPsim.place(\"a\", 100000)", "ValueError", "random sequential addition"),
        ("SETUPsim.states(\"a\", [\"x\", \"y\"], [(\"x\", \"y\", Quantity(1.0, \"1/s\"), {\"membrane\": 5nm})])", "ValueError", "membrane guard"),
        ("SETUPsim.read(\"velocity\")", "ValueError", "no velocity"),
        ("SETUPsim.drift(\"a\", velocity=lj)", "KernelError", "[vx, vy, vz]"),
        ("SETUPsim.frobnicate()", "AttributeError", "frobnicate"),
    ];
    for (expr, kind, needle) in cases {
        let body = match expr.strip_prefix("SETUP") {
            Some(rest) => format!("{setup}return {rest}"),
            None => format!("return {expr}"),
        };
        let main = format!(
            "import physics\n\nequation lj(r: f64, eps: f64, sigma: f64) -> f64:\n    return 4.0 * eps * ((sigma / r) ^ 12 - (sigma / r) ^ 6)\n\nequation not_kernel(r: f64, y: Vec[f64]) -> any:\n    return Σ_{{i ∈ 0..4}} y[0]^i\n\ndef main() -> any !{{}}:\n    {body}\n"
        );
        let err = run(&project(&main), false).expect_err(expr);
        assert!(err.contains(kind) && err.contains(needle), "{expr}: {err}");
    }
}

#[test]
fn sema_check_reports_non_kernel_pair_energy_statically() {
    let main = "import physics\n\nequation not_kernel(r: f64, y: Vec[f64]) -> any:\n    return Σ_{i ∈ 0..4} y[0]^i\n\ndef main() -> any !{}:\n    sim = physics.particles(box=physics.periodic(50nm, 50nm, 50nm), dynamics=physics.brownian(310K, 1ns))\n    sim.pair(\"a\", \"a\", energy=not_kernel, cutoff=2nm)\n    return sim\n";
    let diags = sema_runtime::check::check_project(&project(main)).unwrap();
    assert!(
        diags.iter().any(|d| d
            .message
            .contains("KernelError: `sim.pair` requires a kernel-able equation")),
        "{:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn paused_reads_are_authoritative_after_stride_ten_non_keyframe_reaction() {
    let source = r#"import physics
def main() -> any !{}:
    sim = physics.particles(box=physics.periodic(100nm, 100nm, 100nm), dynamics=physics.brownian(310K, 1ns), stride=10, seed=3)
    sim.species("monomer", 1nm, diffusion=Quantity(1.0e-12, "m^2/s"))
    sim.species("dimer", 2nm, diffusion=Quantity(1.0e-12, "m^2/s"))
    sim.split("dimer", ["monomer", "monomer"], Quantity(1.0e12, "1/s"), 4nm)
    old = sim.place("dimer", 1)
    sim.step(1)
    sim.pause()
    ids = list(sim.read("id"))
    species = list(sim.read("species"))
    positions = list(sim.read("position"))
    frame = physics.decode(sim.snapshot(["id", "species"]))[0]
    mut parent_matches = false
    for index in range(len(ids)):
        if ids[index] == old[0] and species[index] == 1:
            parent_matches = true
    return [sim.observe()["count.dimer"], len(ids), parent_matches, species, len(positions), frame["step"]]
"#;
    for vm in [false, true] {
        let root = project(source);
        let diagnostics = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            diagnostics.is_empty(),
            "{:?}",
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
        assert_eq!(
            run(&root, vm).unwrap(),
            "[0.0, 2, false, [0.0, 0.0], 6, 0]",
            "vm={vm}"
        );
    }
}

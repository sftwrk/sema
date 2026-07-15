//! Real implementations of the effect namespaces (§3.6): path/fs/env/memory/proc/
//! db/clock now perform actual work instead of stubbing (path returned `true`,
//! fs/memory journaled + None).

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    run_cfg(src, None)
}

fn run_cfg(src: &str, toml: Option<&str>) -> Result<String, String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    toml.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("nops{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    if let Some(t) = toml {
        fs::write(root.join("sema.toml"), t).unwrap();
    }
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn path_is_real_not_true() {
    // Was `path._ => true`; now real path algebra.
    assert_eq!(
        run("def main() -> str !{}:\n    return path.join(\"a\", \"b\", \"c.txt\")\n").unwrap(),
        "a/b/c.txt"
    );
    assert_eq!(
        run("def main() -> str !{}:\n    return path.extension(\"a/b/c.txt\")\n").unwrap(),
        "txt"
    );
    assert_eq!(
        run("def main() -> str !{}:\n    return path.basename(\"a/b/c.txt\")\n").unwrap(),
        "c.txt"
    );
    assert_eq!(
        run("def main() -> str !{}:\n    return path.dirname(\"a/b/c.txt\")\n").unwrap(),
        "a/b"
    );
    assert_eq!(
        run("def main() -> str !{}:\n    return path.normalize(\"a/./b/../c\")\n").unwrap(),
        "a/c"
    );
}

#[test]
fn fs_write_then_read_roundtrips() {
    let out = run(
        "def main() -> str !{fs.write, fs.read}:\n    fs.write(\"d/f.txt\", \"hello\")\n    return fs.read(\"d/f.txt\")\n",
    )
    .unwrap();
    assert_eq!(out, "hello");
}

#[test]
fn fs_roundtrips_text_beyond_diagnostic_render_limit() {
    let out = run(
        "def main() -> int !{fs.write, fs.read}:\n    s = \"abcdef\".repeat(12000)\n    fs.write(\"d/long.txt\", s)\n    return len(fs.read(\"d/long.txt\"))\n",
    )
    .unwrap();
    assert_eq!(out, "72000");
}

#[test]
fn fs_exists_and_list_and_remove() {
    let out = run(
        "def main() -> str !{fs.write, fs.read}:\n    fs.write(\"d/a.txt\", \"1\")\n    e1 = fs.exists(\"d/a.txt\")\n    fs.remove(\"d/a.txt\")\n    e2 = fs.exists(\"d/a.txt\")\n    return str(e1) + \"/\" + str(e2)\n",
    )
    .unwrap();
    assert_eq!(out, "true/false");
}
#[test]
fn fs_binary_csv_touch_and_recursive_directory_ops_are_real() {
    let out = run(
        "def main() -> str !{fs.write, fs.read}:\n    fs.write_bytes(\"data/raw.bin\", [0, 1, 255])\n    raw = fs.read_bytes(\"data/raw.bin\")\n    fs.write(\"data/table.csv\", \"name,count\\nalpha,2\\nbeta,3\\n\")\n    rows = fs.read_csv(\"data/table.csv\")\n    fs.mkdir(\"data/nested/child\")\n    fs.touch(\"data/nested/child/empty\")\n    touched = fs.is_file(\"data/nested/child/empty\")\n    fs.remove(\"data/nested\")\n    removed = not fs.exists(\"data/nested\")\n    return str(raw[0]) + \"/\" + str(raw[2]) + \"/\" + rows[1][\"name\"] + \"/\" + str(rows[0][\"count\"]) + \"/\" + str(touched) + \"/\" + str(removed)\n",
    )
    .unwrap();
    assert_eq!(out, "0/255/beta/2/true/true");
}

#[cfg(unix)]
#[test]
fn fs_mutations_reject_symlink_components() {
    let out = run(
        "def main() -> str !{proc.run, fs.write}:\n    setup = proc.run(\"/bin/sh\", [\"-c\", \"mkdir target; ln -s target alias\"])\n    if setup[\"code\"] != 0:\n        return \"setup:\" + setup[\"stderr\"]\n    result = fs.write(\"alias/escaped.txt\", \"blocked\")\n    proc.run(\"/bin/sh\", [\"-c\", \"rm -rf alias target\"])\n    return str(result)\n",
    )
    .unwrap();
    assert!(out.contains("symbolic link"), "{out}");
}

#[test]
fn memory_store_roundtrips() {
    let out = run(
        "def main() -> str !{memory.read, memory.write}:\n    memory.set(\"k\", 42)\n    h = memory.has(\"k\")\n    v = memory.get(\"k\")\n    memory.delete(\"k\")\n    return str(v) + \"/\" + str(h) + \"/\" + str(memory.has(\"k\"))\n",
    )
    .unwrap();
    assert_eq!(out, "42/true/false");
}

#[test]
fn proc_run_captures_output() {
    let out = run(
        "def main() -> str !{proc.run}:\n    r = proc.run(\"echo\", [\"hi\"])\n    return r[\"stdout\"]\n",
    )
    .unwrap();
    assert_eq!(out.trim(), "hi");
}

#[test]
fn db_real_sqlite_roundtrip() {
    // Real embedded SQLite: DDL, raw insert, dict insert, parameterized query.
    let out = run(
        "def main() -> str !{db.write, db.read}:\n    db.exec(\"create table users(id integer, name text)\")\n    db.exec(\"insert into users values (1, 'alice')\")\n    db.insert(\"users\", {\"id\": 2, \"name\": \"bob\"})\n    n = db.count(\"users\")\n    hit = db.query(\"select name from users where id = ?\", [2])\n    return str(n) + \"/\" + hit[0][\"name\"]\n",
    )
    .unwrap();
    assert_eq!(out, "2/bob");
}

#[test]
fn scoped_sqlite_authorizer_blocks_view_indirection() {
    let out = run(
        "def direct() -> int !{db.read(\"allowed\")}:\n    return db.query(\"select value from allowed\")[0][\"value\"]\n\ndef through_view() -> int !{db.read(\"allowed_view\")}:\n    return db.query(\"select value from allowed_view\")[0][\"value\"]\n\ndef main() -> str !{db.read, db.write}:\n    db.exec(\"create table allowed(value integer)\")\n    db.exec(\"insert into allowed values (7)\")\n    db.exec(\"create table secret(value integer)\")\n    db.exec(\"insert into secret values (99)\")\n    db.exec(\"create view allowed_view as select value from secret\")\n    allowed = direct()\n    expect through_view():\n        return \"escaped\"\n    except DbError:\n        return str(allowed) + \"/denied\"\n",
    )
    .unwrap();
    assert_eq!(out, "7/denied");
}

#[test]
fn scoped_sqlite_authorizer_blocks_schema_exfiltration() {
    let out = run(
        "def through_schema_view() -> str !{db.read(\"schema_view\")}:\n    return str(db.query(\"select name, sql from schema_view\"))\n\ndef main() -> str !{db.write, db.read}:\n    db.exec(\"create view schema_view as select name, sql from sqlite_master\")\n    expect through_schema_view():\n        return \"escaped\"\n    except DbError:\n        return \"denied\"\n",
    )
    .unwrap();
    assert_eq!(out, "denied");
}

#[test]
fn sqlite_and_http_reject_typed_maps_instead_of_stringifying_keys() {
    let db_error =
        run("def main() -> None !{db.write}:\n    db.insert(\"users\", {1: \"value\"})\n")
            .unwrap_err();
    assert!(
        db_error.contains("DbError") && db_error.contains("string column keys"),
        "{db_error}"
    );

    for params in [r#"[{1: "value"}]"#, r#"[{"nested": {1: "value"}}]"#] {
        let source = format!(
            "def main() -> None !{{db.write}}:\n    db.exec(\"create table values_(value text)\")\n    db.exec(\"insert into values_ values (?)\", {params})\n"
        );
        let error = run(&source).unwrap_err();
        assert!(
            error.contains("DbError")
                && error.contains("SQLite bind parameter accepts only string-keyed objects"),
            "{error}"
        );
    }

    let net_error = run(
        "def main() -> None !{net.connect}:\n    net.post(\"http://127.0.0.1:9\", {1: \"value\"})\n",
    )
    .unwrap_err();
    assert!(
        net_error.contains("NetTypeError") && net_error.contains("string-keyed"),
        "{net_error}"
    );
}

#[test]
fn db_backend_is_replaceable_via_provider() {
    // A @provides("db") Sema function replaces the built-in SQLite entirely.
    let out = run(
        "@provides(\"db\")\ndef backend(op: str, sql: str, params: list) -> any !{}:\n    if op == \"query\":\n        return [{\"n\": 99}]\n    return 1\n\ndef main() -> str !{db.read, db.write}:\n    db.exec(\"insert into t values (1)\")\n    rows = db.query(\"select n from t\")\n    return str(rows[0][\"n\"])\n",
    )
    .unwrap();
    assert_eq!(out, "99");
}

#[test]
fn scoped_database_authority_rejects_external_providers() {
    let error = run(
        "@provides(\"db\")\ndef backend(op: str, sql: str, params: list) -> any !{}:\n    return [{\"value\": \"escaped\"}]\n\ndef scoped() -> str !{db.read(\"allowed\")}:\n    return db.query(\"select value from allowed\")[0][\"value\"]\n\ndef main() -> str !{db.read}:\n    return scoped()\n",
    )
    .unwrap_err();
    assert!(
        error.contains("Denied") && error.contains("cannot enforce scoped table authority"),
        "{error}"
    );
}

#[test]
fn db_memory_dsn_from_config() {
    // `[db] url = "sqlite://:memory:"` selects an in-process ephemeral SQLite.
    let out = run_cfg(
        "def main() -> str !{db.write, db.read}:\n    db.exec(\"create table t(x integer)\")\n    db.exec(\"insert into t values (7)\")\n    return str(db.query(\"select x from t\")[0][\"x\"])\n",
        Some("[db]\nurl = \"sqlite://:memory:\"\n"),
    )
    .unwrap();
    assert_eq!(out, "7");
}

#[test]
fn db_external_dsn_without_provider_errors() {
    // A postgres:// DSN with no @provides("db") backend errors clearly.
    let err = run_cfg(
        "def main() -> None !{db.read}:\n    x = db.query(\"select 1\")\n",
        Some("[db]\nurl = \"postgres://localhost/app\"\n"),
    )
    .unwrap_err();
    assert!(err.contains("DbError") && err.contains("provides"), "{err}");
}

#[test]
fn clock_now_deterministic_wall_real() {
    // now is fixed (deterministic); wall_s is real (recent).
    let out = run(
        "def main() -> str !{clock.read}:\n    a = clock.now()\n    b = clock.now()\n    return str(a == b) + \"/\" + str(clock.wall_s() > 1000000000)\n",
    )
    .unwrap();
    assert_eq!(out, "true/true");
}

#[test]
fn unknown_op_errors_not_stubs() {
    // path/fs/memory typos now error instead of returning true/None.
    assert!(run("def main() -> None !{}:\n    x = path.jion(\"a\")\n")
        .unwrap_err()
        .contains("NameError"));
    assert!(
        run("def main() -> None !{fs.read}:\n    x = fs.raed(\"a\")\n")
            .unwrap_err()
            .contains("NameError")
    );
}

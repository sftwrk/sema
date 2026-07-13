//! Native skills (§5.39): loading Markdown skills and merging them into a model
//! context works and is deterministic. (MCP is verified manually — it spawns an
//! external server process, so it isn't part of the hermetic suite.)

use std::fs;
use std::path::PathBuf;

struct Project {
    _base: tempfile::TempDir,
    root: PathBuf,
}

impl Project {
    fn new(source: &str) -> Self {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.sema"), source).unwrap();
        Self { _base: base, root }
    }

    fn write_source(&self, source: &str) {
        fs::write(self.root.join("src/main.sema"), source).unwrap();
    }

    fn write(&self, relative: &str, bytes: impl AsRef<[u8]>) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Ok(_) => panic!("skills program must fail"),
            Err(error) => error.to_string(),
        }
    }
}

fn source(body: &str, effects: &str, return_type: &str) -> String {
    format!("import skills\n\ndef main() -> {return_type} !{{{effects}}}:\n    {body}\n")
}

fn assert_error(error: &str, kind: &str) {
    assert!(error.contains(kind), "expected {kind}, got: {error}");
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skills")
}

#[test]
fn skills_load_and_context() {
    let out = sema_runtime::run_project(&fixture()).expect("skills program runs");
    // main() returns 3 iff: 2 skills loaded, context contains both names, and
    // frontmatter parsed (description).
    assert_eq!(out.main_result.display(), "3");
}

#[test]
fn skill_reads_require_fs_read_and_accept_scoped_or_unscoped_rows() {
    let denied = Project::new(&source(
        "return skills.load(\"skill.md\")",
        "ffi.call",
        "any",
    ));
    denied.write("skill.md", "instructions");
    let error = denied.error();
    assert_error(&error, "Denied");
    assert!(
        error.contains("fs.read") && !error.contains("ffi.call is not declared"),
        "{error}"
    );

    for effects in ["fs.read", "fs.read(\"skill.md\")"] {
        let allowed = Project::new(&source(
            "skill = skills.load(\"./skill.md\")\n    return skill.get(\"name\") + \"/\" + skill.get(\"source\")",
            effects,
            "str",
        ));
        allowed.write("skill.md", "instructions");
        let outcome = sema_runtime::run_project(&allowed.root).unwrap();
        assert_eq!(outcome.main_result.display(), "skill/skill.md");
    }
}

#[test]
fn skill_reads_obey_ffi_only_and_resource_scoped_policies() {
    let ffi_only = Project::new(
        "import skills\n\npolicy FfiOnly:\n    allow:\n        ffi.call\n\n@FfiOnly\ndef main() -> any !{fs.read, ffi.call}:\n    return skills.load(\"skill.md\")\n",
    );
    ffi_only.write("skill.md", "instructions");
    let error = ffi_only.error();
    assert_error(&error, "Denied");
    assert!(
        error.contains("FfiOnly") && error.contains("fs.read"),
        "{error}"
    );

    let scoped = Project::new(
        "import skills\n\npolicy OneSkill:\n    allow:\n        fs.read(\"skill.md\")\n\n@OneSkill\ndef main() -> str !{fs.read}:\n    return skills.load(\"./skill.md\").get(\"name\")\n",
    );
    scoped.write("skill.md", "instructions");
    scoped.write("other.md", "instructions");
    let outcome = sema_runtime::run_project(&scoped.root).unwrap();
    assert_eq!(outcome.main_result.display(), "skill");
    scoped.write_source(
        "import skills\n\npolicy OneSkill:\n    allow:\n        fs.read(\"skill.md\")\n\n@OneSkill\ndef main() -> any !{fs.read}:\n    return skills.load(\"other.md\")\n",
    );
    let error = scoped.error();
    assert_error(&error, "Denied");
    assert!(
        error.contains("OneSkill") && error.contains("other.md"),
        "{error}"
    );
}

#[test]
fn skills_context_is_pure_and_rejects_malformed_inputs() {
    let pure = Project::new(&source(
        "return skills.context([{\"name\": \"n\", \"instructions\": \"i\"}])",
        "",
        "str",
    ));
    let outcome = sema_runtime::run_project(&pure.root).unwrap();
    assert!(outcome.main_result.display().contains("## n"));

    for body in [
        "return skills.context([1])",
        "return skills.context({\"name\": \"n\", \"instructions\": \"i\"})",
        "return skills.register(1, [])",
        "return skills.load(path=\"skill.md\")",
    ] {
        let project = Project::new(&source(body, "fs.read", "any"));
        let error = project.error();
        assert!(
            error.contains("SkillTypeError") || error.contains("TypeError"),
            "{error}"
        );
    }
}

#[test]
fn skill_paths_cannot_escape_or_resolve_through_symlinks() {
    let traversal = Project::new(&source(
        "return skills.load(\"../outside.md\")",
        "fs.read",
        "any",
    ));
    traversal.write_source(&source(
        &format!(
            "return skills.load(\"{}\")",
            traversal._base.path().join("outside.md").display()
        ),
        "fs.read",
        "any",
    ));
    traversal.write("skill.md", "safe");
    assert_error(&traversal.error(), "SkillPathError");
    traversal.write_source(&source(
        "return skills.load(\"../outside.md\")",
        "fs.read",
        "any",
    ));
    assert_error(&traversal.error(), "SkillPathError");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let file_link = Project::new(&source(
            "return skills.load(\"alias.md\")",
            "fs.read",
            "any",
        ));
        let outside = file_link._base.path().join("outside.md");
        fs::write(&outside, "outside").unwrap();
        symlink(&outside, file_link.root.join("alias.md")).unwrap();
        let error = file_link.error();
        assert_error(&error, "SkillPathError");
        assert!(error.contains("symlink"), "{error}");

        let directory_link =
            Project::new(&source("return skills.dir(\"alias\")", "fs.read", "any"));
        let outside_dir = directory_link._base.path().join("outside");
        fs::create_dir(&outside_dir).unwrap();
        fs::write(outside_dir.join("outside.md"), "outside").unwrap();
        symlink(&outside_dir, directory_link.root.join("alias")).unwrap();
        let error = directory_link.error();
        assert_error(&error, "SkillPathError");
        assert!(error.contains("symlink"), "{error}");
    }
}

#[test]
fn skill_files_fail_loudly_when_missing_nonregular_invalid_or_oversized() {
    let missing = Project::new(&source("return skills.dir(\"missing\")", "fs.read", "any"));
    assert_error(&missing.error(), "SkillIoError");

    let nonregular = Project::new(&source(
        "return skills.load(\"directory.md\")",
        "fs.read",
        "any",
    ));
    fs::create_dir(nonregular.root.join("directory.md")).unwrap();
    assert_error(&nonregular.error(), "SkillPathError");

    let invalid = Project::new(&source(
        "return skills.load(\"invalid.md\")",
        "fs.read",
        "any",
    ));
    invalid.write("invalid.md", [0xff, 0xfe]);
    assert_error(&invalid.error(), "SkillEncodingError");

    let oversized = Project::new(&source(
        "return skills.load(\"large.md\")",
        "fs.read",
        "any",
    ));
    oversized.write("large.md", vec![b'x'; (1 << 20) + 1]);
    assert_error(&oversized.error(), "SkillResourceError");
}

#[test]
fn skill_directories_propagate_entry_errors_and_enforce_file_count() {
    let malformed = Project::new(&source("return skills.dir(\"skills\")", "fs.read", "any"));
    malformed.write(
        "skills/bad.md",
        "---\nname: bad\nname: duplicate\n---\nbody",
    );
    assert_error(&malformed.error(), "SkillFormatError");

    let crowded = Project::new(&source("return skills.dir(\"skills\")", "fs.read", "any"));
    for index in 0..=256 {
        crowded.write(&format!("skills/{index:03}.md"), "body");
    }
    assert_error(&crowded.error(), "SkillResourceError");
}

#[test]
fn skill_context_and_directory_have_aggregate_byte_limits() {
    let context = Project::new(&source(
        "skill = {\"name\": \"large\", \"instructions\": \"x\".repeat(8388608)}\n    return skills.context([skill])",
        "",
        "str",
    ));
    assert_error(&context.error(), "SkillResourceError");

    let directory = Project::new(&source("return skills.dir(\"skills\")", "fs.read", "any"));
    for index in 0..9 {
        directory.write(&format!("skills/{index}.md"), vec![b'x'; 1 << 20]);
    }
    assert_error(&directory.error(), "SkillResourceError");
}

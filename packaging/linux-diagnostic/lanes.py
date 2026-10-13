"""Shared lane constants for the Sema Linux container diagnostic.

Single source of truth for the two diagnostic lanes so the in-container gate
runner, the host-side report assembler, and the fail-closed report validator
can never drift from each other. Every value here is asserted at run time
against decoded bytes (`uname -m`, rustc host triple, ELF ``e_machine``) —
labels are recorded but never trusted.
"""

SCHEMA = "sema.linux-container-diagnostic/v1"
FRAGMENT_SCHEMA = "sema.linux-container-diagnostic.fragment/v1"

# Size ceilings mirrored from scripts/validate_non_rust_licenses.py so the
# diagnostic archive gate enforces the same bounds as the macOS release gate.
MAX_ARCHIVE_BYTES = 512 * 1024 * 1024
MAX_BINARY_BYTES = 256 * 1024 * 1024
MAX_README_BYTES = 2 * 1024 * 1024

# Checksum ledger line format mirrored from scripts/validate_non_rust_licenses.py
# (64 lowercase hex digits, one space, a text/binary marker, a basename).
CHECKSUM_LINE_PATTERN = r"([0-9a-f]{64}) [ *]([^/\\\r\n]+)\Z"

# Release applications mirrored from security/license-release-surfaces.toml:
# (package, binary) pairs; archives are named {package}-{triple}.tar.xz with
# members exactly {root, root/README.md, root/{binary}}.
APPLICATIONS = (
    ("sema-cli", "sema"),
    ("sema-lsp", "sema-lsp"),
)

# ELF e_machine values (System V ABI): EM_AARCH64 = 183, EM_X86_64 = 62.
ELF_MACHINE_NAMES = {183: "EM_AARCH64", 62: "EM_X86_64"}

LANES = {
    "native-arm64": {
        "label": "container-diagnostic",
        "platform": "linux/arm64",
        "triple": "aarch64-unknown-linux-gnu",
        "uname_machine": "aarch64",
        "elf_machine_value": 183,
        "elf_machine_name": "EM_AARCH64",
        "cpu_emulated": False,
    },
    "cpu-emulated-amd64": {
        "label": "cpu-emulated-diagnostic",
        "platform": "linux/amd64",
        "triple": "x86_64-unknown-linux-gnu",
        "uname_machine": "x86_64",
        "elf_machine_value": 62,
        "elf_machine_name": "EM_X86_64",
        "cpu_emulated": True,
    },
}

# Representative release-example projects (model-free, deterministic, each
# with `test` blocks so `sema assure --grade silver` exercises real cases).
EXAMPLES = (
    ("scientific-domains", "scientific_domains"),
    ("finite-sets-logic", "finite_sets_logic"),
    ("prime-sequence", "prime_sequence"),
)

RUSTC_SEMVER = "1.98.0"
PYTHON_PREFIX = "Python 3.12."
OS_PRETTY_SUBSTRING = "Ubuntu 22.04"

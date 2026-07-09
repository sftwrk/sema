//! Standalone `sema-lsp` binary: delegates to the shared server library so the
//! `sema lsp --stdio` CLI subcommand and this binary run identical code.

fn main() {
    sema_lsp::run();
}

//! Standalone `sema-lsp` binary: delegates to the shared server library so the
//! `sema lsp --stdio` CLI subcommand and this binary run identical code.

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() || args.as_slice() == [std::ffi::OsString::from("--stdio")] {
        sema_lsp::run();
        return;
    }
    if args.len() == 2 && args[0] == "index" {
        match sema_lsp::index_project(std::path::Path::new(&args[1])) {
            Ok(graph) => {
                println!("{graph}");
                if graph["complete"] != true
                    || ["diagnostics", "lintDiagnostics"].iter().any(|key| {
                        graph[*key]
                            .as_array()
                            .is_some_and(|items| items.iter().any(|d| d["severity"] == 1))
                    })
                {
                    std::process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("sema-lsp index: {error}");
                std::process::exit(1);
            }
        }
    } else if args.len() == 3 && args[0] == "source" {
        match sema_lsp::source_project(std::path::Path::new(&args[1]), &args[2].to_string_lossy()) {
            Ok(source) => println!("{source}"),
            Err(error) => {
                eprintln!("sema-lsp source: {error}");
                std::process::exit(1);
            }
        }
    } else {
        eprintln!("usage: sema-lsp [--stdio] | sema-lsp index <project-or-workspace> | sema-lsp source <root> <uri>");
        std::process::exit(2);
    }
}

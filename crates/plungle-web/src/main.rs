//! Starts the web preview: builds the wasm package, installs npm packages if needed, then
//! runs the Vite dev server. It is the workspace's only default member, so a bare
//! `cargo run` at the repository root runs it. Extra arguments go to Vite
//! (e.g. `cargo run -- --port 3000`).

use std::path::Path;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    // This crate lives at <root>/crates/plungle-web.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let web = root.join("web");

    let mut wasm = Command::new("sh");
    wasm.arg(root.join("scripts/build-wasm.sh"));
    if let Err(message) = run(&mut wasm, &root) {
        eprintln!("{message} (needs wasm-pack and wasm-opt; see DEVELOPMENT.md)");
        return ExitCode::FAILURE;
    }

    if !web.join("node_modules").exists() {
        let mut install = Command::new("npm");
        install.arg("install");
        if let Err(message) = run(&mut install, &web) {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    }

    // Vite runs until interrupted with Ctrl-C.
    let mut vite = Command::new("npm");
    vite.args(["run", "dev", "--"])
        .args(std::env::args().skip(1));
    match run(&mut vite, &web) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: &mut Command, dir: &Path) -> Result<(), String> {
    let status = command
        .current_dir(dir)
        .status()
        .map_err(|e| format!("could not start {:?}: {e}", command.get_program()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{:?} failed: {status}", command.get_program()))
    }
}

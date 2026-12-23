# Development

## Layout

| Path | Contents |
|---|---|
| `crates/plungle-core` | Conversion engine: model, diagnostics, packages, text encoding, bandplan, drivers, validation, plungle JSON. No I/O, no printing, no panics. |
| `crates/plungle-cli` | The `plungle` command-line tool. |
| `crates/plungle-wasm` | WebAssembly bindings used by the web front-end. |
| `crates/plungle-web` | Launcher behind a bare `cargo run` (the workspace default member): wasm build, `npm install` if needed, then Vite. |
| `web/` | Web front-end (TypeScript + Vite), static build for GitHub Pages. |
| `fixtures/` | Real CPS exports used by tests. Never edit; add new ones with the CPS version noted. |
| `docs/` | User documentation (`diagnostics.md` is checked against the code by a test). |
| `legacy/` | The pre-rewrite crate, reference only, excluded from the workspace. |
| `spike/` | Phase 1 WebAssembly feasibility test (throwaway). |

## Prerequisites

* Rust stable (see `rust-version` in `Cargo.toml`) with the `wasm32-unknown-unknown` target: `rustup target add wasm32-unknown-unknown`.
* For the web front-end: Node.js 22+, `wasm-pack`, and `wasm-opt` (binaryen). On macOS: `brew install wasm-pack binaryen`.

## Commands

```sh
cargo test --workspace                                   # all Rust tests
cargo clippy --workspace --all-targets -- -D warnings    # lints (CI fails on warnings)
cargo fmt --all                                          # format
cargo run                                                # build wasm and start the web preview (http://localhost:5173)
cargo run -p plungle-cli -- --help                       # run the CLI
cargo build --manifest-path legacy/Cargo.toml            # legacy tool (run it from legacy/)
```

```sh
./scripts/build-wasm.sh        # build the wasm package into web/src/pkg (needed before any web command)
cd web && npm install          # once
npm run dev                    # local dev server
npm run build                  # type-check and build the static site into web/dist
npm run smoke                  # run the built wasm in Node against fixtures and garbage input
```

More, including the manual browser checklist, in `web/README.md`.

Checking `radiofoundry` output in the live RadioFoundry Codeplug Editor (headless Chrome, error reports off; set `CHROME_BIN` if Chrome is elsewhere):

```sh
cargo run -p plungle-cli -- convert radiofoundry radiofoundry fixtures/radiofoundry/enumerate.yaml /tmp/rf
node scripts/radiofoundry-editor/editor.mjs /tmp/rf-out /tmp/rf/codeplug.yaml   # JSON report: import notes, Problems tab
cmp fixtures/radiofoundry/enumerate.yaml /tmp/rf-out/codeplug.editor.yaml       # the editor saves the fixture again
```

The fixtures in `fixtures/radiofoundry/` (except `ham-*.yaml`) were made with `editor.mjs` from `scripts/radiofoundry-editor/sources/*.yaml` (and `NEW` for `default.yaml`), then renamed.

## Conventions

* All logic lives in `plungle-core`; the CLI and the web front-end only gather input, call `plungle_core::ops`, and present the result.
* Every user-visible problem is a `Diagnostic` with a `Code`. Adding a code means adding a section to `docs/diagnostics.md` (a test checks this).
* `plungle-core` must not panic on any input: `unwrap`, `expect`, `panic!`, and unchecked indexing are denied by clippy outside tests (workspace lints, `clippy.toml`).
* Tests find fixtures relative to `CARGO_MANIFEST_DIR`, never the working directory.

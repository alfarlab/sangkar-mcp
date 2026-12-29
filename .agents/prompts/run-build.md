# Run and build

How to run and check the code on this machine. Entry point: [`AGENTS.md`](../../AGENTS.md).

## Run it

`sangkar` is one native binary from the Cargo workspace under `rust/`. `cargo` 1.100.0 is on `PATH` through
`~/.cargo/bin` (`rustup` puts it there, and `.profile` / `.bashrc` source `~/.cargo/env`); a stripped shell
exports it explicitly, which is the form every command below assumes:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
```

`rustup` fetches the channel `rust/rust-toolchain.toml` pins on the first command that needs it;
`rustup toolchain install 1.100.0 --component rustfmt --component clippy` does it up front. **`cc` has to
exist**: `rusqlite`'s `libsqlite3-sys` compiles the SQLite amalgamation and every `tree-sitter-*` grammar
compiles C or C++, so a machine without a C toolchain fails before it links.

**The Windows target needs a cross compiler, and no Windows host.** `cargo check --manifest-path
rust/Cargo.toml --workspace --all-targets --target x86_64-pc-windows-gnu` type-checks every crate and its
tests for that target, and `cargo clippy` with the same flags plus `-- -D warnings` is its lint gate. The C
toolchain is the part `rustup target add` does not install — the same `cc` requirement as above, aimed at
the target — so both commands need a mingw-w64 cross compiler; this machine carries one at
`~/.local/mingw-cross`. Without it they fail the way a host build fails with no `cc`: before they link.

The workspace manifest is `rust/Cargo.toml` and the repository root has none, so every command either runs
inside `rust/` or passes `--manifest-path rust/Cargo.toml`. The forms below are spelled from the repository
root, so a copy-paste works from anywhere in the tree.

```sh
cargo build --release --locked --manifest-path rust/Cargo.toml -p sangkar-cli
./rust/target/release/sangkar index --repo-root .        # first index; until then every tool answers bootstrapping
./rust/target/release/sangkar status                     # the envelope as TOON; --json for one line of JSON
./rust/target/release/sangkar trace 'dispatch' --depth 1
./rust/target/release/sangkar mcp                        # MCP server on stdio
```

`sangkar index` asks before it uses a tree it found *above* the working directory, so a non-interactive run
needs `--yes` unless it starts in the tree itself or passes `--repo-root` (`INDEXING-PIPELINE.md` §1.1). Every
command above runs from the tree, which is the case that never asks.

Data lives in the repository's `.sangkar` directory and `--data-dir` overrides it. In this repository a daemon
is usually watching that store, so a run that only measures the tree — the numbers in
[`gaps-n-future-works.md`](gaps-n-future-works.md), for one — uses a temp `--data-dir` instead of competing
with it. Delete the stale `.codegraph/` directory after the first index (`.gitignore` says as much).

## Commands

| Command | Does |
|---|---|
| `cargo fmt --manifest-path rust/Cargo.toml --all --check` | rustfmt over the workspace; `cargo fmt --all` writes |
| `cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings` | the lint gate: warnings denied, `[workspace.lints]` applied |
| `cargo test --manifest-path rust/Cargo.toml --workspace` | the whole workspace: 1,386 passed, 0 failed, 2 ignored across 78 suites (measured on the current workspace with `cargo test --locked --workspace`) |
| `cargo check --manifest-path rust/Cargo.toml --workspace --all-targets --target x86_64-pc-windows-gnu` | type-check every crate and its tests for Windows without a Windows host; needs the mingw-w64 cross compiler above |
| `cargo build --manifest-path rust/Cargo.toml -p sangkar-cli --features webui-assets` | the debug binary with the dashboard embedded; `build.rs` panics if `webui/dist` is missing, so run the npm build first |
| `npm --prefix webui ci` | install dashboard dependencies from `webui/package-lock.json`; Node `>=22.12.0` |
| `npm --prefix webui test` | the dashboard unit tests (`node --test`): 23 pass |
| `npm --prefix webui run build` | Vite build into `webui/dist`, the directory `webui-assets` embeds |
| `npm --prefix webui run test:e2e` | Playwright suite; boots `rust/target/debug/sangkar`, so build it with `--features webui-assets` first; `SANGKAR_BIN` overrides the path, `CHROME_BIN` the browser |
| `cargo test --manifest-path rust/Cargo.toml -p sangkar-boundary` | the module-rule gate: 8 tests over the nine manifests and every source file |
| `cargo test --manifest-path rust/Cargo.toml -p sangkar-cli --test goldens` | the parity bar: 60 goldens replayed, 60 identical, none skipped — a **Linux-only gate**, `#![cfg(unix)]` because every fixture pins an absolute `/tmp/…` root that the byte comparison holds; `rust/crates/sangkar-tools/tests/index.rs` is gated whole-file the same way, the item-level `#[cfg(unix)]` gates sit in `sangkar-cli/tests/{dispatch,mcp_surface}.rs`, `sangkar-index/tests/discover.rs`, `sangkar-cli/src/webui/{tools,projects}.rs` and `sangkar-daemon/tests/lifecycle.rs`, and `#[cfg(target_os = "linux")]` in `sangkar-core/tests/settings_pidlock.rs` and `sangkar-store/tests/db_lock.rs` — the `windows` job runs everything outside those |
| `cargo check --manifest-path rust/Cargo.toml --workspace --all-targets` | type-check every crate and its tests without linking |
| `npm --prefix webui ci`, then `npm --prefix webui run build`, then `cargo build --release --locked --manifest-path rust/Cargo.toml -p sangkar-cli --features webui-assets --target x86_64-unknown-linux-gnu`, then `strip rust/target/x86_64-unknown-linux-gnu/release/sangkar`; on the Windows runner the same with `--target x86_64-pc-windows-msvc` and no `strip` | the release build the workflow runs, in the same order: dashboard first, one target per job, `--locked`, the feature (without it `/` answers 503), then strip — the tarball `install.sh` installs, and the zip `install.ps1` installs |
| local asset-shape check: `tar -czf`, `( cd dist && sha256sum … > SHA256SUMS )`, then `tar -tzf` | the tarball half of it: one member, `sangkar`, at the archive root — the zip's one member, `sangkar.exe`, is listed by the `windows-x64` job's "Assemble the release asset" step, and `install.ps1` refuses an archive holding anything else |
| `sh -n install.sh` | parse-check the installer the canonical URL serves; the `linux` job runs the same check, and the `windows` job runs install.ps1's own gate, `[System.Management.Automation.Language.Parser]::ParseFile` over `install.ps1` (the exact block is that job's "Installer parses" step) |
| `sh scripts/test-install.sh` / `pwsh -NoProfile -File scripts/test-install.ps1` | the two installers end to end against a local release: 59 checks for `install.sh` with a simulated user manager, 57 for `install.ps1` with a `schtasks` shim |

**The workflow builds the artifact, not a script.** `.github/workflows/release.yml` runs the build above on
`ubuntu-22.04` for `x86_64-unknown-linux-gnu`, strips the output, and asserts ELF, x86-64 and a highest
`GLIBC_*` symbol version at or below 2.35; its `windows-x64` job builds `x86_64-pc-windows-msvc` on
`windows-2022` with the MSVC toolchain that runner carries and asserts the header a loader reads before it
executes the file — `MZ` at offset 0, `e_lfanew` pointing at `PE\0\0`, machine `0x8664`. `publish` then
attaches three assets: the tarball `sangkar-<version>-x86_64-unknown-linux-gnu.tar.gz`, the zip
`sangkar-<version>-x86_64-pc-windows-msvc.zip`, and one `SHA256SUMS` carrying a line per archive, each
naming its file by bare name. The version comes from `rust/Cargo.toml`, and a tag build asserts that
`v<that version>` equals the pushed tag name. Nothing is published to a package registry: the root
`install.sh` fetches the tarball from the Release and `install.ps1` fetches the zip, each verifying it
against `SHA256SUMS` before writing. The local asset-shape check above is the same shape, proved without
the runner.

## Definition of done

```sh
cargo fmt --manifest-path rust/Cargo.toml --all --check \
  && cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings \
  && cargo test --manifest-path rust/Cargo.toml --workspace \
  && cargo test --manifest-path rust/Cargo.toml -p sangkar-cli --test goldens
sh -n install.sh
```

Plus, when behaviour changed: the tool's own test, `docs/my-product/TOOLS-SPEC.md` if a payload moved, the
golden that payload invalidates, and one line in the commit body naming the invariant you touched. The goldens
under `rust/tests/golden/` are the only oracle now: `scripts/parity/` captured them and cannot re-run (it
imports the deleted TypeScript tree), so a payload that moves on purpose moves its golden in the same commit
and the diff is reviewed.

For a release, add the local asset-shape check from the command table, `sh -n install.sh` and — when `pwsh`
is on the machine — `pwsh -NoProfile -File scripts/test-install.ps1`; the build that ships is the workflow's,
the procedure is `.agents/skills/build-n-deploy/SKILL.md`, and `docs/maintainers.md` holds the distribution
facts.

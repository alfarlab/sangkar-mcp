# Maintaining sangkar

For whoever builds the artifacts or cuts a release. `README.md` is for users and `AGENTS.md` is for
whoever edits the code. This page covers how the release artifacts are built, what a GitHub Release
carries, how the root `install.sh` and `install.ps1` turn those assets into an installed binary, and the
checks to run before a tag. None of it ships in the release, which holds two binaries, one per platform,
and one checksum file.

Two files are named `install.sh`: the one at the repository root installs the `sangkar` binary from a
release tarball, and `agent/install.sh` installs the Agent Skills skill. This page is about the first,
and about `install.ps1` at the repository root, which is the same installer for Windows.

## Cutting a release

The procedure is `.agents/skills/build-n-deploy/SKILL.md`: the SemVer standard, the version string in
`rust/Cargo.toml`, the README sync, the `CHANGELOG.md` entry, the tag, and the GitHub Release. Follow that rather than
re-deriving it here.

The tag is `v[MAJOR].[MINOR].[PATCH]-[TAG].[ITERATION]` — `v0.7.0-beta.2`, or `v0.7.0` once the suffix
is dropped. `.github/workflows/release.yml` triggers on any `v*` tag: `meta` reads the version out of
`rust/Cargo.toml` and refuses a tag that disagrees, each of the two platform jobs builds the dashboard
(`npm --prefix webui ci`, `npm --prefix webui run build`) and then the binary with `--features
webui-assets` (without it `/` answers 503), the Linux job strips and asserts the glibc floor, the Windows
job asserts the PE header, and `publish` attaches exactly three assets to the GitHub Release — the Linux
tarball, the Windows zip and one `SHA256SUMS`. A `workflow_dispatch` run builds both platform jobs and
uploads their artifacts without creating a Release, so a release can be rehearsed.

## Distribution

One GitHub Release per tag, holding three assets:

1. **`sangkar-<version>-x86_64-unknown-linux-gnu.tar.gz`** — one stripped `sangkar` binary at the
   archive root, and nothing else. No launcher, no `README.md`, no `agent/`.
2. **`sangkar-<version>-x86_64-pc-windows-msvc.zip`** — one `sangkar.exe` at the archive root, and
   nothing else. `install.ps1` reads the archive's index and refuses any other shape before it unpacks
   anything.
3. **`SHA256SUMS`** — two lines, the tarball first and the zip second, each `<sha256>  <bare file
   name>`, written from inside the directory holding both archives so the names in the file are the
   asset names. Both installers match a line by exact file name and skip the other platform's.

The version in those names is `rust/Cargo.toml`'s `[workspace.package] version`, which is
`0.14.0-beta.1` today.

**The workflow does the whole build, in four jobs.** `meta` runs on `ubuntu-22.04` and reads that
version, refusing a tag that disagrees with it. `linux-x64` (`ubuntu-22.04`, `GLIBC_FLOOR: 2.35`) runs
`npm --prefix webui ci` and `npm --prefix webui run build` on Node 22, then `cargo build --release
--locked -p sangkar-cli --features webui-assets --target x86_64-unknown-linux-gnu`, strips the binary,
asserts the ELF header and the glibc floor, and uploads the tarball. `windows-x64` (`windows-2022`) runs
the same dashboard build on Node 22, then `cargo build --release --locked -p sangkar-cli --features
webui-assets --target x86_64-pc-windows-msvc`, with no `strip` step because the MSVC linker already
leaves a release binary without the symbols a transport needs; it asserts the PE image and archives
`sangkar.exe`. `publish` runs on `ubuntu-22.04` with `needs: [meta, linux-x64, windows-x64]`, downloads
both artifacts, writes the one `SHA256SUMS`, checks it holds exactly two lines, and creates the Release
with all three assets. It runs on a tag alone, so a dispatch rehearsal stops at the uploaded artifacts.
The feature build is not optional: `build.rs` embeds `webui/dist` under `webui-assets` and panics when it
is missing, so a release built without it ships no dashboard. There is no packaging script in the
repository.

**The glibc floor is 2.35, and it is a Linux promise.** The `linux-x64` job builds on `ubuntu-22.04`,
and the linker there may not use a symbol version newer than that image's libc. The workflow asserts it:
it reads the highest `GLIBC_x.y` symbol version out of the binary and fails when it is above the 2.35 in
its `GLIBC_FLOOR`. A build on this machine gets this machine's libc instead — `GLIBC_2.39` today — so a
locally built binary is fine to test and must not be published as a release. `ubuntu-22.04` is the floor
because its libc is the oldest glibc the project promises: a newer runner would silently raise what
every Linux user must have. The Windows zip has no libc floor to promise and no check of one: the
release body names Windows 10 and 11 on x86_64, and what the job asserts about the file is that it is a
PE image.

**The PE assertion is the Windows counterpart of the ELF one.** Before the `windows-x64` job archives
anything it reads the file's own header bytes: `MZ` at offset 0, `e_lfanew` at `0x3C` pointing at the
`PE\0\0` signature, and machine `0x8664`. A file that is not an x86-64 PE image fails the job instead of
reaching a user's machine.

**The installer URLs are branch URLs.**
`https://raw.githubusercontent.com/Alfar-Lab/sangkar-mcp/main/install.sh` and
`https://raw.githubusercontent.com/Alfar-Lab/sangkar-mcp/main/install.ps1` name `main`, not a tag, and
that is deliberate: each script resolves the version from the API at run time, so a versionless URL
keeps working after every release. Pointing users at a tagged copy would freeze the resolution logic.

## The installer

`install.sh` at the repository root is the only install path for the Linux binary. It needs a POSIX
shell, `uname`, `getconf` and `tar`, a downloader (`curl` or `wget`) and a sha256 tool (`sha256sum` or
`shasum`). It installs the binary in `$HOME/.local/bin` or `--bin-dir DIR`, then configures a systemd
user unit by default. `--no-service` installs only the binary.

`install.ps1` at the repository root is the only install path for the Windows binary. It is written for
Windows PowerShell 5.1 — the shell `irm ... | iex` runs — and for PowerShell 7, and it needs nothing
beyond what Windows carries: the zip is expanded with the .NET zip reader, so there is no `tar`
dependency, and on 5.1 it selects TLS 1.2 explicitly because some builds still default to 1.0. It
installs `sangkar.exe` in `%LOCALAPPDATA%\Programs\sangkar\bin` or `-BinDir DIR`, then registers a
Task Scheduler task named `Sangkar` that runs `sangkar daemon run` at logon. `-NoService` installs only
the binary. There is no Windows service and no elevation: the task runs as the invoking user.

**Both resolve the newest release, pre-releases included.** The default version comes from
`https://api.github.com/repos/Alfar-Lab/sangkar-mcp/releases?per_page=1`, taking the first `tag_name`.
The endpoint is the list, not `releases/latest`, because `latest` answers with the newest release that
is not marked pre-release and every release so far carries a `-beta.N` suffix. `--version V` and
`-Version V` skip the lookup and strip a leading `v`. Each installer unpacks the one file its archive
must hold at the root — `sangkar` for the tarball, `sangkar.exe` for the zip — so an asset shaped
differently fails before the destination is touched. `install.ps1` goes further and reads the archive's
index first: a zip holding anything but that single name is refused before extraction.

**Both verify before they write.** The archive's sha256 is compared against the release's `SHA256SUMS`,
and a mismatch or a missing entry stops the run before anything is unpacked or written. `SHA256SUMS`
holds one line per platform, so each installer looks for the line whose file name is exactly its own and
ignores the other. `install.sh` does not use `sha256sum -c`, which reads every line and would fail on
the other platform's archive. There is no fallback source: nothing is fetched from a package registry,
no mirror is consulted, and the GitHub Release is the only place a binary comes from.

**Each refuses the other platform by name.** `install.sh` names Linux x86_64 with glibc 2.35 or newer
and `install.ps1` names Windows x86_64, and the refusal is a real state rather than a documentation
shortcut: macOS, arm64, 32-bit and musl all have no build to download, and the Windows installer's gate
accepts `PROCESSOR_ARCHITECTURE=AMD64` and nothing else. Both checks run before the first network call
and before anything is written, so the only side effect of a refusal is the exit status. `install.sh`
prints its `export PATH=` line when the destination directory is not on `PATH`; `install.ps1` adds the
directory to the user `PATH` value when it is missing from it, and removes that entry on uninstall.

**The user's own service manager owns the daemon.** `install.sh` generates `sangkar.service` under the
user's systemd config directory, points it at the installed binary and the invoking shell's Sangkar
registry, then enables and starts it. systemd runs `sangkar daemon run` directly and captures logs in
the user journal. If allowed, `loginctl` enables lingering so the service runs before login. If
lingering is denied, the installer warns and the service starts at login. `install.ps1` registers
`schtasks /Create /TN Sangkar /SC ONLOGON /TR '"<binary>" daemon run'`, so the daemon starts when the
user logs on rather than at boot; a task that registers but does not start is reported and the binary
stays usable. Other service setup failures return nonzero and leave the verified binary usable.
Uninstall removes only what the installer itself recorded: a unit whose marker and `ExecStart` line
match, plus the binary, for `install.sh`; a task whose recorded name and action match, plus the binary
and its `PATH` entry, for `install.ps1`. Lingering is account-wide and may be needed by other services,
so it is not disabled. Settings, graphs and the machine data home are the user's state and stay.

**The daemon's machine home moves with the platform.** `SANGKAR_HOME` wins on both, unchanged except
for a leading `~`. Without it the root is `%LOCALAPPDATA%\sangkar` on Windows and `$XDG_CONFIG_HOME`
or `~/.config` plus `sangkar` on Linux. `install.ps1` reads that same Windows home when it waits for a
running daemon to release `daemon.pid` before replacing `sangkar.exe`, because Windows locks a running
executable.

**The goldens are a Linux gate, and the POSIX-gated cases are named.**
`rust/crates/sangkar-cli/tests/goldens.rs` opens with `#![cfg(unix)]`, and every fixture pins
`/payload/project/root` to `/tmp/sangkar-parity-capture/...`, which the byte gate compares exactly — so
the oracle is a Linux gate by construction. The suites that are POSIX-gated: `cli/tests/goldens.rs`
whole, `cli/tests/dispatch.rs` and `cli/tests/mcp_surface.rs` item by item, `tools/tests/index.rs`
whole, `index/tests/discover.rs` item by item, one inline test each in `cli/src/webui/tools.rs` and
`cli/src/webui/projects.rs`, one `kill -TERM` case in `daemon/tests/lifecycle.rs`, and the
`target_os = "linux"` cases in `core/tests/settings_pidlock.rs` and `store/tests/db_lock.rs`. Everything
else runs on both platforms, which is why the `windows` job's `cargo test --workspace` is evidence and
not a subset picked by hand.

CI (`.github/workflows/ci.yml`, two jobs, default working-directory `rust`) runs the `install.sh` gate
and the Rust chain on `linux`, and the `install.ps1` gate and the portable Rust set on `windows`.
`linux` runs `sh -n install.sh` and `sh scripts/test-install.sh` first. The latter uses a local release
fixture and simulated systemd commands, with no network or changes to the host's user manager. Then the
Rust chain: toolchain 1.100.0, cache, `cargo fmt --check --all`, `cargo clippy --workspace --all-targets
-- -D warnings`, `cargo test --workspace`. Then the dashboard, every npm step with `working-directory: .`
and `--prefix webui`: Node 22 (npm cache keyed on `webui/package-lock.json`), `npm --prefix webui ci`,
`npm --prefix webui test`, `npm --prefix webui run build`, Playwright Chromium install (`playwright
install --with-deps chromium`) with `CHROME_BIN` exported to `$GITHUB_ENV`, `cargo build --locked -p
sangkar-cli --features webui-assets`, and `npm --prefix webui run test:e2e`. The debug feature build is
needed because the e2e fixture boots `rust/target/debug/sangkar daemon run`, which must carry the
embedded dashboard. `windows` runs the `install.ps1` parse check first —
`[System.Management.Automation.Language.Parser]::ParseFile`, which fails on any parse error, the
PowerShell counterpart of `sh -n` — then `pwsh -NoProfile -File scripts/test-install.ps1`, a fake
release and a `schtasks` shim, so nothing is downloaded and no task is registered. Then `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm --prefix webui ci` and `npm
--prefix webui test`. It runs no `cargo fmt` and no e2e: formatting is a property of the files and
`linux` already gates it, and the e2e fixture is a Linux gate.

## npm is retired

Nothing is published to npm any more. The registry still serves `sangkar-mcp@0.6.0-beta.1`, the last
TypeScript build, for macOS, and it is unmaintained: it runs on Bun, it gets no fixes, and
it is not a supported install path for the native release. macOS is the one platform that still
needs it, because the native release carries no macOS build; Windows installs the zip with
`install.ps1` instead. `sangkar-mcp-linux-x64-gnu` was never
published — the native binary ships as a GitHub Release asset and nowhere else.

Registry state on 2026-11-25, from `npm view sangkar-mcp dist-tags`: `beta` serves `0.6.0-beta.1`,
`latest` serves `0.1.0-beta.0` (the `0.0.0-stage` holding version that took the tag when the name was
first claimed), and `sangkar-mcp-linux-x64-gnu` answers 404. Those tags are history, not a plan: `beta`
is the number the last TypeScript build already spent, so the native release took `0.7.0-beta.1` and
ships `0.7.0-beta.2` after the packaging change; a published number is never reused.

## Breaking-release cutover and rollback

`0.8.0-beta.1` cuts over to the compact-output contract (`docs/my-product/TOOLS-SPEC.md` §0)
and removes legacy fields. The maintainer announces the release only after:

- known clients have moved to the replacement fields (`coverage.unresolved_edges`, `totals`,
  `incoming_edges_total`, `read_status.stale`), and
- the contract checks in "Checks" below pass, including the golden suite.

### Cutover checklist

- [ ] Emitted contract, per `TOOLS-SPEC.md` §0.3 and §8: `read_status` has no `decisive`; no top-level
  `next_tools`; `index` `coverage` is `null`; `payload.files` counts are numbers when measured and `null`
  when unknown; `skipped` is absent until measured; a no-op reports `parsed: 0`, `failed: 0`.
- [ ] Historical aliases (`TOOLS-SPEC.md` §0.2) appear only in labeled migration prose: the §0.2 table and
  the sections marked historical (for example "Historical rationale" in §1.2). No current example, golden
  or doc sample shows them as emitted after cutover.
- [ ] Static routing lives in the embedded instructions; `suggested_next` and `next_call` stay per result.
- [ ] Breaking release notes say the release is breaking, and name each removed key and each `null` change.
- [ ] Rollback target is recorded (below) and reachable through the installer.
- [ ] Nothing is tagged or published by the cutover commit; tags and registry steps are separate.

**Rollback:** reinstall the last compatible release binary through the installer, for example
`sh install.sh --version 0.7.0-beta.4` (tag `v0.7.0-beta.4`, which predates the compact-output commit
`47ab249`). The graph schema does not change, so no schema migration runs in either direction. Tags and
publishing are separate steps, done by the maintainer.

## Checks

Run from the repository root; `cargo` comes from rustup, and the workspace pins 1.100.0 in
`rust/rust-toolchain.toml`.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd rust
cargo fmt --all --check                    # clean
cargo clippy --workspace --all-targets -- -D warnings   # no issues
cargo test --workspace                     # 1218 passed, 0 failed, 1 ignored, 77 suites
cargo test -p sangkar-cli --test goldens -- --nocapture
                                           # goldens: 60 compared (60 identical), 0 skipped in 0 fixture(s), 0 file(s) with differences
```

The Windows target's proof, on this machine, is a compile and a lint: there is no Windows host here, so
the tests run in `.github/workflows/ci.yml`'s `windows` job. The proxy is the same workspace compiled
for `x86_64-pc-windows-gnu` by the mingw-w64 cross toolchain this machine keeps in
`~/.local/mingw-cross` — provisioning of this checkout, not of the runner, which has the MSVC toolchain
and needs none of it. Last run was green: 0 errors, 0 warnings.

```sh
export PATH="$HOME/.local/mingw-cross/usr/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
cd rust
cargo check --workspace --all-targets --target x86_64-pc-windows-gnu --keep-going
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
```

The installers have their own gates, and they are the ones that catch a release-day defect:

```sh
sh -n install.sh                              # the script parses
sh scripts/test-install.sh                    # 0 of 59 checks failed
pwsh -NoProfile -File scripts/test-install.ps1   # 0 of 57 checks failed
pwsh -NoProfile -Command '$e=@(); $t=$null; [System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path install.ps1), [ref]$t, [ref]$e) | Out-Null; if ($e.Count) { $e; exit 1 }; "install.ps1 parses"'
```

The two harnesses build a fake release from local files, so nothing is downloaded and no service or task
is registered: `scripts/test-install.sh` simulates `systemctl` and `loginctl`, and
`scripts/test-install.ps1` simulates `schtasks`. Both counts are from this checkout's run; they move
when a check is added, so re-measure rather than trusting this number.

The golden suite is the durable oracle: `rust/tests/golden/**` and `rust/tests/vectors/**` hold the
answers captured while the TypeScript implementation still answered them, and the test replays every one
against the binary cargo just built. A change that moves an answer moves the golden in the same commit,
with a reason — it is the only thing that still says the two implementations agreed.

Asset shape, when a change touches packaging — both installers and the workflow depend on it:

```sh
npm --prefix webui ci                   # dashboard dependencies, from the repository root
npm --prefix webui run build            # writes webui/dist, which build.rs embeds under webui-assets
cd rust
# without --features webui-assets, / answers 503
cargo build --release --locked -p sangkar-cli --features webui-assets --target x86_64-unknown-linux-gnu
mkdir -p ../dist && cp target/x86_64-unknown-linux-gnu/release/sangkar ../dist/sangkar
strip ../dist/sangkar
cd ../dist
version=0.12.0-beta.1
tarball="sangkar-$version-x86_64-unknown-linux-gnu.tar.gz"
tar -czf "$tarball" sangkar
tar -tzf "$tarball"                      # exactly one line: sangkar
sha256sum "$tarball" > SHA256SUMS
cat SHA256SUMS                          # <sha256>  <bare tarball name>
```

`tar -tzf` printing exactly `sangkar` is the assertion: `install.sh` extracts that one member and fails
when the archive does not carry it, and `install.ps1` reads the zip's index and refuses anything but a
single `sangkar.exe` at the root. The zip's shape, checked the same way from either machine:

```sh
unzip -Z1 "sangkar-$version-x86_64-pc-windows-msvc.zip"   # exactly one entry: sangkar.exe
file -b sangkar.exe                                     # PE32+ executable ... x86-64
```

A real `SHA256SUMS` has two lines, not the one a local tarball-only assembly writes: `publish` hashes
both archives into one file, tarball first. `dist/` holds the assembled assets and is gitignored; a
locally built binary is for this check only, since it carries this machine's glibc. The Bun toolchain
and the TypeScript tree that used to sit beside it are gone: `rust/Cargo.lock` and
`rust/rust-toolchain.toml` pin the build.

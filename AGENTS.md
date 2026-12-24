# AGENTS.md

Guidance for an agent working **in** this repository. `README.md` is for users; this file routes to the
prompts under `.agents/prompts/`, which are for whoever edits the code.

## What this is

`sangkar-mcp` indexes one repository into a SQLite call graph and serves **seven read-only tools** over two
surfaces with identical behaviour: an MCP server (`sangkar mcp`, stdio) and a shell command
(`sangkar trace <name>`). Four answers: *is the graph current and what does it cover*, *what is connected to
X*, *what is going on here*, *what can this change reach*.

It is one native binary: the Cargo workspace under `rust/`, whose `sangkar-cli` crate is the `sangkar` command
and whose `main.rs` is the entry point. It ships as two release archives — one `sangkar` at the tarball
root, one `sangkar.exe` at the zip root — and the installers at the repository root download their
platform's archive, verify its sha256 against the release's `SHA256SUMS`, and install the binary. The
server, the indexer, the daemon and the report are that binary, with no interpreter in the path. The
`webui-assets` feature splits the build: the default is Rust-only and answers 503 on `/`, while the release
build embeds `webui/dist` so the dashboard is served by the binary. Two targets exist: a Linux x86_64
tarball for glibc 2.35 or newer, and a Windows x86_64 zip — `install.sh` refuses every non-Linux target in
a single line, and `install.ps1` refuses every non-Windows one the same way.

A call answers from one repository: `repo` selects among the registered ones by exact path or unique
basename, and a path may also name a linked worktree of a registered checkout (same Git common
directory), answered from its own graph — a call registers nothing and starts no watcher and no index
run, even when the daemon is already watching that checkout. A call that names none falls back to
`--repo-root` or the tree autodetected from `cwd` — so no tool takes a `project` argument.

Reads never start a watcher. `sangkar index` and the `index` tool run one worker themselves; only
`sangkar daemon run` watches anything, through the scheduler that admits one worker at a time over
every registered tree it is told to watch and the verified linked checkouts it derives for that
tree's Git family.

## Where to look

| File | Holds |
|---|---|
| [`.agents/prompts/rules.md`](.agents/prompts/rules.md) | The six module rules `cargo test -p sangkar-boundary` enforces — the crate DAG plus the `rusqlite`, stdout, tool-isolation and marker scans — the invariants that break the product when violated, the coding conventions, and the rule that these files move with the change they describe. **Read this before your first edit.** |
| [`.agents/prompts/project-layout.md`](.agents/prompts/project-layout.md) | The crate tree with one line per crate and module, the recipes (add a language, a tool, a payload field, a telemetry field, a table), and the data model in one screen. |
| [`.agents/prompts/run-build.md`](.agents/prompts/run-build.md) | How to build and run the binary on this machine, the command table, and the definition of done. |
| [`.agents/prompts/test-map.md`](.agents/prompts/test-map.md) | The map from "what you changed" to "the tests that will tell you". |
| [`.agents/prompts/gaps-n-future-works.md`](.agents/prompts/gaps-n-future-works.md) | Plan state, the four measured gaps the suite does **not** catch (test/class/method kinds, binding recall, a nested `target/` the ignore rules cannot see), and the work left after them. |
| [`webui/`](webui/) | The dashboard: Preact/Vite source in `src/`, unit tests in `tests/`, Playwright suite in `e2e/`. `npm --prefix webui run build` writes `dist/`, which `rust/crates/sangkar-cli/build.rs` embeds under the `webui-assets` feature. |
| [`assets/`](assets/) | The screenshots `README.md` embeds: the dashboard's Sangkar and Telemetry pages, plus the password gate, captured from the daemon serving this repository's own graph, and `logo.webp`, the mark the README opens with and `webui/src/assets/logo.webp` repeats for the dashboard header and favicon. |
| [`rust/`](rust/) | The implementation — a nine-crate Cargo workspace (`core`, `store`, `domain`, `tools`, `index`, `telemetry`, `daemon`, `cli`, `boundary`), and the only tree that ships. [`RUST-MIGRATION.md`](docs/my-product/RUST-MIGRATION.md) records how the port was cut over (plan: `.ppm/rust-migration/`). |
| [`docs/`](docs/) | The design record — read before changing behaviour. |

## Docs

- `docs/my-product/` — the **product design record**: `DESIGN.md` (objectives, contracts, absence
  semantics, acceptance), `TELEMETRY.md` (record schemas, the privacy prohibition, the verb, the report),
  `TOOLS-SPEC.md` (per-tool params, payload keys, budgets), `DATABASE.md` (tables, index plan, publish
  protocol), `TECH-SPEC.md` (runtime shape and the crate module system, and — in §2 and §5 — the
  TypeScript-era detail the port reproduced: Drizzle confinement, the parser strategy),
  `INDEXING-PIPELINE.md` (triggers, registration, the per-repo policy file), and
  `RUST-MIGRATION.md` (the decided Rust migration: parity bar, crate map, strangler mechanics, phases — plan
  in `.ppm/rust-migration/`).
- `docs/research/` — the **product-related research record**: the two reference implementations analysed
  from their own source (`TOOL-SURFACE.md`, `TOOL-USAGE-ANALYSIS.md`, `GRAPH-MODEL.md`,
  `STORAGE-ARCHITECTURE.md`, `INDEXING-PIPELINE.md`) and `tool-outputs/`, the real MCP payloads
  `TOOL-OUTPUTS.md` documents — the surface the seven tools were designed against.
- `docs/maintainers.md` — for whoever builds the artifact or cuts a release: distribution, the release
  assets, the installer, the checks. The procedure itself is the project skill
  `.agents/skills/build-n-deploy/SKILL.md`.
- `README.md` — for users, in a fixed shape: `## sangkar-mcp`, `## Installation & Requirements`,
  `## Usage` (`### MCP & Skill`, `### CLI`), `## License`. Maintainer material
  belongs in `docs/maintainers.md`, not in a new top-level README section.
- `rust/crates/sangkar-core/assets/INSTRUCTIONS.md` — the agent-facing text embedded as `INSTRUCTIONS_TEXT`;
  `rust/crates/sangkar-core/tests/instructions.rs` pins it byte for byte (7 131 bytes, 7 131 characters).

Changing behaviour that a doc specifies means changing the doc in the same commit.

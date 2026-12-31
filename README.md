<p align="center">
  <img src="assets/logo.webp" alt="Sangkar: a call graph medallion" width="160" />
</p>

## sangkar-mcp

A read-only MCP server over one repository's call graph, and the `sangkar` command that serves the
same seven tools from a shell. It indexes the tree into a SQLite database and answers four things:
what state the graph is in, what is connected to a symbol, what a change reaches, and what the index
could not cover. Each call answers from one repository. `repo` accepts a registered path, a unique
registered basename, or a linked worktree path. Omitting it uses the working directory’s repository
or the only registered one. The daemon serves a loopback dashboard with a project explorer, an interactive call graph with
per-node architecture health and blast radius, a tool console with JSON and TOON output, and live
telemetry; `SANGKAR_PASSWORD` puts the same dashboard behind a password for a tunnel.

![The Sangkar page of the dashboard: the call graph around one symbol of an indexed repository, with
the file explorer, the symbol's incoming and outgoing relationships, and the tool console](assets/sangkar-symbol-graph.png)

![The Telemetry page of the dashboard: four KPI cards over the selected window, the surface split, a
sortable per-function breakdown, the collapsible tool panel and the execution log](assets/telemetry.png)

The dashboard as the daemon serves it, against this repository's own graph: the `open_store` function
of the CLI crate, its callers and callees, and the tool console beside it. Both pages answer from the
same seven tools the shell and the MCP client call.

## Installation & Requirements

### Requirements

- **Linux x64 with glibc 2.35 or newer** — the floor is Debian 12, Ubuntu 22.04+ and Fedora 36+.
  `sangkar` is one native binary: no Node, no Bun, no JavaScript engine, no interpreter on `PATH`, and
  no dependency tree to install before indexing. The server, indexer, daemon and dashboard ship in
  that binary.
- **Windows 10/11 x86_64** — a native MSVC build, installed by `install.ps1` into
  `%LOCALAPPDATA%\Programs\sangkar\bin`, with the daemon as a logon task. The same one binary: no
  Node, no Bun, no WSL, no interpreter on `PATH`.
- **macOS has no native build.** It stays on the last TypeScript release,
  `sangkar-mcp@0.6.0-beta.1` — still on the registry, unmaintained. Each installer refuses every
  other target — `install.sh` macOS, Windows, arm64, 32-bit, musl and a glibc older than 2.35;
  `install.ps1` anything but a Windows x86_64 host — with one line naming the platform it supports.
- Reading an existing graph needs no network, daemon or index step: the daemon keeps it fresh,
  the server only reads.

### Install

```sh
curl -fsSL https://raw.githubusercontent.com/Alfar-Lab/sangkar-mcp/main/install.sh | sh
```

It resolves the newest GitHub Release, downloads `sangkar-<version>-x86_64-unknown-linux-gnu.tar.gz`,
checks that tarball's sha256 against the `SHA256SUMS` published beside it, and only then unpacks the
single `sangkar` binary into `$HOME/.local/bin`. A mismatch stops it before anything is written. The
newest release is read from the releases list rather than from `releases/latest`, because `latest`
skips pre-releases and every release so far is one.

| Flag | Effect |
|---|---|
| `--version V` | install that release instead of the newest; a leading `v` is stripped, so `--version v0.12.0-beta.1` and `--version 0.12.0-beta.1` name the same release |
| `--bin-dir DIR` | install somewhere other than `$HOME/.local/bin` |
| `--no-service` | install only the binary; leave any existing service unchanged |
| `--dry-run` | print the version, URL, destination and service plan without changing anything |
| `--uninstall` | stop and remove the installer-managed service for that binary, then remove the binary; keep settings, graphs and user lingering |
| `-h`, `--help` | usage |

`install.sh` supports Linux x86_64 with glibc 2.35 or newer and still refuses a non-Linux host — any
other target — with one line naming what is supported. It prints the `export PATH=` line when
`~/.local/bin` is not on `PATH`.

Run the installer as your normal user, not with `sudo`. With a systemd user manager, the
installer enables `sangkar.service` and starts the daemon in the background. It also tries to
turn on user lingering so the service starts after reboot **before login** and stays up after
logout. If the system denies lingering, the enabled service starts at login; a warning explains
how to enable boot startup. If the user manager is unavailable, the installer exits nonzero but
keeps the binary. Rerun it from a systemd user session to enable the service, or use `--no-service`
for a binary-only install. Rerunning also adds the service to an existing installation.

```sh
systemctl --user status sangkar.service
journalctl --user -u sangkar.service
sangkar daemon status
```

**Windows** — x86_64, in Windows PowerShell 5.1 or PowerShell 7; nothing is escalated:

```powershell
irm https://raw.githubusercontent.com/Alfar-Lab/sangkar-mcp/main/install.ps1 | iex
```

It reads the newest release from the releases list, for the reason above, downloads
`sangkar-<version>-x86_64-pc-windows-msvc.zip`, checks that archive's sha256 against the
`SHA256SUMS` published beside it, and only then unpacks the single `sangkar.exe` into
`%LOCALAPPDATA%\Programs\sangkar\bin`. A mismatch stops it before anything is written. It refuses a
host that is not Windows, or an architecture that is not AMD64, in one line.

| Flag | Effect |
|---|---|
| `-Version V` | install that release instead of the newest; a leading `v` is stripped, so `-Version v0.12.0-beta.1` and `-Version 0.12.0-beta.1` name the same release |
| `-BinDir DIR` | install somewhere other than `%LOCALAPPDATA%\Programs\sangkar\bin` |
| `-NoService` | install only the binary; leave any existing logon task unchanged |
| `-DryRun` | print the version, archive, URL, destination and task plan without changing anything |
| `-Uninstall` | delete the logon task this installer registered, then the binary and the user `PATH` entry; keep settings, graphs and the data home |
| `-Help` | usage |

A running daemon holds `sangkar.exe` open, so the installer stops it before it replaces the binary
and waits as long as `daemon stop` does. Unless `-NoService` is passed, it then registers the
`Sangkar` Task Scheduler entry — `schtasks /Create /TN Sangkar /SC ONLOGON /TR "<dest>" daemon run
/F`, then `schtasks /Run /TN Sangkar` — so the daemon starts at your logon, as you, with no
elevation. Last, it adds the bin directory to the user `PATH`, the one registry write it makes. Two
commands prove the install:

```powershell
schtasks /Query /TN Sangkar
sangkar daemon status
```

`0.15.0-beta.1` is the version this tag ships: it lives in `rust/Cargo.toml` under
`[workspace.package]`, and the binary reports it during MCP initialization. Pin a release through the
installer's version flag — `--version`, or `-Version` on Windows; the CLI has no flag that prints a
version.

**macOS has no native build.** It installs `sangkar-mcp@0.6.0-beta.1` from the registry: the last
TypeScript build, unmaintained, kept because that platform has no native one. It needs Bun.

### From a checkout

From the repository root, build the dashboard with Node 22.12+ and npm before embedding it:

```sh
npm --prefix webui ci
npm --prefix webui run build
cd rust
cargo build --release --locked -p sangkar-cli --features webui-assets --target x86_64-unknown-linux-gnu
./target/x86_64-unknown-linux-gnu/release/sangkar status --repo-root /path/to/repo
```

The workspace pins Rust in `rust/rust-toolchain.toml`. Omit `--features webui-assets` for a Rust-only
build without the dashboard. The release workflow builds on Ubuntu 22.04 to enforce the glibc 2.35
floor; a binary built on a newer system may require a newer glibc.

On Windows, the same dashboard build and the same crate for the Windows target:

```powershell
npm --prefix webui ci
npm --prefix webui run build
cd rust
cargo build --release --locked -p sangkar-cli --features webui-assets --target x86_64-pc-windows-msvc
.\target\x86_64-pc-windows-msvc\release\sangkar.exe status --repo-root C:\path\to\repo
```

### First index

`sangkar index` is the bootstrap: the one command that builds the graph with no client attached and
no file change needed to start it. It is the same work as the MCP `index` tool, with identical
arguments.

```sh
cd /path/to/repo
sangkar index      # index the tree into <repo>/.sangkar/graph.db
sangkar status     # the envelope as TOON; --json prints the same envelope as JSON
```

Until the graph exists, read tools return a `bootstrapping` envelope and exit 1. For human use,
`sangkar status` instead prints `no index at <dataDir>/graph.db yet` and exits 0. Use
`sangkar status --json` for the `bootstrapping` envelope and exit 1.

The repository is found by walking up from the current directory: the nearest ancestor holding
`.sangkar`, else the nearest holding `.git`, else the current directory itself. `--repo-root` states
it explicitly, which is what a script should do.

A tree found *above* the current directory is a guess, and `sangkar index` says so before it reads
anything: it prints the directory it started in, the chain of parents it walked, and the tree it
settled on, then asks `continue with this repo? (y/N)` — Enter means no, and a no writes nothing at
all. Two runs never ask: one started in the tree itself (`levels: 0`, the first index of a fresh
checkout), and one that passes `--yes`. Without a terminal the question cannot be asked, so the run
is refused (exit 2, with the reason and the three ways forward on stderr) unless the tree is already
registered **and** at most 3 levels above the working directory; `sangkar repo add <path>` is how a
tree stops being asked about, and `--yes` is what a script passes.

### Where the data lives

One directory per working tree, beside the code it describes, and one directory per installation
for what belongs to the machine rather than to a tree:

```
${XDG_CONFIG_HOME:-$HOME/.config}/sangkar/
  config.json    this installation's defaults, created on the first run
  sangkar.json   the registry of registered trees
  daemon.pid     the daemon's singleton lock
  daemon.log     detached daemon log (`sangkar daemon start`); systemd service logs go to the journal
```

On Windows the machine home is `%LOCALAPPDATA%\sangkar`, holding the same `config.json`,
`sangkar.json`, `daemon.pid` and `daemon.log`; `SANGKAR_HOME` moves it on either platform. That is a
different root from the program directory `install.ps1` writes,
`%LOCALAPPDATA%\Programs\sangkar\bin`.

And, per tree:
```
<repo>/.sangkar/graph.db          the graph
<repo>/.sangkar/config.json       watch and telemetry settings, written by sangkar repo config
<repo>/.sangkar/graph.db-wal      WAL sidecars, never committed
<repo>/.sangkar/graph.db-shm
<repo>/.sangkar/write.lock        single-writer lock, outside the database
<repo>/.sangkar/.gitignore        a single `*`, written on first index
```

The data dir carries its own `.gitignore` holding one `*`, so git ignores everything inside without
the repository's tracked `.gitignore` being edited, and `.sangkar` is excluded from discovery the way
`.git` is — otherwise each index would index the previous database. One database belongs to one
working tree, including a linked `git worktree`, reported at `payload.graph.db_path` in `sangkar status --detail diagnostics`; a data
dir holding an index of a different tree is refused with `wrong_project_db`, so a mis-pointed
override is an error, not a quietly wrong answer.

`--data-dir` is the only override, and a relative value resolves against the repository root. It
exists because the checkout is not always somewhere you can write:

- **read-only mounts.** A source tree mounted read-only, an image layer, or a CI checkout cannot hold
  `.sangkar/` at all. Indexing into a writable directory leaves the tree byte-for-byte untouched.
- **network filesystems.** SQLite needs working locks and a local filesystem for WAL; NFS, SMB, most
  FUSE mounts and synced folders do not provide that, and a half-checkpointed `graph.db-wal` is a
  corrupt graph. Keep the database on local disk and serve the tree over the mount.

### Global settings

The first run writes `<home>/config.json` with every default spelled out, and it is meant to be
edited by hand afterwards:

```json
{
  "watch": true,
  "watch_interval": 2000,
  "telemetry": true,
  "daemon": { "host": "127.0.0.1", "port": 7317 },
  "budgets": { "default_tokens": 1200, "max_tokens": 32000 }
}
```

| Key | Effect |
|---|---|
| `watch` | whether the daemon watches a registered tree that has no `watch` of its own; `false` reports it `skipped` |
| `watch_interval` | that tree's poll period in milliseconds, clamped to 1000–300000 |
| `telemetry` | whether to record usage when the selected repository has no `telemetry` setting |
| `daemon.host` / `daemon.port` | what `sangkar daemon run` binds when the flag is absent, so `daemon start` and the foreground run agree; loopback only, `0` asks the kernel for a port |
| `budgets.default_tokens` / `budgets.max_tokens` | the fallback per-call budget and the ceiling above which a call is refused `budget_too_large`; `default_tokens` is clamped to `max_tokens`, and `max_tokens` can only lower the hard 32000 ceiling |

A repository's own `<repo>/.sangkar/config.json` overrides these three keys for that tree —
`watch`, `watch_interval`, `telemetry` — and `sangkar repo config <path>` writes it. A missing or
malformed key takes the machine value, never a silently invented one; a tree with no file at all is
the normal state and falls back without a word, and `status` reports which file it read as
`payload.config.source` (`project` or `global`) when asked for `--detail diagnostics`. Precedence, widest override first: command-line
flag, then environment variable, then this file, then the built-in default.

### Environment

Four settings the process environment decides, so they outrank the file:

| Variable | Default | Meaning |
|---|---|---|
| `SANGKAR_CURSOR_KEY` | empty | HMAC key for pagination cursors, 32 bytes or more; when unset the process generates its own key, so cursors do not survive across invocations — set it to share cursors between processes |
| `SANGKAR_HOME` | `${XDG_CONFIG_HOME:-$HOME/.config}/sangkar` on Linux, `%LOCALAPPDATA%\sangkar` on Windows | the machine-level home, holding `config.json` (the defaults above), `sangkar.json` (the registry), `daemon.pid` and `daemon.log`; an empty value counts as unset |
| `SANGKAR_PASSWORD` | unset | WebUI password, and the switch that opens the dashboard to a tunnel: unset (or empty) keeps the loopback-only listener and asks for no authentication; set makes the listener accept any `Host` value and requires a session token on every API call, with tokens lasting 7 days. TLS must terminate at the tunnel, because the listener speaks plain HTTP on loopback — use a long random value, and changing it signs every session out |
| `SANGKAR_TELEMETRY` | the selected repo's `telemetry`, then the global default | exact value `off` disables recording for all repos; any other set value enables the fallback for repos without their own setting |

Completed CLI tool calls, `sangkar index`, and MCP tool calls append one record to the selected
repo's `<dataDir>/telemetry/YYYY-MM-DD.jsonl` when enabled. Only argument names are recorded, not
values. New records include an exit code and a fixed exit message, not raw error text.
The dashboard's Telemetry page folds the window on the host's own calendar and shows it as four KPI
cards — executions with a window-over-window delta, success rate, median/p95/max latency, and active
days with a per-day sparkline — over the surface split, a sortable per-function breakdown with surface
chips, a collapsible per-tool and index panel, and the execution log with filters, search and a row
inspector. Older logs remain readable. No records are uploaded. The old `sangkar telemetry`
HTML report is retired; the dashboard is served by the daemon on loopback (see
[docs/my-product/WEBUI.md](docs/my-product/WEBUI.md)).

Maintainer detail — how a release is cut, what its GitHub Release carries, how the root `install.sh`
installs it, and the check list to run before a tag — is in [docs/maintainers.md](docs/maintainers.md).

## Usage

### MCP & Skill

The command a client registers as its stdio server:

```sh
sangkar mcp --repo-root /path/to/repo   # --data-dir /path/to/dir is the optional second flag
```

stdout carries the MCP protocol and nothing else; diagnostics are JSON lines on stderr, one record per
event. The text part of a `tools/call` result is the same envelope the CLI prints, encoded as TOON;
`sangkar mcp --json` delivers that text as JSON instead and changes nothing else on the wire.

| Tool | What it answers |
|---|---|
| `status` | The generation being served, how stale the tree is, and per-path coverage. Use `detail: "diagnostics"` for the language census and other diagnostics. Call it before saying something does not exist. |
| `summary` | The situation in a few hundred tokens: the working-tree diff (default), the whole repo, or one area, with risk, blast radius and test gaps, then a `health` block of the graph's cycle and orphan counts; `detail: "health"` lists the circular dependency chains and orphan symbol candidates. |
| `trace` | Callers, callees, implementers, importers and tests for one query, grouped by edge and tier; several matches come back as candidates, not a guess, and the neighbour whose edge closes a dependency cycle carries `cycle: true`. |
| `search` | Symbols by keyword (BM25) with file and line ranges. Use `detail: "ranking"` for scores, in/out degrees, `instability`, and the hub, cycle and orphan `flags`. |
| `impact` | What a change set reaches: dependents, affected entry points, the tests that cover them, and a risk score; defaults to the working-tree diff. |
| `expand` | More detail for one item from an earlier answer — `members`, `edges`, short `source`, or `coverage`. |
| `index` | Force a full or fast re-index, or repair a graph the daemon could not fix. Not for normal use. |

Every answer has the same shape — `status`, `summary`, `read_status`, `coverage`, `totals`, `truncated`,
`truncation_reason`, `next`, then the tool's `payload` — though `truncation_reason`, `next` and `payload`
are absent when null and `coverage.not_indexed` is absent when empty. On the CLI/MCP wire only, `impact`
folds `summary`, `read_status` and `coverage` into one `meta` object after `status`; the typed envelope
and the webui API keep them. `index` has `coverage: null`; find run counts in `payload.files` and use
`status` for graph coverage.

**Breaking changes in `0.15.0-beta.1`:** `impact`'s CLI/MCP wire envelope carries `meta` in place of
`summary`, `read_status` and `coverage`; its `payload.impacted` is grouped by directory then file
basename, with rows omitting `id` and default fields (`kind: "function"`, `hop: 1`, `via: "calls"`,
`tier: "extracted"`, `tested: false`); `risk.drivers` is a compact object; `unmatched_files` is omitted
when empty and zero `unresolved.buckets` are omitted. `summary` `scope: "repo"` publishes no
`payload.not_indexed` (use `coverage.not_indexed`, `coverage.skipped` and `totals.not_indexed_total`),
and a truncated repo answer mints no `next`. See [TOOLS-SPEC.md](docs/my-product/TOOLS-SPEC.md) for the
exact contracts.

**Breaking changes in `0.14.0-beta.1`:** cursor tokens are compact signed binary tokens (about 35
characters unbound, 45 with a repository bound) and earlier tokens are refused `cursor_invalid`; a
`trace` lists only unresolved rows inside the symbol's span, and its item rows no longer carry `file`;
`expand` outline members carry `name` (accepted back with `path`); `search` returns one row per Python
file; `coverage.not_indexed` is grouped per directory with `count`; `summary` and `impact` report
freshness from the same check as `status`. See [TOOLS-SPEC.md](docs/my-product/TOOLS-SPEC.md) and
[DATABASE.md](docs/my-product/DATABASE.md) for the exact contracts.

**Breaking change in `0.8.0-beta.1`:** CLI and MCP no longer emit `read_status.decisive`, `next_tools`,
or duplicate per-tool fields. Use `read_status.stale` for freshness and `coverage`, `totals`, and
`truncated` for completeness. Use the embedded instructions for tool routing. See the
[client migration guide](docs/my-product/TOOLS-SPEC.md#0-consumer-migration-compact-output-cutover)
for field mappings and rollback, and the [changelog](CHANGELOG.md) for the full release notes.

Registered names are exactly these seven, in this order: no `_tool` suffix, no aliases, no eighth name.
Six take an optional `budget` in tokens, defaulted per tool (`status` 800, `summary` 1200, `trace`
3200, `search` 2000, `impact` 2500, `expand` 2500); `index` has none, because a repair call has no
payload worth paging. Above the installation's ceiling — `budgets.max_tokens`, 32000 unless the
global config lowers it — and below the smallest size an answer can take, the call is refused with
`budget_too_large` and a hint naming the floor.

A tree is watched only once it is registered, and registration leaves the tree untouched:

```sh
sangkar repo add .            # register this tree in ${XDG_CONFIG_HOME:-$HOME/.config}/sangkar/sangkar.json
# Only if no systemd service manages Sangkar:
sangkar daemon start          # manual background daemon for this boot only
sangkar daemon status --json  # report.url is the dashboard, http://127.0.0.1:7317 by default
```

`sangkar repo list`, `repo remove <path>` and `repo config <path>` edit the same registry; `config`
writes `<path>/.sangkar/config.json` — the three per-repo switches (watch, watch interval 1000–300000
ms, telemetry), which the daemon re-reads every five seconds. Those three flags may sit before or
after the path (`repo config --watch false .` is the same call as `repo config . --watch false`); a
token starting with `--` is a flag, never a directory name. An unregistered tree is still usable one
command at a time by naming it with `--repo-root`, but its graph is only as fresh as the last
`sangkar index`.

A linked worktree has its own database. To pin an MCP session to one checkout, configure that
checkout’s paths:

```json
{
  "mcpServers": {
    "sangkar-app": {
      "command": "sangkar",
      "args": ["mcp",
               "--repo-root", "/work/app", "--data-dir", "/work/app/.sangkar"]
    }
  }
}
```

If `/work/app` is registered, pass `{"repo":"/work/app.feature"}` to query its linked worktree
from the same MCP session. Sangkar uses that worktree’s own graph. If the graph is absent, it
returns `bootstrapping`; it does not register the worktree, start a watcher, or fall back to a
basename match.

To pin a separate session to the worktree, use `--repo-root /work/app.feature` and
`--data-dir /work/app.feature/.sangkar`. Sharing one data directory between checkouts causes
`wrong_project_db`.

**A registered checkout’s worktrees are built for you.** While the daemon runs, every repository
family with at least one registered checkout that is watched and reachable is asked once by Git
(`git worktree list --porcelain -z`), at the first watched anchor in registry order, which linked
checkouts exist; each verified one is watched with its own `<checkout>/.sangkar` and its own graph.
The set is adopted in memory — a derived checkout is never added to `sangkar.json` — so it ends with
the daemon process. That checkout’s own `<checkout>/.sangkar/config.json` still decides its interval
and `watch: false` there opts it out; a registered `watch: false` wins over the listing, and a family
with no watched registered anchor derives nothing.

**The first graph needs no edit.** A checkout the daemon adopts is asked for a run without waiting
for an edit: on its first observation a missing graph, or a private copy of a same-family checkout’s
graph that may be repaired, is built immediately. A graph that checkout already owns is left
untouched, and a graph it cannot prove it may write is refused with one note on stderr and no run at
all — a change noticed meanwhile does not turn the refusal into a refresh. The daemon runs one index
child at a time across every checkout it watches, registered refreshes first and then arrival order;
nothing is preempted, and a queued job is dropped rather than left hanging when the daemon stops.

With the daemon stopped, or automation unavailable, the checkout stays cold — `bootstrapping` until
something builds it, because a read never indexes:

```sh
# daemon on: the checkout is watched, and its first graph is built for you
sangkar status --repo-root /work/app.feature --json

# daemon off, or a daemon that cannot cover this checkout: build its own graph
sangkar index --repo-root /work/app.feature --no-register
sangkar status --repo-root /work/app.feature --json
```

`--no-register` leaves the worktree out of `sangkar.json`; dropping it registers the tree after a
successful run. `sangkar index` spawns the same worker the daemon does, so both paths meet the same
ownership checks.

**Never share a graph between checkouts, and never delete one.** A data dir belongs to the checkout
whose canonical directory it is. Only a private copy of a same-family checkout’s graph is repaired
automatically, and that repair rebuilds every row from *this* checkout’s tree into a new file and
renames it over the copy — the copy is never migrated from, seeded from, mutated or deleted first. A
foreign or shared graph, a link or a hard link where a plain file belongs, an unsealed header and a
newer schema are all refused and left exactly as they were, `--force` included (`wrong_project_db`
naming the owner for the ownership cases). The way out is `--data-dir` pointing at a fresh private
directory inside the checkout.

`agent/SKILL.md` is a portable [Agent Skills](https://agentskills.io/specification) skill telling an
agent which tool to call, in what order, and how to read the envelope it gets back. `agent/install.sh`
symlinks it into the skill directories of Claude Code, Codex, OpenCode and Pi (`--scope project`
writes a `.agents/skills`-style path inside a repository instead):

```sh
./agent/install.sh --dry-run && ./agent/install.sh
```

Two files are named `install.sh` and they install different things: `./install.sh` at the repository
root installs the `sangkar` binary, `./agent/install.sh` installs this skill. The skill only tells an
agent which tool to call — the binary still has to be there to answer.

See [agent/README.md](agent/README.md) for the per-harness paths and the server registration each
client needs before the tools exist at all.

### CLI

```sh
sangkar <tool> [arguments] [global flags] — the name is the first token that is not a global flag
```

| Example | What it does |
|---|---|
| `sangkar status` | The envelope as TOON: `status` and its `summary`, then `read_status`, `coverage`, `totals` and the payload. |
| `sangkar status --json` | The same envelope as one line of JSON. |
| `sangkar search 'handleRequest'` | Symbols matching a keyword. |
| `sangkar trace 'db.write' --depth 1 --direction out` | Callees of one symbol, one hop. |
| `sangkar impact` | What the working-tree diff reaches. |
| `sangkar index --mode fast --force` | Force a fast re-index. |
| `sangkar index --repo-root /work/app.feature --no-register` | Build one linked worktree’s own graph, without adding it to the registry. |
| `sangkar repo add .` / `sangkar daemon start` | Register this tree, then start the daemon that watches it. |
| `sangkar trace --help` | `trace`'s own usage, exit 0. |

- Every tool answer is one envelope — the same eight metadata fields plus `payload` — delivered as
  [TOON](https://toonformat.dev), the token-oriented spelling of the same JSON data; `--json` prints
  that envelope as one line of JSON instead. Field names and their meaning are identical in both
  renderings, and `status` renders like every other tool.
- `--repo-root <path>`, `--data-dir <path>`, `--json` and `--help` are globals: they may sit before or
  after the command name, in `--flag value` or `--flag=value` form — the name is the first token that
  is none of them, and no command sees its own position matter. A global a command has no use for is
  accepted and ignored, never refused, on either side of the name (`--json status` and `repo add .
  --json` both run); a value flag with no value is still a usage error, exit 2, answered with that
  command's usage block. What each command does with them: a tool honours all four; `repo` changes
  only `list`, so `--json repo list` and `repo list --json` are the same JSON document; `worker`
  honours the two path flags and ignores `--json`; `daemon` ignores the two path flags and honours
  `--json` for `status` only.
  With no command name at all, `sangkar --repo-root <path>` is the MCP server, because `mcp` is the
  default — and `--repo-root` takes the token after it as its value, so `sangkar --repo-root status`
  serves the tree named `status` rather than reporting a status.
- `--yes` belongs to `index` alone: it answers the confirmation described in [First index](#first-index)
  for a run that has no terminal to ask on.
- `--help` exits 0 with that tool's usage block, or, on a verb, the verb's own usage line — `sangkar
  daemon --help`, `sangkar repo --help`, and so on — answered before any argument is checked.
- `sangkar index` streams progress as JSON log lines on stderr and exits 0 once it publishes. It
  normally leaves stdout empty; `sangkar index --json` prints one run envelope there.
- Exit codes, from the envelope's status: `0` for `ok`, `ambiguous` and `not_found` — a negative
  answer is still an answer — `1` for `error` and `bootstrapping`, `2` for a usage refusal. `sangkar
  index` has two of its own, because it is the worker rather than a tool call: `2` when nothing
  changed and there was nothing to publish, `75` when another indexer holds the lock.

## Acknowledgements

Sangkar thanks these projects as an inspiration and reference:

- [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp)
- [code-review-graph](https://github.com/tirth8205/code-review-graph)

## License

MIT — see [LICENSE](LICENSE). The grant covers the package as published, including the migration SQL
compiled into the binary. `rusqlite` and `libsqlite3-sys` (MIT, with SQLite itself in the public
domain), the `tree-sitter` and grammar crates (MIT), `rmcp` (Apache-2.0) and `serde_toon_format` (MIT)
keep their own licenses.

### Support Me
[![Trakteer](https://img.shields.io/badge/Trakteer-ljosalfar-BE1E2D?style=flat-square)](https://trakteer.id/ljosalfar)

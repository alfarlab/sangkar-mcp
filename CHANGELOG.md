# Changelog

## [0.15.0-beta.1] — 2026-12-31

**Breaking changes:**

- **Compact `impact` wire envelope.** On the CLI/MCP wire only, `impact` replaces `summary`,
  `read_status` and `coverage` with one `meta` object placed after `status`, carrying `generation`,
  `stale`, `stale_reason` (when present), `complete`, `indexed`, `skipped`, `failed` and
  `unresolved_edges`; the typed envelope and the webui API keep the typed shape.
- **Grouped `impact` payload.** `payload.impacted` nests directory key → file basename → rows; rows
  omit `id` and default fields (`kind: "function"`, `hop: 1`, `via: "calls"`, `tier: "extracted"`,
  `tested: false`); `unmatched_files` is omitted when empty; zero `unresolved.buckets` are omitted;
  and `risk.drivers` is a compact object of the facts the score reads.
- **`summary` repo scope drops `payload.not_indexed` and mints no cursor.** `coverage.not_indexed`,
  `coverage.skipped` and `totals.not_indexed_total` still carry the skip facts; every repo list is
  bounded, so a budget cut reports `truncated: true` and `truncation_reason: "budget"` with no `next`.

**Fixes:**

- **Health read.** `CYCLES_SQL` marks the ranked cycle list `MATERIALIZED`, so `summary` with
  `detail: "health"` evaluates the ranking once instead of repeating it for every joined node.

## [0.14.0-beta.1] — 2026-12-24

**Breaking changes:**

- **Compact binary cursors.** Cursor tokens are now a binary v2 payload signed with a 96-bit
  HMAC-SHA256 tag: `base64url(payload).base64url(tag)`. A typical token is ~35 characters unbound and
  ~45 with a repository bound (down from ~170), carrying the generation (packed for `g-<6 hex>`),
  tool id, 8-byte argument and repository digest slots, and a canonical varint position. Earlier
  version-1 tokens are refused as `cursor_invalid` — any in-flight page must be re-requested. The
  refusal order (shape, MAC, generation, then repo/tool/args) is unchanged. See `DATABASE.md` §8.
- **Quieter envelopes.** On the CLI/MCP wire, `truncation_reason`, `next` and `payload` are omitted
  when null, and `coverage.not_indexed` is omitted when empty. `webui` API keeps the typed shape.
- **Grouped skip lists.** `coverage.not_indexed` folds a directory's rows into one `{path, reason,
  count}` row when it has at least three rows; `coverage.skipped` still equals the sum of `count`.
  `summary`'s `payload.not_indexed` stays an ungrouped paged file list.
- **Trace.** `payload.unresolved` lists only unresolved sites inside the traced symbol's line span
  (the census and `coverage.unresolved_edges` stay file-wide), and item rows are
  `{id, qn, kind, line, hop}` without the duplicate `file`.
- **Expand outline.** Members carry the short `name` (no `qn`); `expand(target: <name>, path: <file>)`
  and `trace` accept it back.
- **Search.** A Python file's `module` + `file` duplicate collapses to the single `file` row, keeping
  the better rank and score.
- **Freshness.** `summary` and `impact` take `read_status` from the same `check_freshness` verdict as
  `status`; `summary scope=repo` coverage is repository-wide, so `skipped` matches `status`.

**Fixes and efficiency:**

- **Budget order.** Unpinned `coverage.not_indexed` rows trim first, then payload lists down to one
  row (largest first), then remaining list tails, and pinned rows last; paging positions advance only
  by drops from the paged list itself.
- **Python binding recall.** The extractor records parameter annotations and `self`/class attribute
  types, and the resolver binds `svc.run()` / `self.repo.save()` through them. Python stdlib receivers
  (`re.compile`, `json.loads`, `os.path.join`) bucket as `builtin_stdlib`. A fresh index of the
  measured Python tree (681 files, commit `60ba2b7`) reports 20,078 unresolved sites (82.5% of call
  sites; 5,858 `receiver_type_unknown`, 2,797 `builtin_stdlib`); the earlier `cognesia-server`
  baseline is a different tree, so the two are not a like-for-like delta.
- **Entry points and flows.** Finalize writes `is_entry = 1` and `reachable_count` for Python handlers
  decorated with route/task/command decorators, so `summary` and `impact` report real entry points and
  flows; every other node stays `is_entry = 0` with `reachable_count` NULL. No schema migration is
  needed — the columns already exist.
- Dashboard: the health panel notes entry points are detected for Python route/task/command
  decorators, and trace relationship rows derive the file path from the qualified name.

## [0.13.0-beta.3] — 2026-12-10

- **A linked worktree builds itself.** While the daemon runs, every Git repository family with at least one registered checkout that is watched and reachable is asked once — `git worktree list --porcelain -z`, at the first watched anchor in registry order, whose interval becomes the family's default — which linked checkouts it has, and each verified one is watched with its own `<checkout>/.sangkar`. Such a checkout is asked for a first run without waiting for an edit, so a missing graph, or a private copy of a same-family checkout's graph that may be repaired, is built on its first observation. The derived set is memory only: never in `sangkar.json`, never in `daemon.state.json`. Its own `config.json` still decides the interval and `watch: false` there opts it out, a registered opt-out wins over the listing, and a family with no watched registered anchor derives nothing. A listing that cannot be read keeps what the last good answer justified; a destination this checkout may not write is one note on stderr and no run at all, even when a file changes meanwhile.
- **One index child at a time.** Every watcher of one daemon — registered and derived — shares a single slot: refreshes of registered trees first, then arrival order, one pending ticket per checkout, and a second request for a queued checkout declined until the next poll. Waits are cancelable, so a daemon stop never hangs on a queued job, and the slot is released only after the spawned child has been killed and reaped. Nothing is preempted, and `sangkar index` and the `index` tool do not queue behind it: they run their own worker against the same per-checkout `write.lock`, which is what serialises two writers.
- **A graph another checkout owns is not written.** The worker classifies its data dir before it creates the directory and takes the lock, and again under the held `write.lock` before `.gitignore`, migration, the diff or failure metadata: missing, this checkout's own, or a private copy of a same-family checkout's graph that may be repaired. A repair rebuilds every row from this checkout's own tree into an empty stage and renames the sealed file over the copy, which is never migrated from, seeded from, mutated or deleted on the way. A foreign, shared, symlinked or hard-linked graph, an unsealed one and a newer schema are refused and left untouched, `--force` included; the way out is `--data-dir` pointing at a fresh private directory inside the checkout, never a deleted or shared database. No schema, table, column or migration changed.

## [0.13.0-beta.2] — 2026-12-09

- **The one-hop panel folds away.** The right column's relationship body is a disclosure now: its heading is the button, `aria-expanded` and `aria-controls` state what it owns, and closing it hands that half of the column to the MCP tool workbench while the heading stays as the column's last row. Both states keep the same three grid tracks in the same kinds, so the browser animates the rows instead of snapping; reduced motion drops the tween, and a closed body is `inert` and out of the accessibility tree. This costs the workbench and the relationship body a heading's height between them — they now share the column less that heading, rather than exactly half each.
- **Every relation is told apart by colour.** The project graph draws all four families as solid lines — `calls` green and thickest, then `inheritance` amber, `imports` blue and `containment` grey, with an unknown relation neutral and lightest — and the line's width repeats the same order, so the skeleton survives a reader who cannot separate the hues. `other` is painted first and `calls` last, so a call line stays readable where two relations connect the same pair.
- **A square tool workbench.** The console no longer rounds its own corners inside the right panel, so it fills its slot instead of double-rounding against the panel edge.

## [0.13.0-beta.1] — 2026-12-09

- **The report folds executions.** `report.execution_summary` carries the whole window in one field — call count, latency percentiles, a status tally, one row per function with its own outcome counts and p50/p95/mean/max, the share each surface carried, and a per-day count with its outcomes — folded in the same pass that fills the capped `executions` array. A row that falls out of the 200-row detail list is still counted in every aggregate. Functions and surfaces are ordered by calls then name, days chronologically, and statuses such as `bootstrapping` stay `other` rather than becoming errors.
- **A rebuilt Telemetry page.** A wide container of its own with a header showing the project, the live state, the three presets and their `since` dates, the updated clock and a countdown to the next refresh. Four KPI cards — executions with a window-over-window delta, success rate with outcome chips, median latency with p95/max, active days with a per-day sparkline — then the surface split, a sortable per-function breakdown with surface chips (All, WebUI, MCP, CLI, and Other when the fold holds a prefix with no chip), a collapsed per-tool / relations / index panel, and the execution log with surface and problem filters, a search over function and argument names, and a row inspector. Every interaction is client-side over the window already fetched; every measured column names its unit (`ms`).
- **Local days instead of UTC.** `--since` floors to the daemon host's local midnight, and `days`, `unresolved_trend` and the per-day counts turn over there too, so a call recorded just after local midnight belongs to that day. `Nd` steps the calendar rather than subtracting 24-hour multiples, so a window that spans a DST change still starts on the date it names. The daily JSONL file name stays a UTC date, because it is a storage partition rather than a calendar; existing logs keep reading.

## [0.12.0-beta.1] — 2026-12-07

- **Windows support.** A native MSVC build, `sangkar-<version>-x86_64-pc-windows-msvc.zip` beside the Linux archive, and `install.ps1` to install it: the newest release read from the releases list, the archive's sha256 checked against the `SHA256SUMS` published beside it before anything is written, and the single `sangkar.exe` unpacked into `%LOCALAPPDATA%\Programs\sangkar\bin`. `-Version`, `-BinDir`, `-NoService`, `-DryRun`, `-Uninstall` and `-Help` mirror `install.sh`'s flags, and a non-Windows host or a non-AMD64 architecture is refused in one line.
- **The daemon as a logon task.** With no `-NoService`, the installer stops a running daemon — Windows locks the executable — then registers the `Sangkar` Task Scheduler entry (`schtasks /Create /TN Sangkar /SC ONLOGON /TR "<dest>" daemon run /F`, then `/Run`) and adds the bin directory to the user `PATH`. `schtasks /Query /TN Sangkar` and `sangkar daemon status` answer whether it is there; `-Uninstall` removes only the task the installer recorded.
- **One checksum file for two platforms.** `SHA256SUMS` carries one line per archive, the Linux `.tar.gz` and the Windows `.zip`, and each installer compares its download against its own line by exact file name.
- **Publish limit on Windows.** Windows will not replace `graph.db` while a reader holds it, so a publish retries the rename for a 5 000 ms budget in 200 ms steps and then fails loudly, naming the file that is still held; the previous generation keeps serving, and the sealed stage publishes once the holder is gone. Linux spends one attempt, as before.
- **Project graph.** The toolbar fits into two compact rows, with the legend over the canvas. Node size follows the number of edges in the active filter and scales with zoom. Layout accounts for the different node sizes to reduce overlap.
- **Linked worktrees.** CLI and MCP accept the path of a linked worktree of a registered repository and read that checkout’s own index, without registering it or starting a watcher.

## [0.11.0-beta.1] — 2026-12-07

- **Architecture health in the seven tools.** Every publish now measures each symbol's afferent and efferent coupling and the component it sits in, and the signal travels inside answers the tools already give: `summary` ends every scope with `health: { cycles, orphans }`, and `detail: "health"` lists the circular dependency chains with their member symbols and the orphan candidates; `search --detail ranking` adds `instability` and the hub, cycle and orphan `flags`; `trace` marks the neighbour whose edge closes a loop; `impact` weighs cycle participation and the widest dependant's instability into `risk`. No eighth tool, and tool names, arguments and the compact `search` answer are unchanged.
- **Dashboard: blast radius and a health drawer.** Clicking a node gives its blast radius — the reverse closure no tool answers, because `expand` caps depth at 4 — beside the inspector's metrics, and the drawer lists cycles, orphans and coupling hubs under three tabs, each row selecting what it names.
- **Dashboard: filters, navigation and camera.** Edge types filter the graph and the layout re-flows around what remains; disconnected components pack into columns; hovered labels stay readable; node circles scale with degree; the wheel zooms around the pointer; and the camera glides to a selection instead of cutting. The Explorer lists files and their symbols, the selected node's one-hop relationships sit on the right, and selecting a symbol in either focuses its node without refetching the projection.
- **Dashboard: password for a tunnel.** With `SANGKAR_PASSWORD` set, the listener accepts whatever hostname a tunnel forwards and requires a signed session token on every API call; static assets and `/healthz` stay open so the login page loads. Tokens last seven days and cannot be revoked one at a time — changing the password signs every session out. Unset keeps the exact-`Host` loopback listener unchanged, and TLS still terminates at the tunnel.
- **Dashboard identity.** The Sangkar mark heads the header and stands as the favicon, and the README shows both pages.
- **Upgrade step:** the schema moves to v5, adding coupling and cycle columns to `node_metrics`. The next index run applies the migration — the daemon's watcher does, and `sangkar index` does by hand — and until it runs, `summary` and `search` answer `internal` because the columns are missing. The counts come from a publish, so run `sangkar index --mode full --force` once after upgrading: a migrated database that has not re-indexed reports `cycles: 0`.

## [0.10.0-beta.1] — 2026-12-03

- Browse registered repositories in the daemon’s loopback dashboard. Explore files and symbols, navigate the project graph by mouse or keyboard, and inspect calls, containment, inheritance, and imports.
- Run tools from the dashboard, confirm reindexing, and switch an answer’s payload between JSON and TOON without running the tool again.
- **Breaking:** `sangkar telemetry` and its standalone HTML report are gone. Open the Telemetry page at the URL shown by `sangkar daemon status --json` to view executions and per-tool outcomes and latency. Older telemetry logs remain readable. See the [dashboard guide](docs/my-product/WEBUI.md).
- **Graph storage:** The index now stores a spatial layout for the dashboard. If the whole-project graph is empty after upgrading, run `sangkar index --mode full --force` in the repository to rebuild it.

## [0.9.0-beta.1] — 2026-12-01

- Telemetry now summarizes executions by tool: call counts, outcomes, and median and maximum latency.
- New records include numeric exit codes and fixed, privacy-safe exit messages. Older logs remain readable.
- HTML reports hide legacy metric panels when no matching records exist, instead of showing unmeasured zeros.

## [0.8.0-beta.1] — 2026-12-01

**Breaking CLI/MCP response changes.** Applies to both JSON and TOON. Tool names and the graph database schema are unchanged.

- **Envelope:** Removed `read_status.decisive` and `next_tools`. Use `read_status.stale` for freshness and `coverage.complete`, `coverage.unresolved_edges`, `totals.total_relation`, and `truncated` for completeness. Use the embedded instructions for tool routing.
- **Status:** Replaced `payload.unresolved.total` with `coverage.unresolved_edges`. `payload.project.db_path` moved to `payload.graph.db_path` under `detail: "diagnostics"`, which also includes database size, config source, path hashes, language details, unresolved buckets, and healthy daemon diagnostics. Without an index, `status --json` now returns `bootstrapping` and exits `1`; plain `status` still prints a message and exits `0`.
- **Search:** Default results omit raw `score` and `degree`. Request `detail: "ranking"` to include them. Ordering is unchanged.
- **Summary and impact:** Use `coverage.unresolved_edges` and `totals.unresolved_material` instead of duplicate payload counts. Area summaries replace `payload.dependents_total` with `payload.incoming_edges_total`, the sum of incoming edges, not a count of unique callers. Impact omits `drivers` when empty or low risk.
- **Trace and expand:** Trace uses canonical `node`, `totals`, and `coverage` fields; ambiguity counts reflect candidates shown after truncation. Expand omits `why` when it adds no information; a source drift response returns `content: null` and explains the reason in `read_status.stale_reason`.
- **Index:** `coverage` is always `null`; call `status` for graph coverage. Counts moved to `payload.files`: unknown counts are `null`, unmeasured `skipped` is absent, and a confirmed no-op reports `parsed: 0` and `failed: 0`. `sangkar index --json` prints the run envelope.
- **Correctness:** Stale results report `totals.total_relation: "gte"`, never an exact count.

See the [client migration guide](docs/my-product/TOOLS-SPEC.md#0-consumer-migration-compact-output-cutover) for field mappings. To roll back, reinstall `0.7.0-beta.4` using `sh install.sh --version 0.7.0-beta.4`. No database migration is needed.

[0.15.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.15.0-beta.1
[0.14.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.14.0-beta.1
[0.13.0-beta.3]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.13.0-beta.3
[0.13.0-beta.2]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.13.0-beta.2
[0.13.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.13.0-beta.1
[0.12.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.12.0-beta.1
[0.11.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.11.0-beta.1
[0.10.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.10.0-beta.1
[0.9.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.9.0-beta.1
[0.8.0-beta.1]: https://github.com/Alfar-Lab/sangkar-mcp/releases/tag/v0.8.0-beta.1

# Tool specification

> **Source:** [tirth8205/code-review-graph](https://github.com/tirth8205/code-review-graph) — CRG 2.4.0, observed at commit `bbdda4b9e4b4` (branch `staging`), Python.
> [DeusData/codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) — CBM `dev`, C/Go (164 grammars).

Companion to `DESIGN.md`. Seven tools on one surface.

**On the examples:** these tools do not exist yet, so the payloads below are **constructed to spec**, not
captured. Where possible the values are lifted from the real capture in `TOOL-OUTPUTS.md` (the
`GraphStore.resolve_bare_call_targets` trace, the 530-file corpus, the 321 unresolved call sites) so the
shapes and magnitudes are plausible rather than invented from nothing. Two rules for reading them:

- every field shown is required by the envelope unless marked "when truncated" / "when ambiguous";
- no field is ever omitted silently except the wire omissions of §1.1 — an absent `coverage.not_indexed` means an empty list, never unknown;
- the JSON in §1.1, §2–§7 and §8 shows the post-cutover wire shape: no `read_status.decisive`, no top-level `next_tools`, `index` `coverage` is `null`, and null `truncation_reason`/`next`/`payload` and empty `coverage.not_indexed` are omitted. Those aliases are historical and are not emitted in `0.8.0-beta.1` (§0.2).

---

## 0. Consumer migration: compact output cutover

This section is the migration path from `0.7.0-beta.4` to the compact output contract in
`0.8.0-beta.1`. See the [changelog](../../CHANGELOG.md) for release notes.

### 0.1 Phase_0 contract (target behaviour)

| Behaviour | Contract |
|---|---|
| Stale answers | `read_status.stale: true` implies `totals.total_relation: "gte"`. The root (`route()` in `rust/crates/sangkar-cli/src/route.rs`) also downgrades to `gte` when `coverage.complete` is false, `coverage.unresolved_edges` is non-zero, or `truncated` is true. A relation is never upgraded. |
| Cold `status`, human output | Unchanged: no index yet prints the bare line `no index at <dataDir>/graph.db yet` and exits `0`. |
| Cold `status --json` | Returns the `bootstrapping` envelope and exits `1`. Only `--json` changes this exit code. |
| Graphless MCP `index` | The MCP `index` tool may run without a graph only when the graph is absent (`bootstrapping`). It never bypasses an unreadable or wrong-tree database: that is reported through `status`. A valid warm graph (including a stale one) keeps the existing `index` tool behaviour. |

### 0.2 Historical aliases (emitted until cutover, then removed)

| Field | Status | Replacement |
|---|---|---|
| `read_status.decisive` | historical alias; written by the root until cutover, then removed | Freshness: `read_status.stale`. Completeness: `coverage.complete`, `coverage.unresolved_edges`, `totals.total_relation`, `truncated`. |
| `next_tools` (static list per tool) | historical alias; emitted until cutover, then removed | Static routing moves into the embedded instructions. No response key replaces it. Result-specific next actions stay in the response: `next`, `suggested_next`, `next_call`. |

Old meaning of `decisive`: `false` exactly when `stale` is `true`. Its replacement carries the same
information with no second authority, so consumers must not read `decisive` as completeness.

### 0.3 Payload field mappings and diagnostics

| Previous field | `0.8.0-beta.1` contract |
|---|---|
| `status` `project.db_path` | removed from the default payload; `graph.db_path` is opt-in through `detail` |
| `status` `graph.size_bytes`, `config.source`, path SHA-256, language test census, unresolved bucket breakdown | moved to `detail diagnostics` |
| `status` `payload.unresolved.total` | replaced by `coverage.unresolved_edges` |
| `status` `health` | present by default when stale, busy, or `consecutive_failures > 0`; otherwise moved to `diagnostics`. Individual health fields are not necessarily stripped. |
| `summary` / `impact` unresolved totals and material aliases | canonical `coverage.unresolved_edges` and `totals.unresolved_material`; useful buckets retained. `unresolved_material` is a `totals` key, not a standalone field. |
| `summary` `dependents_total` | `payload.incoming_edges_total` on `scope: "area"` only (absent in other scopes): the same in-degree sum, not a count of unique callers; gaps are `null`, not `0` |
| `search` raw BM25 and degree | ranking `detail` only; result order unchanged |
| `trace` identity node and candidate counters | identity node kept; counters are `totals` (`candidates_total`, `candidates_shown`); not-indexed evidence goes to `coverage`; unresolved rows use the existing filter; material evidence retained |
| `impact` `drivers` with low or empty level | omitted; medium and high retained as the compact object of §6 |
| `expand` direct `why` | mode-local; omitted unless it carries value; drift never emits content |
| `index` payload file counts | `payload.files`: `scanned`, `parsed`, `failed` are numbers when measured and `null` when unknown. `skipped` is not measured today and is absent until it is. A confirmed no-op reports `parsed: 0`, `failed: 0` because no parse ran. |
| `index` top-level `coverage` | `null` after cutover: `index` makes no coverage claim; use `status` for coverage |

For every count above, a measured `0` and an unknown `null` are different answers. Do not read a missing or `null` count as `0`. Executable meaning after cutover:

| Wire value | Consumer does |
|---|---|
| a number, `0` included | act on it; `0` is a measured zero |
| `null` count, or absent key (`payload.files.skipped`) | unknown: do not sum, compare or treat as `0`; ask `status` if the number matters |
| `coverage: null` on `index` | no coverage claim from this run; call `status` |
| `totals.<list>_total: null` | the list does not apply to this scope; not a zero-result answer |

#### `index --json` outcomes

`sangkar index --json` is accepted to print one envelope line on stdout:

- published: `payload.outcome: "published"`; `payload.files` numbers as measured; `mode`, `duration_ms` and `previous_generation` included as available.
- nothing to do: `payload.outcome: "nothing_to_do"`; the live generation stays in `read_status`; `payload.files.scanned` is measured, `parsed` and `failed` are `0` because no parse ran.
- another indexer holds the lock: exit `75`; `error.code: "index_locked"`, `error.retryable: true`, and `error.retry_after_ms` when the worker reported it. Wait that many milliseconds, then retry the same call.
- other failures: `error.code: "internal"`, no `payload` key (absent when null on the wire), no `error.retryable` key. `error.message` depends on the cause:
  - worker exits with a code other than `0`, `2` or `75`: `the index worker failed (exit <code>): <worker's last error line>`; exit is that raw code.
  - worker killed by a signal: `the index worker failed (<signal>): <worker's last error line>`; exit `1`.
  - worker killed by this tool after its deadline: `the index worker did not finish and was killed after <time>: <worker's last error line>`; exit `1`.
  - worker cannot be started: `could not start the index worker <command>: <OS error>`; exit `1`. Hint names `worker_cmd` (`SANGKAR_WORKER_CMD`, or this executable).
  - no worker command configured: `no worker command is configured`; exit `1`.
  - worker exits `0` without a `worker.published` report: `the index worker exited 0 without publishing a report`; exit is the raw `0`, with `status: error`.
  - waiting on or reaping the worker fails: `cannot wait for the index worker: <error>` or `cannot reap the index worker: <error>`; exit `1`.
  Every failure hint is `run \`sangkar index\` and read its stderr for the full run`, except the spawn and no-command hints above.

Raw worker exit codes are preserved, including any arbitrary nonzero code the worker returns. A spawn failure or signal termination exits `1`. Pre-dispatch refusals (usage errors, the tree confirmation from `INDEXING-PIPELINE.md` §1.1) happen before the worker starts, exit `2` on stderr, and are outside the JSON guarantee.

### 0.4 Cutover and rollback

- **Cutover:** `0.8.0-beta.1` removes the common envelope aliases in §0.2 and changes the payload fields
  in §0.3 and §0.5 on both CLI and MCP. Removed fields are not emitted alongside their replacements.
- **Rollback:** run the installer with `--version 0.7.0-beta.4` for the previous wire contract. The graph
  schema is unchanged; no migration is needed.

### 0.5 Compact read-tool contract (six read tools)

Client-facing field list for `status`, `trace`, `summary`, `search`, `impact` and `expand`. Opt-ins are per
tool; no new global parameter is added. Graph scopes, `total_relation` rules, `eq`/`gte` downgrades,
ranking and risk scoring are unchanged.

| Tool | Default payload | Opt-in trigger | Notes |
|---|---|---|---|
| `status` | `project.name`, `project.root`, `project.branch`, `project.remote`, `project.commit`; `graph.nodes`, `graph.edges`; `unresolved.material` (count is `coverage.unresolved_edges`); `paths`; `health` when stale, busy, or `consecutive_failures > 0` | `detail: "diagnostics"` | `project.db_path` is removed from every default payload. Under `diagnostics`: `graph.db_path`, `graph.size_bytes`, `config.source` (`project`\|`global`), path `sha256`, `languages`, language test census, unresolved `buckets`. |
| `trace` | `resolution`, `node`, `in`, `out`, `unresolved_census` (`total`, `material`, all six `buckets`); `totals` `callers_total`, `callees_total`; `candidates_total`, `candidates_shown` only when `status` is `ambiguous`; `payload.unresolved` rows (material rows by default, scoped to the node's span); `cycle: true` on the one item whose edge closes a loop (§3) | `unresolved` filter lists only that bucket's rows | Canonical `node`, `totals` and `coverage` keys. Each unresolved row carries `bucket`. Item rows are `{id, qn, kind, line, hop}` without `file`. The filter and node span narrow the listed rows only, never `unresolved_census` or `coverage`. `cycle` is an edge fact, present only when true. |
| `summary` | `payload.incoming_edges_total` on `scope: "area"` (renamed from `dependents_total`); `risk.score`, `risk.band`, `risk.drivers`; `test_gaps`; `totals.unresolved_material`; `payload.unresolved.buckets` when unresolved findings exist; `payload.health: { cycles, orphans }`, last (§4) | `detail: "health"` widens `payload.health` to the cycle components and orphan candidates and adds `totals.cycles_total` and `totals.orphans_total` | `incoming_edges_total` (area only) is the in-degree sum, not a unique-caller count. A gap value is `null`, never `0`, when the scope is empty. Human label: "incoming edges". `payload.unresolved` carries no `total` or `material`; the count is `coverage.unresolved_edges`. `payload.health` is the graph's, not the scope's, and it is last on all three scopes. `read_status` uses the same freshness check as `status`; `scope: "repo"` coverage is repository-wide. |
| `search` | `mode`, `results[]` with `id`, `qn`, `kind`, `file`, `lines`, `signature` (when the grammar gave one); order as ranked | `detail: "ranking"` (absent = `compact`) | Default omits raw BM25 `score`, `degree`, `instability` and `flags`; `ranking` adds all four per result. Result order and tie-breaks are identical in both. A Python file's `module`/`file` twins collapse to one `file` row (module kind kept). An empty result over the whole graph (no `path`) is not absence: `total_relation` stays `gte` unless the §6 `eq` rule holds. |
| `impact` | `changed`, `impacted` (grouped by directory then file basename; row defaults omitted, no `id`), `risk.score`, `risk.band`, `risk.drivers` (compact object) and `payload.unresolved.buckets` when unresolved findings exist; `unmatched_files` only when non-empty | none; `drivers` omitted when `band` is `low`; `unmatched_files` omitted when empty; zero unresolved buckets omitted | `totals.unresolved_material` kept; `payload.unresolved` carries no `total` or `material`. `risk.score` is the six terms times the cycle and hub factors of §6; no impacted row gains a key for them. On the CLI/MCP wire only, `summary`, `read_status` and `coverage` fold into `meta` after `status` (§1.1); the webui typed API keeps them and uses the same freshness check as `status`. |
| `expand` | `target`, `what`, `payload`; `window`, `source_drift` for `source` | `why` only when it carries value: a clamp, an inference, an ambiguity or a `not_found` fallback; an explicit successful `what` omits it | `source_drift: true` sets `content: null`; its reason is `read_status.stale_reason`, not `why`. `source_drift` is always present on `source` answers. Outline members carry `name`; `{name, path}` resolves back. |

**Cursor identity (`search`, `trace`, `summary`, `impact`, `expand`; `status` has no cursor).** A cursor binds the generation, the tool
name and a 16-hex arguments digest: the first 16 lowercase hex characters of SHA-256 over the
canonical arguments, the same shape for every tool. The bound repository's 16-hex path digest — the
first 16 lowercase hex characters of SHA-256 over the repository path (`""` when unbound) — is bound
too, so a token minted for one tree is refused under another. The token is a compact binary payload,
not JSON: `base64url(payload) "." base64url(HMAC-SHA256(key, payload)[0..12])`. The payload is a
header byte (version 2, tool id, repo-present bit, packed-generation bit), the generation (three raw
bytes for `g-<6 hex>`, otherwise a length-prefixed string), the args digest slot (eight bytes), the
optional eight-byte repo slot and a canonical unsigned LEB128 position. A typical signed token is
~35 characters unbound and ~45 with a repository bound; the 96-bit tag truncation is intentional.
Version-1 JSON tokens are refused as `cursor_invalid` (no dual reader). A page position counts only the list being paged:
rows cut from sibling payload lists or from `coverage.not_indexed` do not advance it. For `impact`, the paged list is the
flat-ranked impacted rows; the position advances by every row shown across the grouped file arrays after empty arrays and
directories are pruned, never by sibling-list or coverage cuts. `summary`
`scope: "repo"` has no paged list, so a truncated repo answer carries `truncated: true` and
`truncation_reason: "budget"` with no `next`. A non-default
`detail` (`ranking` on `search`, `health` on `summary`) is part of the hashed arguments and mints a
new cursor identity: a cursor from one detail level is refused with `cursor_mismatch` under the other
(the args digest differs; `cursor_expired` is only for a generation change). The hint is `re-run the
original call with the same tool and arguments`, as verified in
`rust/crates/sangkar-tools/tests/search.rs` and `rust/crates/sangkar-core/tests/cursor_interop.rs`.
`status` has no cursor, so `diagnostics` needs no cursor rule.

**Empty unscoped results.** An empty result over the whole graph is `total_relation: "gte"` with
`coverage.complete: false` unless every condition in §6 of `DESIGN.md` holds. Absence is claimed only by the
`eq` rule, never by an empty list.

Neither the legacy envelope aliases in §0.2 nor the retired per-tool fields in §0.3 are emitted
alongside their replacements.

---

## 1. Conventions that apply to all seven tools

| Convention | Rule | Why |
|---|---|---|
| Naming | bare verbs, no `_tool` suffix | 174 invalid-name attempts / 166 errors in the measured runs, largely suffix and CLI-name confusion |
| Required args | **at most one** per tool | CRG's 2-arg `query_graph` carried an 11.2 % error rate; argument *count* is a bigger error source than argument *type* |
| Repo identity | **no `project` argument anywhere**; the only repository argument is `repo` (§1.3), which *selects* among trees the operator already registered | CBM spent 12.4 % of its calls on `list_projects` re-discovering a path slug |
| Output | always the same envelope, and the same field names; **encoded as TOON by default on both surfaces**, one line of JSON under `--json` (CLI) or `sangkar mcp --json` (protocol) | the agent parses it; rendering is the client's job — and a TOON tabular row (`key[N]{f1,f2}:`) is still structure the agent parses, not a table rendered for a human |
| Detail on demand | `cursor` on list tools, `expand(target)` for one item | replaces `detail_level`, `max_*`, `include_source`, `include_neighbors` — the flag explosion both parents grew |
| Budget | every tool takes `budget` (tokens), always optional, always small by default | CRG's hand-tuned per-tool ceilings were breached 3× on a 530-file repo |
| Ambiguity | never guess; return candidates | a confident answer about the wrong node is worse than "ambiguous" |
| Absence | never a bare `0`; always `total_relation` + `coverage` | the whole design exists to make "nothing calls X" trustworthy |

### 1.1 The envelope (exact fields)

```json
{
  "status": "ok",
  "summary": "one line, human-readable, says 'showing N of M' when truncated",
  "read_status": {
    "generation": "g-7f3a91",
    "indexed_at": "2026-11-17T13:50:15Z",
    "stale": true,
    "stale_reason": "3 files changed since index",
    "stale_checked_at": "2026-11-17T14:02:00Z"
  },
  "coverage": {
    "complete": false,
    "indexed": 530,
    "skipped": 1,
    "failed": 3,
    "unresolved_edges": 321,
    "not_indexed": [{"path": "docs/legacy.xslt", "reason": "grammar_unavailable"}],
    "tests": { "nodes": 842, "languages": [{"language": "python", "nodes": 812}, {"language": "typescript", "nodes": 30}] }
  },
  "totals": { "callers_total": 2, "not_indexed_total": 12, "total_relation": "gte" },
  "truncated": false,
  "payload": { }
}
```

`status` ∈ `ok | ambiguous | not_found | error | bootstrapping`. `index` is the one exception: its `coverage` is `null` after cutover (§8).

**Wire projection.** On the CLI/MCP wire, `truncation_reason`, `next` and `payload` are absent when
their typed value is `null`, and `coverage.not_indexed` is absent when it is empty. Only those keys
are dropped: `coverage: null` on `index` stays, and an `error` envelope keeps `error`. The webui API
keeps the typed shape, with those keys present as `null`/`[]`.

**`impact` wire exception.** For `impact` only, CLI JSON/TOON and MCP text replace `summary`,
`read_status` and `coverage` with one `meta` object placed directly after `status`. `meta` carries
`generation` (string), `stale` (bool), `stale_reason` (string, only when present), `complete` (bool),
and the numbers `indexed`, `skipped`, `failed` and `unresolved_edges`; `indexed_at`,
`stale_checked_at`, `coverage.tests` and `coverage.not_indexed` are dropped. The rest of the envelope
keeps its order: `status`, `meta`, `totals`, `truncated`, `truncation_reason?`, `next?`, `payload?`,
`error?`. The typed `Envelope` — and the webui typed API — still carry `summary`, `read_status` and
`coverage`, and budget/floor measurement runs on that typed envelope (conservative against the wire).

The block above is the *shape*, written as JSON because that is what a reader can check field by
field. What is delivered is TOON — the same keys, the same values, the same nesting, spelled in fewer
tokens (`encode`/`decode` in `@toon-format/toon` round-trip it losslessly) — unless the caller asked
for JSON with `--json`, or with `sangkar mcp --json` on the protocol surface. Neither rendering
alters a field name or a value: a TOON `not_indexed[N]{path,reason}:` block (the header carries
`count` for grouped rows) is a header plus N rows, not a table rendered for a human.

**`totals`.** Every list a payload carries gets one `<list>_total` key, and a total is
`number | null`:

| Value | Means |
|---|---|
| a number | the list applies to this scope, and this many items matched |
| `null` | the list does not apply to this scope — an empty change set has no test gaps to count, which is a different answer from "zero gaps" |

A `<list>_total` never changes when `emit()` cuts rows; it counts matches, not payload length.
Two further keys are optional: `unresolved_material` (the part of the unresolved census that
could still be user-defined code — §2) and `candidates_shown` (the candidate array length
after budget trimming, beside `candidates_total`, the full tie size — §3, §7). `emit()` remains
the single truncation point and downgrades `total_relation` from `eq` to `gte` when it cuts.

**`read_status.decisive` (historical alias, §0.2; removed at cutover).** Until then it is `false` exactly when `stale` is `true`, filled by the composition root,
never by a handler; a stale answer is self-describing, not silently wrong. A handler knows its own
verdict and not the freshness it answered under, so the one place that sees both — `route()` in
`src/index.ts` — writes this field, and it writes it after the `root_mismatch` downgrade, which is
the last word on staleness: `stale: true` with `decisive: true` is unreachable. An answer that
skipped a handler entirely (`bootstrapping`, `error`) is `decisive: false` by construction, because
nothing that bypassed the tool can be the answer that ends a search.

**`coverage.not_indexed` grouping.** Rows group by `(directory, reason)`: `directory` is the first
path segment below the matching scope prefix (the requested `paths` entry, or the repository root
when unscoped). A key with at least `NOT_INDEXED_GROUP_MIN = 3` rows collapses to one grouped row
`{ "path": "<dir>/", "reason": "<reason>", "count": <n> }`; a key below the threshold, and a row
directly in the scope prefix with no further `/`, stays a file row
`{ "path": "<file>", "reason": "<reason>" }` with `count` omitted because it is 1. A scope path
naming a file is never grouped. Rows are ordered by path, then reason. `summary` publishes no
payload skip list: `coverage.not_indexed`, `coverage.skipped` and `totals.not_indexed_total` are
the only skip reporting it carries.

**`coverage.skipped`, `coverage.tests`, `totals.not_indexed_total`.** Two counts and one census,
each answering a different question:

| key | type | what it is |
|---|---|---|
| `coverage.skipped` | integer | `Σ count` over the `not_indexed` rows in the scope this answer assembled — 1 per file row and the group size for a grouped row, so `coverage.skipped` equals the sum of `count` and is not `coverage.not_indexed.length` when grouping is active. `status`, `summary`, `impact`, `trace` and `expand` assemble coverage from the graph; what the *repository* never read is `totals.not_indexed_total`'s job. `index` makes no coverage claim: its top-level `coverage` is `null` after cutover (§8), and its run counts live in `payload.files` (§0.3) |
| `coverage.tests` | object | `{ nodes, languages: [{ language, nodes }] }` — the test corpus this graph indexed. `nodes: 0` means no test symbols were indexed, a different fact from "nothing covers this change"; `status` and `summary` always carry it, and the other tools do not pay for the query |
| `totals.not_indexed_total` | integer | the repo-wide count of paths the index never read, read from the graph rather than from this answer's list; `status`, `summary` and `expand` report the same number for one generation, so a narrow scope cannot understate what the repository never read |

`emit()` is the one thing that can leave the printed list shorter than the count beside it. Budget is
measured on the typed envelope (before the wire projection drops null or empty keys), so the wire
serialisation is never larger than the budget. When over budget, `emit()` trims in this order:
(1) unpinned `coverage.not_indexed` rows; (2) payload list slots, largest first, each down to one
row; (3) the remaining payload slots' last rows in ranked order; (4) pinned `coverage.not_indexed`
rows. An entry for a path the payload itself names is pinned to the last pass, so the reason for a
path in the answer survives the cut unless nothing else can pay for it. A cut sets `truncated: true`
and — for a scope with a paged list — mints a `next` cursor, keeps `coverage.skipped` at its exact
`Σ count` over the assembled rows (larger than the printed list when rows were trimmed), and
downgrades `total_relation` from `eq` to `gte`. `summary` `scope: "repo"` has no paged list, so a
cut there reports `truncated: true` / `truncation_reason: "budget"` and mints no `next`.

### 1.2 Why every tool carries these six things

| Field | Why it must be in *every* response |
|---|---|
| `read_status.generation` / `stale` | an answer from a stale graph is a wrong answer delivered confidently. The agent must be able to see that the *freshness claim itself* has a timestamp. |
| `coverage.complete` / `unresolved_edges` | this is what converts "0 callers" into either a fact or a caveat. Without it the agent will assert absences the index cannot support. |
| `totals.total_relation` | `eq` vs `gte` is the single cheapest honest signal in the whole protocol. It costs ~20 bytes and prevents the worst class of error. |
| `truncated` + `next` | truncation without a continuation is data loss the agent cannot detect. |
| `next_tools` | historical alias (§0.2), removed at cutover. Routing moves to the embedded instructions; result-specific `suggested_next` and `next_call` stay. Measured: CRG got 43 % of its calls from prompts that hard-coded this chaining. |
| `summary` | the one field a model can quote directly into its answer without re-serialising anything. |

On `impact`'s wire surfaces these six blocks fold into `status`, `meta` and `totals` (§1.1, §6):
`meta` carries generation/stale and complete/unresolved_edges, `totals` carries the relation, and the
human summary is omitted. The facts are the same; only the wire key count is smaller.

**Historical rationale (pre-cutover, not the post-cutover contract). Decision: `read_status` keeps its field set.** Issue #9's item 2 proposed a compact form for the
common fresh answer, and this is the recorded answer: no. A fresh graph fills the first three members
(`generation`, `indexed_at`, `stale`) and the rest by whichever layer knows them — `stale_reason` only
when `stale` is true, `stale_checked_at` by the handler that ran the check, `decisive` by the
composition root (§1.1) — so the whole set costs a measured few dozen tokens per answer, and
`next_tools` on the same answer is worth more than a compact form would save. `read_status` is a public
contract rather than an internal detail: `DESIGN.md` §5 fixes its members, and a second shape would
have to say twice which of `stale` and `decisive` is authoritative. After cutover `read_status` is `{generation, indexed_at, stale, stale_reason?, stale_checked_at?}`: `decisive` is removed with `next_tools` (§0.2).

### 1.3 The `repo` argument (all seven tools)

Every tool takes one optional argument naming the repository to answer from: type `string`, optional,
**no default**, "a registered repository's path or basename". The published property schema is
`{"type": "string"}` plus its description and — deliberately — no `default`, which the manifest
carries verbatim:

> Registered repository to answer from — its path or basename. Omit it to use the working
> directory's repository, or the only registered one.

The registry is `<home>/sangkar.json`, the list `sangkar repo add|remove|list` maintains; every entry
is stored canonicalised, so `~` is expanded, a relative spelling is resolved and symlinks are
followed before any comparison.

**Resolution order** — `select_repo` in `rust/crates/sangkar-core/src/registry.rs`:

1. **A supplied `repo` is honoured first, resolved by its form.** An exact canonical registry match
   wins. A *bare name* (no slash, not `.` or `..`) that is not an exact match is matched against
   registry basenames; a name that matches no entry is `not_found`, and a basename two entries share
   is `ambiguous`, with the tie in the message and the registry in the hint. An *explicit path*
   (absolute, containing a slash, or `.` / `..`) never falls back to a basename match. If it is not
   registered, it can still resolve to a Git **linked worktree** whose Git metadata points back to
   the requested checkout and whose common Git directory matches a registered checkout. Sangkar
   uses only that worktree’s graph and returns `bootstrapping` if it is absent. This does not register
   the worktree or start a watcher. Any other unregistered path is `not_found`. An explicit request
   never falls back to `--repo-root`. The published schema is unchanged; on the CLI the selector is
   `--repo <path|name>`.
2. **Otherwise an explicit `--repo-root` supplies the default tree**, honoured without consulting
   the registry — which keeps the ad-hoc invocation on an unregistered tree working.
3. **Otherwise the working directory.** The registry entry whose canonical root equals the
   canonicalised cwd answers; failing that, the single registered repo answers a process started
   anywhere; failing that the call is refused — `not_found` when nothing is registered,
   `ambiguous` when several are and none matches the cwd — each with the registry as its hint.

Both refusals reuse codes that already existed. `not_found` and `ambiguous` are members of the closed
union in `src/shared/errors.ts`, and **no new error code was introduced** for any of this: a refusal
is an `error` envelope whose `error.code` is one of those two on the MCP surface, and the usage exit
`2` with the message and the registry on stderr on the CLI. **No payload key changed either.**
`repo` chooses which graph answers and is consumed by the composition root before the handler is
reached, so it appears in no payload, no `totals` key and no envelope: every payload table below
(§2–§8) is unchanged, and the only number that moves is the argument count (§10).

### 1.4 The read side: a read never indexes

The six read tools (`status`, `trace`, `summary`, `search`, `impact`, `expand`) only read a published
graph. On either surface, none of them starts a watcher, runs a worker, creates a database or writes
the registry; `index` is the only tool that writes, and only because the caller asked.

- **Cold reads are unchanged.** A checkout with no graph answers the cold `bootstrapping` envelope:
  plain `status` prints the bare line and exits `0`, `status --json` exits `1` (§0.1). No read turns
  that into an index run.
- **One graph per answer.** An explicit `repo` or `--repo-root` is answered only from that checkout's
  own graph, with no fallback to another checkout in the same Git family. A graph recorded for a
  different checkout that still exists is refused with `wrong_project_db`, and the stderr message
  names the recorded owner.
- **A moved root is disclosed, not refused.** When the recorded root no longer exists, the graph is
  served with `read_status.stale_reason: "root_mismatch"` and, through the §0.1 downgrade,
  `totals.total_relation: "gte"`: lower-bound numbers, not exact ones.
- **Freshness an agent checks.** After any run: `payload.project.root` is the intended checkout,
  `read_status.stale` is `false` with no `stale_reason`, and `coverage.complete` is `true` for an
  exact claim.

Building without being asked is the daemon's job alone. `sangkar daemon run` watches registered checkouts and, in memory
only, the verified linked worktrees it derives from a watched checkout, each with its own
`<checkout>/.sangkar`; a derived checkout is never added to `sangkar.json` and never persisted in
daemon state. A verified linked checkout, registered or derived, is opened with a bootstrap flag, so
a missing graph — or a private same-family copy to repair — gets one first run with no edit, while a
foreign, unknown or unsafe graph is refused with one deduplicated stderr note, no spawn, and a later
re-probe. An agent that expects that first pass should retry `status` on the explicit checkout rather
than call `index`, which duplicates the run or meets the daemon's writer lock. With no daemon
running, `sangkar index --repo-root <path> --no-register` remains the fallback. No tool, payload
field, registry entry or config key is added by any of this.

---

## 2. `status`

**Description (verbatim, as the model sees it):**

> Report whether the graph is current and what it covers. Call this before telling the user that
> something does not exist, and whenever a previous answer looked incomplete. Returns the index
> generation, how stale the working tree is, per-path coverage, and the language census. Cheap — call it
> freely.

### Parameters

| name | type | required | default | why |
|---|---|---|---|---|
| `paths` | array\<string> | optional | `[]` = repo root | The trust question is usually *specific*: "is `src/auth/` indexed, and did it parse cleanly?" A repo-level-only answer forces a second call. This param is what replaces CBM's `check_index_coverage`, the #3 tool at 22 calls. |
| `budget` | integer | optional | `800` | Coverage of 40 paths must not blow up. 800 is the CRG `get_minimal_context` budget, the one tool in the measured set that stayed reliably small. |
| `repo` | string | optional | — | Which registered tree to report on; §1.3 orders the fallbacks when it is omitted. |
| `detail` | enum `diagnostics` | optional | absent | Adds the §0.5 diagnostic fields (`graph.db_path`, `graph.size_bytes`, `config.source`, path `sha256`, `languages`, test census, unresolved `buckets`). Absent = default payload. |

No `project`, no `verbose`. `detail: "diagnostics"` is the only status opt-in and adds fields without changing the default. CBM's `verbose` + `diagnostics=none|summary|full` triple is
three ways to ask for the same report at three sizes; `budget` and `paths` cover it with fewer axes.

### `project`, `config` and the unresolved census

`payload.project` carries `branch` and `remote` beside `name`, `root` and `commit`; `graph.db_path` is `diagnostics`-only. Both
are `null` when the publish could not record them — a graph written before these keys existed, or a
working tree where git could not answer — and `null` is disclosed rather than guessed: `status`
still answers.

Under `detail: "diagnostics"`, `payload.config.source` is `"project"` when the tree's own `<dataDir>/config.json` was read, and
`"global"` when it was absent or unusable and the machine file supplied the three repository
settings. The fallback is normal and silent — a tree that was indexed but never configured has no
file — so this one field is where it becomes visible instead of a warning on every process start. A
file that is present and unparseable is a different case: it falls back the same way and *also*
writes one `repo config invalid, using the global config` line to stderr.

By default `payload.unresolved` carries only `material`; `buckets` is added under `diagnostics`. Both explain the flat `coverage.unresolved_edges` count instead of restating it:

| key | type | what it is |
|---|---|---|
| `material` | integer | the part of `total` that could still be user-defined code — the only part an absence claim has to answer for |
| `buckets` | object | `diagnostics` only. The closed six-bucket taxonomy the `trace` filter names (§3), every bucket present in its declared order, zeros included; `sum(buckets)` equals `coverage.unresolved_edges` |

`builtin_stdlib` covers Python stdlib receivers as well as JavaScript/TypeScript built-ins: in a `.py` or `.pyi` file, a call whose receiver root (the text before the first `.`) is in CPython 3.12's `sys.stdlib_module_names` (`re.compile`, `json.loads`, `os.path.join`) is classified `builtin_stdlib`, not `receiver_type_unknown`. The same receiver in a JS/TS file keeps the existing JS/TS classification.

The census is **repository-wide at every scope**: `coverage.unresolved_edges` in this tool is the
repo-wide count, so a per-path census would make two numbers inside one answer describe two
populations. `paths` scopes `payload.paths` and `coverage.not_indexed`; it does not scope
`payload.unresolved`.

`paths` scopes the skip count too, and only by scoping the list beneath it: `coverage.skipped` is
`Σ count` over the `not_indexed` rows under the requested paths (a grouped row contributes its
`count`), so it counts skipped files rather than printed rows, and `totals.not_indexed_total`
carries the graph's own count for the same generation. That is what lets one line read "1 skipped
of 12 repo-wide" without claiming the other eleven were read. `coverage.tests` is not scoped at
all — the test corpus is a property of the generation, so every answer reports the same census,
and `nodes: 0` says the graph indexed no test symbols rather than that this scope has none.

An example of the census on its own (`diagnostics` view; default omits `buckets`):

```json
"unresolved": {
  "material": 188,
  "buckets": {
    "builtin_stdlib": 74,
    "external_package": 31,
    "internal_module": 18,
    "dynamic_property_call": 40,
    "receiver_type_unknown": 140,
    "ambiguous": 18
  }
}
```

### Example output

```json
{
  "status": "ok",
  "summary": "530 files indexed, generation g-7f3a91, 1 skipped of 12 repo-wide, 3 failed to parse, 3 changed on disk since the index. 1 of 2 requested paths indexed.",
  "read_status": {
    "generation": "g-7f3a91",
    "indexed_at": "2026-11-17T13:50:15Z",
    "stale": true,
    "stale_reason": "3 files changed since index",
    "stale_checked_at": "2026-11-17T14:02:00Z"
  },
  "coverage": {
    "complete": false,
    "indexed": 530,
    "skipped": 1,
    "failed": 3,
    "unresolved_edges": 321,
    "not_indexed": [{"path": "docs/legacy.xslt", "reason": "grammar_unavailable"}],
    "tests": { "nodes": 842 }
  },
  "totals": { "paths_total": 2, "not_indexed_total": 12, "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "project": { "name": "acme-graph-7f3a", "root": "/work/acme-graph", "branch": "staging", "remote": "origin", "commit": "bbdda4b9" },
    "graph": { "nodes": 13955, "edges": 130044 },
    "unresolved": { "material": 188 },
    "paths": [
      { "path": "src/graph.py", "indexed": true, "symbols": 214 },
      { "path": "docs/legacy.xslt", "indexed": false, "reason": "grammar_unavailable" }
    ],
    "health": { "indexer": "idle", "last_publish_ms": 41200, "consecutive_failures": 0 }
  }
}
```

### Why this output

- **`generation` at the top of `read_status`** — it is the join key for every cursor and every cached
  belief the agent holds. If it changes, prior conclusions are void.
- **`stale` with a reason and a timestamp** — CBM separated "when was the index built" from "when did we
  check", and that distinction is what lets the agent decide whether to re-ask. A bare `stale: true`
  invites it to re-index defensively (the 1067-call build problem).
- **per-language `{files, parsed, failed}` (`diagnostics` only)** — CRG lists a language census that still includes `xslt`
  and `liquid` even though both grammars failed to load. Reporting `parsed: 0, failed: 4` is the
  difference between a census and a claim.
- **`unresolved_edges` at top level, not buried** — it is the number that decides whether any later
  absence claim can be `eq`.
- **`payload.unresolved.material` beside it; `buckets` under `diagnostics`** — the count and its breakdown are one
  measurement, so the bucket that makes the number actionable is a census over the same rows. A
  repo-wide total with a scope-limited breakdown would be worse than a bare number, because the two
  could not be added up.
- **`health.indexer`** — without it, a stuck watcher looks exactly like an idle one.

---

## 3. `trace`

**Description:**

> Show what is connected to one symbol: callers, callees, implementers, importers and tests. Accepts a
> function or method name, a dotted name, a file path, or `@decorator`. Call this instead of reading
> files to discover relationships. When several symbols match it returns `status: "ambiguous"` with
> candidates instead of guessing. Does not return source code.

### Parameters

**Example call** (`inputSchema.examples`): `{"query": "handleRequest", "depth": 1}`

| name | type | required | default | why |
|---|---|---|---|---|
| `query` | string | **required** | — | One free-form input is the whole point: the measured 884-vs-0 result says a constrained, single-entry API beats a structured one. Accepting name, dotted name, path and `@decorator` removes the "which tool do I use for this shape" decision entirely. |
| `direction` | enum `all`\|`in`\|`out` | optional | `all` | Callers and callees are different questions but overwhelmingly asked together; `in`/`out` exist for when the agent knows. Making it required would be a second required arg for no gain. |
| `kinds` | array\<enum> | optional | inferred | Narrowing is occasionally needed when a name collides across kinds (`File` vs `Class` vs `Function`). Left optional because inference handles ≥90 % of cases and a wrong `kinds` silently hides the answer. |
| `path` | string | optional | repo root | Repo-relative prefix with `search`'s rule (§5): the path itself and everything under it. It narrows resolution and the near misses, so a tie entirely inside the prefix can resolve and a miss inside it never answers from outside. Optional because the prefix is a narrowing, not a question. |
| `depth` | integer | optional | `2`, clamped `1–4` | Hop budget is what stops the 275 KB explosion. Clamped rather than required because "how deep" is the server's judgement, not the agent's. |
| `budget` | integer | optional | `3200` | The CRG `detect_changes` budget. Large enough for 2 hops of a dense symbol. |
| `unresolved` | enum `builtin_stdlib`\|`external_package`\|`internal_module`\|`dynamic_property_call`\|`receiver_type_unknown`\|`ambiguous` | optional | all buckets | Narrows the `payload.unresolved` evidence list to one bucket of the closed taxonomy the store already records. Optional because the taxonomy's whole job is explaining a total, and asking for one reason is a drill-down, not the question. |
| `cursor` | string | optional | `null` | Continuation of *this* query. Replaces `limit`/`offset`/`max_results`. |
| `repo` | string | optional | — | Selects the tree the query resolves in: one call resolves in one graph (§1.3). |

The `unresolved` value set is the taxonomy itself (`#shared/domain/unresolved.ts`), spread into the
schema rather than restated, so a bucket added to the taxonomy is filterable in the same commit. It
narrows **what is listed only**: `payload.unresolved_census` and `coverage` always describe the
unfiltered scope, because a filter chooses what to read, not which call sites failed to bind.

**Span-scoped evidence list.** `payload.unresolved` lists only rows whose `line` falls inside the
resolved node's `[start_line, end_line]` span; a `file` node (or a node with no span) lists every row
in its file. `coverage.unresolved_edges`, `payload.unresolved_census` and `totals` stay file-wide, so
the summary sentence counts the listed rows and names the file-wide total when they differ:
`; 2 unresolved call sites in src/parser.py (23 in file).` Both the span and the `unresolved` filter
narrow only the listed rows; neither narrows the census, `coverage` or the `total_relation` rule.

Deliberately absent: `include_tests`, `include_overrides`, `edge_types`, `parameter_name`,
`mode=calls|dataflow|deploy`, `include_evidence`. CBM's `trace_path` has all six and got 11 calls.
`tests` are a node kind in this design, so they are always included and always labelled; the other five
are separate products.

### Example output

```json
{
  "status": "ok",
  "summary": "resolve_bare_call_targets: 2 callers, 15 callees (4 shown). 1 unresolved call site in src/graph.py (321 in file).",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 530, "skipped": 0, "failed": 3, "unresolved_edges": 321 },
  "totals": { "callers_total": 2, "callees_total": 15, "total_relation": "gte" },
  "truncated": true,
  "truncation_reason": "budget",
  "next": "cur_8f21ad9c4e02b1d7",
  "payload": {
    "resolution": {
      "query": "resolve_bare_call_targets",
      "how": "exact name, 1 of 1 candidate",
      "confidence": "extracted"
    },
    "node": {
      "id": 3211,
      "qn": "src/graph.py::GraphStore.resolve_bare_call_targets",
      "kind": "method",
      "file": "src/graph.py",
      "lines": [3201, 3216],
      "signature": "def resolve_bare_call_targets(self) -> int",
      "is_test": false
    },
    "in": [
      { "edge": "calls", "tier": "extracted", "items": [
        { "id": 3233, "qn": "src/postprocessing.py::_resolve_bare_endpoints", "kind": "function", "line": 90, "hop": 1 },
        { "id": 6073, "qn": "tests/test_csharp_namespaces.py::_build", "kind": "function", "line": 812, "hop": 1, "is_test": true }
      ]},
      { "edge": "tested_by", "tier": "extracted", "items": [ { "id": 5997, "qn": "tests/test_cpp_overload_identity.py::test_cross_file_receiver_call_without_type_evidence_stays_unresolved", "kind": "test", "line": 821, "hop": 1 } ] }
    ],
    "out": [
      { "edge": "calls", "tier": "extracted", "items": [ { "id": 3341, "qn": "src/graph.py::GraphStore._drop_bare_endpoint_context", "kind": "method", "line": 3220, "hop": 1 } ] },
      { "edge": "calls", "tier": "inferred", "items": [ { "id": 11002, "qn": "builtins.dict", "kind": "class", "line": 0, "external": true, "hop": 1 } ] }
    ],
    "unresolved": [
      { "file": "src/graph.py", "line": 3208, "name": "resolve_bare_call_targets", "bucket": "receiver_type_unknown", "evidence": "receiver type unknown", "tier": "unresolved" }
    ],
    "unresolved_census": { "total": 321, "material": 188, "buckets": { "builtin_stdlib": 74, "external_package": 31, "internal_module": 18, "dynamic_property_call": 40, "receiver_type_unknown": 140, "ambiguous": 18 } }
  }
}
```

### Why this output

- **`resolution` block before the answer.** The measured failure mode of free-text entry is a confident
  answer about the wrong node. `how` ("exact name, 1 of 1 candidate") and `confidence` let the agent
  judge the match without a second call. When it is not 1-of-1, `status` becomes `ambiguous` and this
  block is replaced by `candidates[≤5]`.
- **neighbours grouped by `edge` then `tier`, not one flat list.** Direction × relation *is* the
  semantic content of a trace. A flat list makes every row repeat `"edge": "calls"` (CBM does this and
  it is the single largest waste in its payload), and it hides the difference between a call and an
  implementation at a glance.
- **`tier` per group, not per row.** All edges in one group share a tier by construction, so hoisting it
  to the group costs one token instead of N.
- **`hop`** — required for the agent to know whether a 2-hop neighbour is a direct dependency or
  something it should verify. Without it, transitive and direct results look identical.
- **neighbour rows carry no `file`.** Each item is `{id, qn, kind, line, hop}` plus `external`,
  `is_test` or `cycle` when true; `qn` already starts with the path before the first `::`, so
  repeating it would spend bytes on a duplicate.
- **`external: true`** on `builtins.dict` — worth 12 bytes to stop the agent trying to resolve it.
- **`cycle: true`** on the one item whose edge closes a loop — the neighbour shares the traced node's
  measured component, because two equal `scc_id`s are a measurement while "no component" is not one.
  A self-call (the neighbour is the traced node) counts as a cycle of one too, though the walk never
  returns the seed as its own neighbour. Like `external` and `is_test` the flag is present only when
  true, so an ordinary acyclic neighbour pays nothing for it; the 13 bytes it does cost are charged to
  the page budget beside the other two flags, so a page's row count accounts for them. It is a claim
  about that edge, never a verdict on the neighbours whose edges stay outside the loop.
- **`unresolved` as a first-class array, with `evidence`, scoped to the node's span** — this is where
  this design diverges from CRG (which writes the edge and downgrades a tier) and from CBM (which
  deletes it and keeps a candidate table). Naming the *reason* the binding failed lets the agent decide
  whether to read the file; keeping only rows inside the symbol's span keeps the list about the symbol,
  while the census beside it stays file-wide.
- **`totals` with `gte`** because one call site is unresolved: 2 callers *as far as binding goes*.
  Reporting `eq: 2` here would be a lie the agent would repeat to the user.
- **`unresolved_census` beside the evidence list** — `total` is copied from the file-wide
  `coverage.unresolved_edges`, and `buckets` always lists all six keys, zeros included, so the count and
  its breakdown cannot disagree; the listed rows may be a span-scoped subset of that file-wide count.
  `material` is the narrower population that could still be user-defined code, which is the part an
  absence claim actually has to answer for.
- **`bucket` on every unresolved row** — `evidence` is the store's prose and may be reworded; the
  bucket is the closed value the filter accepts, so the agent can widen or narrow the list on the
  next call without parsing a sentence.
- **The span and `unresolved` filter never narrow the census.** A filtered answer's summary says so:
  `; 3 unresolved call sites in src/parser.py (23 in file), 9 filtered out (unresolved: receiver_type_unknown).`
  An evidence list of three under a file-wide total of twenty-three is otherwise exactly the kind of
  partial number this protocol exists to prevent.

### Example output — `status: "ambiguous"`

```json
{
  "status": "ambiguous",
  "summary": "build: 7 candidates matched, none preferred",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 0, "skipped": 0, "failed": 0, "unresolved_edges": 0 },
  "totals": { "total_relation": "gte", "candidates_total": 7, "candidates_shown": 1 },
  "truncated": true,
  "truncation_reason": "budget",
  "payload": {
    "candidates": [
      {
        "id": 8842,
        "qn": "src/parser.py::CodeParser.build",
        "kind": "method",
        "file": "src/parser.py",
        "lines": [8024, 8385],
        "score": 0.9,
        "why": "exact name, 1 of 7 candidates",
        "next_call": { "tool": "trace", "query": "src/parser.py::CodeParser.build", "direction": "all" }
      }
    ]
  }
}
```

A near miss (`status: "not_found"`) carries the same `next_call` on each entry of `near_misses`,
because a miss and a tie differ in whether an answer was preferred, not in whether an address was
produced.

**How a tie is counted.** `candidates_total` is the size of the tie *before* the five-candidate cap.
`candidates_shown` counts candidate rows returned after the cap and budget trimming. `trace` reports
both in `totals` only. A budget cut can leave zero rows, with `truncated: true` and no `next`.
A miss reports `near_misses_total` instead.

**`next_call`** is the call that turns one candidate into an answer: `query` is the candidate's own
`qn` and `direction` echoes the caller's choice, so the agent issues it unchanged instead of
reassembling a query from `file` and `lines` — which is how a confident answer about the wrong
node happens.

---

## 4. `summary`

**Description:**

> Summarize the current situation in a few hundred tokens. `scope="change"` (default) describes the
> working-tree diff with risk, the top blast radius and test gaps; `scope="repo"` describes the
> repository; `scope="area"` describes one path. Call this first in any task to decide what to do next.

### Parameters

| name | type | required | default | why |
|---|---|---|---|---|
| `scope` | enum `change`\|`repo`\|`area` | optional | `change` | Zero required args, because "what did I just do" is the overwhelmingly common first question — CRG's `detect_changes` had no required args and took 1249 calls. `change` is the default because it is the cheapest to compute (a diff, not a whole-repo walk) and the most frequently wanted. |
| `target` | string | optional | repo root | Only meaningful for `area`. One param serving one scope is better than a separate `area` tool; the scope enum keeps them discoverable together. |
| `base` | string | optional | generation's commit | Diff base is a *policy* question (§15 Q4 of `DESIGN.md`). Defaulting to the indexed commit means no git call at query time and no discovery timeout (a real CRG failure mode). Pass an explicit base when you need a different diff. |
| `budget` | integer | optional | `1200`, or `2500` under `detail: "health"` | This is the hot path at 43 % of measured traffic, so the default is small. `repo` scope is the cold one (3 calls in the measured runs) and must not raise it. The health lists are several times that, so a call that asked for them and passed no ceiling gets `2500` (§9); a `budget` the caller passed is never replaced. |
| `cursor` | string | optional | `null` | Continuation for the scopes with a paged list (`change`, `area`); `repo` has none and mints no `next`. |
| `repo` | string | optional | — | The tree whose change set to describe; one answer describes one graph, never a union (§1.3). |
| `detail` | enum `health` | optional | absent (`compact`) | The manifest's description, verbatim: *Set to health to list the circular dependency chains and orphan symbol candidates. Absent returns the counts only.* One value, and it selects a whole-graph list rather than a payload size (§4 `detail: "health"`). Any other value is refused by the parser, and an in-process caller that passes one gets the compact answer. |

No `detail_level`. Three scopes × two sizes is six behaviours from one enum; CRG's 13 tools each having
their own `minimal|standard` (plus one `compact`) is why its payloads could not be reasoned about
uniformly. `detail` is not that knob: it has one value, it does not multiply the three scopes, and the
only thing it changes is how wide the one `health` block every scope already carries becomes.

**Freshness and repo coverage.** `summary` on every scope and `impact` take `read_status` from the
same freshness check as `status`: the generation's working-tree verdict (`stale`, `stale_reason`,
`stale_checked_at`), not drift from the change set (`impact`'s wire surfaces expose these as `meta`;
§1.1). An uncommitted file whose bytes match the indexed
row is fresh, and an explicit change set does not invent a staleness claim. When that verdict is
stale, `total_relation` is `gte` and `coverage.complete` is false; the changed-files summary text
follows the same verdict. `scope: "repo"` assembles coverage repository-wide (no top-level prefix
list), so `coverage.skipped` equals `status`'s repo-wide count for the same generation; `scope:
"area"` and `scope: "change"` keep their own scopes.

### Example output — `scope="change"` (default)

```json
{
  "status": "ok",
  "summary": "3 files changed, 5 symbols touched, risk 0.62 (medium). Top impact: GraphStore (41 dependents). 2 untested changes.",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": true, "stale_reason": "3 files changed since index", "stale_checked_at": "2026-11-17T14:02:00Z" },
  "coverage": { "complete": false, "indexed": 530, "skipped": 1, "failed": 3, "unresolved_edges": 321, "not_indexed": [{ "path": "docs/legacy.xslt", "reason": "grammar_unavailable" }], "tests": { "nodes": 842, "languages": [ { "language": "python", "nodes": 812 }, { "language": "typescript", "nodes": 30 } ] } },
  "totals": { "changed_files_total": 3, "changed_symbols_total": 5, "test_gaps_total": 2, "removed_symbols_total": 0, "impacted_total": 41, "unresolved_material": 188, "not_indexed_total": 12, "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "base": "bbdda4b9",
    "changed_files": [
      { "path": "src/graph.py", "state": "modified", "symbols": 3, "entry_point": true },
      { "path": "src/postprocessing.py", "state": "added", "symbols": 2, "entry_point": false },
      { "path": "src/legacy.py", "state": "deleted", "symbols": 0, "entry_point": false }
    ],
    "changed_symbols": [
      { "id": 3211, "qn": "src/graph.py::GraphStore.resolve_bare_call_targets", "kind": "method", "change": "modified", "lines": [3201, 3216], "risk": 0.71 },
      { "id": 3233, "qn": "src/postprocessing.py::_resolve_bare_endpoints", "kind": "function", "change": "added", "risk": 0.34 }
    ],
    "risk": { "score": 0.62, "band": "medium", "drivers": ["41 dependents", "2 changed symbols without tests", "1 changed entry point"] },
    "test_gaps": [ { "qn": "src/postprocessing.py::_resolve_bare_endpoints", "reason": "no tested_by edge within 2 hops" } ],
    "removed_symbols": [],
    "suggested_next": [ { "tool": "impact", "why": "41 dependents on GraphStore" }, { "tool": "trace", "query": "GraphStore.resolve_bare_call_targets", "why": "changed entry point" } ],
    "unresolved": { "buckets": { "builtin_stdlib": 74, "external_package": 31, "internal_module": 18, "dynamic_property_call": 40, "receiver_type_unknown": 140, "ambiguous": 18 } },
    "health": { "cycles": 1, "orphans": 22 }
  }
}
```

### Example output — `scope="repo"` (spot the differences)

```json
{
  "status": "ok",
  "summary": "530 files, 13,955 nodes, 130,044 edges. Python-dominant. 3 entry points. Largest coupling: GraphStore (41 in, 88 out).",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false, "stale_checked_at": "2026-11-17T14:02:00Z" },
  "coverage": { "complete": false, "indexed": 530, "skipped": 1, "failed": 3, "unresolved_edges": 321, "not_indexed": [{ "path": "docs/legacy.xslt", "reason": "grammar_unavailable" }], "tests": { "nodes": 842, "languages": [ { "language": "python", "nodes": 812 }, { "language": "typescript", "nodes": 30 } ] } },
  "payload": {
    "size": { "files": 530, "nodes": 13955, "edges": 130044 },
    "languages": [ { "language": "python", "files": 408 }, { "language": "typescript", "files": 28 } ],
    "entry_points": [
      { "qn": "src/cli.py::main", "kind": "function", "reachable": 214 }
    ],
    "coupling_hotspots": [
      { "qn": "src/graph.py::GraphStore", "in": 41, "out": 88 }
    ],
    "flows": [ { "name": "build", "steps": 39, "files": 8 } ],
    "unresolved": { "buckets": { "builtin_stdlib": 74, "external_package": 31, "internal_module": 18, "dynamic_property_call": 40, "receiver_type_unknown": 140, "ambiguous": 18 } },
    "health": { "cycles": 1, "orphans": 22 }
  }
}
```

`summary` publishes no payload skip list. `coverage.not_indexed` on the same answer follows §1.1
grouping, `totals.not_indexed_total` is the repo-wide count, and `scope: "repo"` assembles that
coverage over the whole repository so its `skipped` matches `status`. Every list `repo` publishes is
bounded, so it has no paged list and a budget cut mints no `next` (§1.1).

### `changed_files` rows: `state`, `from` and `symbols`

Every row is `{ path, state, from?, symbols, entry_point }`, and `state` is one of `modified`,
`added`, `deleted`, `renamed`, `untracked`:

| state | what it says | `from` | `symbols` |
|---|---|---|---|
| `modified` | different bytes at a path the graph already holds | absent | declarations the graph has for that path |
| `added` | a path the graph does not hold, or did not parse; a git copy reports `added` too | absent | `0` when nothing indexed it |
| `deleted` | the path was indexed and its bytes are gone | absent | `0` — its symbols are history, not part of the change to review |
| `renamed` | one move, reported once | the path it came from | declarations the graph has for the new path |
| `untracked` | present on disk with nothing in git's index: git has never tracked the path | absent | `0` when the graph holds no `file` row for it, its declarations when it does |

`untracked` is the one state `git diff` alone cannot produce. The diff needs a committed side to
compare against and a path git has never tracked has none, so it comes from a second read —
`git status --porcelain -z --untracked-files=all`, where `--untracked-files=all` is what names a new
file inside a new directory instead of that directory. An untracked path passes the same gate as
every other: a path the graph already holds, or one whose extension a grammar covers, takes a row
like any other change and counts in `changed_files_total`; a path with neither is named in
`unmatched_files` with its reason instead (§6). A path the diff, a rename or the digest comparison
already spoke about keeps that more specific state — `untracked` only describes a path no other
source claimed, which is why one file never appears twice.

A rename is one row, not two: `{ "path": "src/graph.py", "state": "renamed", "from": "src/old_graph.py", "symbols": 3, "entry_point": true }`.
`changed_files_total` counts rows, so a rename contributes one. A deleted row keeps its place in
the list with `symbols: 0` — a reviewer who cannot see the deletion cannot see the change — while
`removed_symbols_total` still counts the symbols that went with it.

### `test_gaps_total`: `null` is not `0`

An empty change set has no symbols to assess, so it has no test gaps to count. `test_gaps_total` is
`null` there and a number otherwise: `0` would be the claim "every changed symbol has a test", which
the answer never measured. The same holds in the risk drivers — the test-coverage sentence is
emitted only when there are changed symbols, so no "every changed symbol has a test" line appears
for an empty set. `null` means *not applicable to this scope*; unknown never appears as a total.

### `payload.health`: two exact counts, last on every payload

Every scope ends its payload with the same block, `{"cycles": N, "orphans": M}`, filled once per call
from one `health_census()` read. It is the graph's answer, not the slice's: `change`, `repo` and `area`
report the same two numbers for the same generation, because "is anything circular or dead" is a
question about the graph. Last, so the counts never move a key a capture already carries.

| key | what it counts |
|---|---|
| `cycles` | components that are a dependency cycle, a self-loop counted as one; coupling is `calls`, `imports`, `inherits` and `implements` only |
| `orphans` | public surface nothing calls: a `function` or `method`, not a test, with no incoming coupling edge, and not one of `main`, `index`, `init`, `setup`, `run`, `new` |

Both are exact counts of the generation, not the head of a longer list: `emit` trims payload *arrays*,
so a block of two integers survives a truncated answer intact, which is why the compact block stays two
counts and about eight tokens. `orphans` is a candidate count — a name-based graph cannot see a call
made by reflection or by configuration — and classes are outside it, because the graph stores no
`instantiates` edge and a class used everywhere still reads zero incoming coupling.

### `detail: "health"`: the same key, widened

The one `detail` value asks for the lists behind those two counts. The `health` key keeps its position
(the payload's last key) and grows from two keys to six:

| key | what it is |
|---|---|
| `cycles` | the census count, unchanged and exact |
| `cycle_nodes` | how many symbols sit inside those components |
| `orphans` | the census count, unchanged and exact |
| `ref_classes` | class nodes whose measured incoming coupling is zero — a number, never a list, and an upper bound on "referenced nowhere" for the reason above |
| `circular_dependencies` | up to 5 components, largest first: `{ scc_id, size, members: [ { qn, kind, file, line } ] }`, members ordered by `qn`; a self-recursive symbol is a component of one, listed after every mutual cluster because the order is by size |
| `orphan_symbols` | up to 25 candidates, ordered by `qn`: `{ qn, kind, file, line }` |

Five components and twenty-five names are statement bounds, not a ranking: the list is the reader's
leading sample (`CYCLE_LIST_LIMIT`, `ORPHAN_LIST_LIMIT`) and the two counts beside it stay exact, so
a short list under a large count is a sample, never a disagreement. A component of one member with a
self-loop is counted in `cycles` and not listed, because the loop is already visible on the node.

Under `detail` a call that passed no `budget` gets `2500` rather than `1200` (`HEALTH_DEFAULT_BUDGET_TOKENS`
— the compact default is unchanged), and `totals` gains `cycles_total` and `orphans_total` and nothing
else. Those two totals exist **only** under `detail`: the compact block already carries both counts
exactly, so a `_total` there would be a second spelling of one number and a `<list>_total` without the
list is not a total of anything. Nothing else changes shape — the same keys in the same order — but
the raised ceiling can fit more of a paged list, so a `health` answer may show rows a compact one
would have cut. A `health` cursor cannot resume a compact page or the other way round, because the
detail name is part of the cursor's argument hash.

### Why this output

- **One shape, three scopes.** The envelope and `read_status`/`coverage` are identical across scopes, so
  the agent parses the same things every time and only `payload` varies. This is the direct lesson from
  CRG's 30 tools with 30 bespoke shapes.
- **`risk.drivers` as sentences, not a bare number** (`summary`, `medium` and `high` only; `impact`
  carries the same facts as a compact object, §6). A score of 0.62 is unusable for deciding what to
  do; "41 dependents" and "2 changed symbols without tests" are actionable, and they are what the agent
  quotes to the user. The arithmetic behind the number — six weighted terms, then the cycle and hub
  factors — is §6's, because one formula serves both tools.
- **`changed_files` rows carry `state` and `from`** — a list of bare paths makes a rename look like a
  deletion plus an addition, and hides that a deleted path contributed no symbols. The label is the
  difference between "three files touched" and "one modified, one added, one removed".
- **`payload.unresolved` buckets and `totals.unresolved_material`** — the breakdown lives in the payload; the
  material count lives in `totals` so a caller reading only the counts still knows how much of the absence
  claim is user code. The flat total is `coverage.unresolved_edges`, not repeated in the payload.
- **`test_gaps` carries `reason`** ("no `tested_by` edge within 2 hops"). Both parents report gaps as a
  flat list, which reads as "untested" when it may only mean "test found through a caller". The reason
  is the difference between a claim and a pointer.
- **`health` last, and the same two counts on every scope** — "is anything circular or dead" is one
  question about one graph. Hanging it off a scope would let two answers about the same generation
  disagree, and putting it first would move every captured key; the counts are exact and cost the hot
  path about eight tokens, and the lists behind them are behind `detail` for the calls that need them.
- **`suggested_next` as objects with a `why`**, not bare tool names — this is the routing mechanism that
  replaces a prompt that hard-codes a chain.
- **`removed_symbols` always present, even empty** — a deleted function that still has callers is the
  highest-value review signal, and "not present because empty" would make it unlearnable.
- **No source snippets.** Measured: `get_code_snippet` and `get_file_outline` were near-zero; the agent
  reads files with its own reader. Snippets in summary would be the most expensive thing in the payload
  for the least-used information.

---

## 5. `search`

**Description:**

> Find symbols or text in the indexed code. Hybrid keyword (BM25) with optional semantic rerank.
> Returns declarations with file:line; `detail: "ranking"` adds raw score and in/out degree — not source. Use when you know roughly
> what it is called but not where it lives.

### Parameters

**Example call** (`inputSchema.examples`): `{"query": "publish", "kind": "function"}`

| name | type | required | default | why |
|---|---|---|---|---|
| `query` | string | **required** | — | Same free-text rationale as `trace`. One entry point covers identifier, substring and natural language. |
| `kind` | enum `function`\|`method`\|`class`\|`file`\|`decorator` | optional | any | Narrowing for when the caller already knows the shape. `test` is deliberately not a value: the index records tests as `node.is_test`, a flag rather than a kind, so these five are the whole enum. Optional because a wrong `kind` hides the right answer, which is worse than a noisy list. |
| `path` | string | optional | repo root | Prefix filter. Justified because "find this name under `tests/`" is a common real need and there is no other way to express it now that every tool lost its structured args. |
| `detail` | enum `ranking` | optional | absent (`compact`) | `ranking` adds raw BM25 `score`, `degree`, `instability` and `flags` to each result. Result order, tie-breaks, `signature` and cursor hash of the default are unchanged. Absent = compact default. |
| `budget` | integer | optional | `2000` | Enough for ~20 results; the measured `semantic_search` equivalent was 880 calls at much larger defaults. |
| `cursor` | string | optional | `null` | Continuation. |
| `repo` | string | optional | — | The tree to search; a page never mixes results from two graphs (§1.3). |

No `provider`, no `model`, no `regex`, no `context`/`source_max_lines`. CBM's `search_code` alone has
five source-shaping knobs; those are file-reader features, not graph features.

**The `path` rule, shared by the other tools.** `path` is a repo-relative prefix: it matches the path
itself and every path under it, so `src` matches `src/a.ts` and `src/graph.py` but not `src-old/a.ts`
(the subtree range is `path === prefix || (path > prefix + "/" && path < prefix + "0")`, because `-`
sorts below `/`). Paths are normalised to forward slashes and empty or `.` segments are dropped
before comparing. An absent `path` means the whole graph. `trace` (§3) and `expand` (§7) take the
identical argument with the identical rule — `trace` applies it to resolution, `expand` to the
target it resolves — so one sentence describes all three tools.

### Example output

```json
{
  "status": "ok",
  "summary": "Found 2 declarations for 'resolve_bare_call_targets', showing 2 of 2.",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 530, "skipped": 0, "failed": 3, "unresolved_edges": 321 },
  "totals": { "results_total": 2, "total_relation": "gte" },
  "payload": {
    "mode": "bm25",
    "results": [
      { "id": 3211, "qn": "src/graph.py::GraphStore.resolve_bare_call_targets", "kind": "method", "file": "src/graph.py", "lines": [3201, 3216], "signature": "def resolve_bare_call_targets(self) -> int" },
      { "id": 8842, "qn": "src/parser.py::CodeParser._resolve_call_targets", "kind": "method", "file": "src/parser.py", "lines": [8024, 8385] }
    ]
  }
}
```

**One row per Python file.** A Python file indexes as both a `file` node and a `module` node on the
same path and line span. A result set carrying both emits one row: the `module` hit is dropped and
the surviving `file` row takes the better (lower) rank and score; `totals.results_total`, cursor
positions and pages count the collapsed list. The `module` kind is kept — a query whose filtered set
contains only module rows returns them unchanged, as does a `kind: "file"` filter.

### `detail: "ranking"`: score, degree, instability, flags

The four keys are the ranking and health evidence, and the order is the row's own: `degree`,
`instability` and `score` sit immediately after `lines`, `signature` keeps its place after them, and
`flags` is declared last. The compact answer is byte-identical to the capture, because each of the
four is omitted rather than sent empty — absence is the key missing, never `null`.

```json
{ "id": 3211, "qn": "src/graph.py::GraphStore.resolve_bare_call_targets", "kind": "method", "file": "src/graph.py", "lines": [3201, 3216], "degree": { "in": 41, "out": 12 }, "instability": 0.226, "score": 12.4, "signature": "def resolve_bare_call_targets(self) -> int", "flags": ["hub", "cycle"] }
```

- `instability` is `ce / (ca + ce)` over the coupling subgraph, and present only when the publish
  measured coupling (`ca + ce > 0`). `0.0` would read as "perfectly stable", so an unmeasured node has
  no key at all.
- `flags` is a JSON array drawn from the closed set `hub`, `cycle`, `orphan`, always in that order, and
  omitted entirely when empty — never `[]`. The three tests:

| flag | test |
|---|---|
| `hub` | `ca >= 25` (the p99 of this repository's fan-in where the threshold was measured) **and** `instability <= 0.30`: widely used and calls out proportionally little, so its dependants move when it does |
| `cycle` | the node's `in_cycle`, the same measurement the health pass writes |
| `orphan` | `ca == 0`, kind `function` or `method`, not a test, and not named `main`, `index`, `init`, `setup`, `run` or `new` — the candidate predicate `payload.health.orphans` counts (§4) |

A node the publish never measured carries no flags at all: zero incoming coupling is a measurement, and
a column nobody wrote is not one. `hub` is two conditions and not one, because fan-in alone names a
dispatcher that calls out as much as it is called, and a low ratio alone names a node with a single
caller as readily as one with forty.

### Why this output

- **`mode` disclosed** — if the agent asked something semantic and got BM25 because no embedding index
  exists, that changes how much it should trust the ranking. Never silent.
- **`degree`, `score`, `instability` and `flags` only under `detail: "ranking"`** — the default omits them and skips the degree join.
  Order is the reader's in both modes: degree breaks ties there, because BM25 alone ranks a huge rarely-used
  class above a small hot function. The opt-in shows the two numbers behind that order, and the two
  health facts an editor needs before touching the declaration: a stable hub breaks its dependants, and
  a node inside a cycle propagates back to its own origin.
- **No source.** Same rationale as `summary`.

---

## 6. `impact`

**Description:**

> Given a change set, list what it can reach: dependents, affected entry points, and the tests that
> cover it, with a risk score. Defaults to the working-tree diff. Call before editing, or before
> merging.

### Parameters

| name | type | required | default | why |
|---|---|---|---|---|
| `paths` | array\<string> | optional | working-tree diff vs `base` | Explicit change sets are for "what would break if I touched these"; the default is the far more common "what am I about to break". |
| `base` | string | optional | generation commit | Same reasoning as `summary`. |
| `depth` | integer | optional | `2`, clamped `1–4` | Impact is a transitive question, so depth matters here more than in `trace`. Clamped because unbounded depth is the documented cause of blowups. |
| `budget` | integer | optional | `2500` | Between `summary` and `trace`. |
| `cursor` | string | optional | `null` | Continuation for the dependents list. |
| `repo` | string | optional | — | The tree whose dependents are counted; the seeds and the answer come from one graph (§1.3). |

No `direction`, no `edge_types`, no `fixpoint`, no `seeds`, no `module_limit`. CBM's `detect_changes` has
nine of these and produced a 190-byte answer on a clean tree; the knobs cost more than the payload.

**Freshness.** `impact`'s `read_status` is the same freshness verdict `status` publishes for the
generation against the working tree (`check_freshness`), not a claim derived from the change set: an
explicit `paths` set is not stale by construction, and uncommitted bytes the index already holds are
fresh. A stale verdict keeps `total_relation: "gte"` and `coverage.complete: false`. On the wire the
freshness facts travel in `meta.generation`, `meta.stale` and `meta.stale_reason`;
`meta.complete` carries `coverage.complete` and `meta.unresolved_edges` carries the scope's count.

### Example output

```json
{
  "status": "ok",
  "meta": {
    "generation": "g-7f3a91",
    "stale": true,
    "stale_reason": "3 files changed since index",
    "complete": false,
    "indexed": 530,
    "skipped": 1,
    "failed": 3,
    "unresolved_edges": 321
  },
  "totals": { "impacted_total": 41, "unresolved_material": 188, "total_relation": "gte" },
  "truncated": true,
  "truncation_reason": "budget",
  "next": "cur_31be07d4a9e2c501",
  "payload": {
    "changed": [
      { "path": "src/graph.py", "state": "modified", "symbols": 3, "entry_point": false },
      { "path": "src/legacy.py", "state": "renamed", "from": "src/old_legacy.py", "symbols": 1, "entry_point": false }
    ],
    "impacted": {
      "src/": {
        "cli.py": [
          { "kind": "file", "via": "imports" },
          { "name": "_handle_build_update", "hop": 2, "tier": "inferred", "entry_point": true }
        ],
        "postprocessing.py": [
          { "name": "_resolve_bare_endpoints", "tested": true }
        ]
      }
    },
    "unmatched_files": [ { "path": "CHANGELOG.md", "reason": "no symbols" } ],
    "risk": {
      "score": 0.62,
      "band": "medium",
      "drivers": {
        "dependents": 41,
        "widest": { "qn": "src/postprocessing.py::GraphStore", "dependents": 41, "instability": 0.5 },
        "cycle": 4,
        "changed_symbols": 5,
        "changed_files": 3,
        "untested": 2,
        "entry_points": 1
      }
    },
    "unresolved": { "buckets": { "builtin_stdlib": 74, "external_package": 31, "internal_module": 18, "dynamic_property_call": 40, "receiver_type_unknown": 140 } }
  }
}
```

**Payload shape.** `payload.impacted` nests directory key → file basename → rows: the directory key
is the path through its last `/` (`src/`, `modules/chat/src/`, or `./` for a bare filename), and
directory keys and file keys are sorted lexicographically while rows inside a file keep the flat
ranked order (hop ascending, then id). No row carries an `id`: the grouping names the file and the
row names the symbol part after the last `::` (omitted on the `kind: "file"` row, which is the file
node itself). Defaults are omitted — `kind: "function"`, `hop: 1`, `via: "calls"`,
`tier: "extracted"`, `tested: false` — and `entry_point` appears only when true. `unmatched_files` is
omitted when there are no unmatched paths, and `unresolved.buckets` keeps only non-zero buckets in
the canonical order. `risk.drivers` is the compact object shown above (`dependents`,
`widest: {qn, dependents, instability?}`, `cycle`, `changed_symbols`, `changed_files`, `untested`,
`entry_points`, `removed`, each gated as in the example), omitted for a `low` band. Follow a row with
`expand(target: <name>, path: <full file path>)` (the full path is directory plus basename) or
`trace`; a truncated answer pages the flat-ranked rows through `next`, whose position advances by
the rows shown across every file array after empty arrays/directories are pruned.

### `risk`: six weighted terms, then two factors

`score` is one formula in `sangkar_domain::risk`, shared with `summary` (§4), so the two tools cannot
disagree about the same change. Six terms, each `weight × min(count / scale, 1)`:

| term | weight | scale | the count it reads |
|---|---|---|---|
| dependants | 0.30 | 50 | nodes inside the expanded radius |
| impacted files | 0.15 | 20 | files those dependants live in |
| changed symbols | 0.20 | 10 | symbols the change set touched |
| untested | 0.20 | 5 | changed symbols with no reachable test |
| entry points | 0.10 | 2 | changed symbols the graph marks as entry points (`node_metrics.is_entry`) |
| removed | 0.05 | 3 | removed symbols that are still referenced |

The weights sum to 1, so the six terms are a base in `[0, 1]`, and a count past its scale is worth its
owner's weight and no more. Two factors then multiply that base:

- **cycle factor** `1 + 0.25 × [any impacted symbol sits in a cycle]` (`CYCLE_MULTIPLIER`): an edit
  inside a cycle propagates back to its own origin, so every dependant can be the source of the next
  breakage.
- **hub factor** `1 + 0.20 × (1 − instability) × min(max_indegree / 50, 1)` (`HUB_MULTIPLIER`), where
  `instability` is the widest single dependant's `ce / (ca + ce)` and `max_indegree` its direct
  dependants. The direction is the point: **risk rises as the widest dependant's instability falls.**
  A stable hub — widely depended on, calling out proportionally little — is what breaks its dependants
  when it moves, so the factor is largest at instability `0.00`, vanishes at `1.00`, and its fan-in
  share saturates at the 50 dependants of the first scale. An unmeasured instability (`ca + ce == 0`)
  contributes nothing and leaves the factor at 1: that is a node nobody measured, not a perfectly
  stable one.

`score = round2(clamp(base × cycle factor × hub factor, 0, 1))`, and the band is read off the rounded
score: `low` below 0.34, `medium` from 0.34, `high` from 0.67, and no critical band above it. Both
factors are silent for a change with no cycle in reach and no measured widest instability, which is
why a score computed before them is unchanged.

The two facts are also carried in `risk.drivers`, in the declared order. `summary` keeps the domain's
sentence drivers unchanged; `impact` publishes a compact object built from the same
`ChangedFacts`/`ImpactedFacts`: `dependents` (always), `widest` (`{qn, dependents, instability?}`
only when `top_qn` exists and `max_indegree > 0`; `instability` only when measured), `cycle` only
when any impacted node sits in a cycle (the cycle node count), `changed_symbols` and `changed_files`
(always), `untested` only when changed symbols > 0 (a `0` still says all tested), `entry_points` and
`removed` only when non-zero. The impacted rows gain no key for these facts: the cycle is a property
of the change set, not of one row, and a per-row copy would repeat it forty-one times.

**Worked example.** Take the change the compact example (§4) describes — 41 dependants, 5 changed
symbols, 2 of them untested, 1 entry point, nothing removed — with the 19 impacted files the compact
answer does not print. First without the factors:

| step | arithmetic | value |
|---|---|---|
| dependants | `0.30 × min(41/50, 1)` | `0.2460` |
| impacted files | `0.15 × min(19/20, 1)` | `0.1425` |
| changed symbols | `0.20 × min(5/10, 1)` | `0.1000` |
| untested | `0.20 × min(2/5, 1)` | `0.0800` |
| entry points | `0.10 × min(1/2, 1)` | `0.0500` |
| removed | `0.05 × min(0/3, 1)` | `0.0000` |
| base | the six summed | `0.6185` |
| score | `round2(0.6185 × 1 × 1)` | **`0.62` — medium** |

That is the `scope="change"` example's number, and the multipliers leave it alone because that change
set records neither fact. Add them — 4 of those dependants sit inside a cycle, and the widest one holds
41 of the scale's 50 at an instability of `0.50` — and the same base moves:

| step | arithmetic | value |
|---|---|---|
| cycle factor | `1 + 0.25 × 1` | `1.25` |
| fan-in share | `min(41/50, 1)` | `0.82` |
| hub factor | `1 + 0.20 × (1 − 0.50) × 0.82` | `1.082` |
| score | `round2(0.6185 × 1.25 × 1.082)` = `round2(0.836521)` | **`0.84` — high** |

and `impact`'s compact `risk.drivers` object becomes `dependents: 41`,
`widest: { qn: <qn>, dependents: 41, instability: 0.5 }`, `cycle: 4`, `changed_symbols: 5`,
`changed_files: 3`, `untested: 2`, `entry_points: 1` (`summary` still states the same facts as its
sentence list). An
instability of `0.05` instead of `0.50` would push the same change to
`1 + 0.20 × 0.95 × 0.82 = 1.1558`, and `round2(0.6185 × 1.25 × 1.1558) = 0.89`: the same fan-in, a
more stable hub, more risk.

The payload above is a design-era illustration — its summary is omitted on the wire by the `impact`
`meta` exception, and its `risk` block predates the formula: on the facts its own `changed` rows
state (`41 nodes in 12 files`, 4 changed symbols, 35 untested, 2 entry points) the six terms give
`0.72`, so read that example for the payload's shape and this table for the arithmetic.

### Why this output

- **`hop` and `via` per impacted node, defaults omitted** — "impacted" is meaningless without "how
  far" and "through what"; omitting `1` and `calls` keeps the common case to a name and a file group.
- **`entry_point: true` flagged inline** — an affected CLI command or HTTP handler is a different
  severity class from an affected helper, and computing that flag at the source is far cheaper than
  making the agent infer it.
- **`tested` per node rather than a separate gaps list** — impact and coverage are two views of the same
  rows; splitting them doubles the payload and forces the agent to join. `summary` keeps the aggregate
  `test_gaps` because that is the review-oriented view.
- **`unmatched_files` when non-empty** — CRG has this and it matters: a changed file with no nodes
  (docs, config, generated) silently disappears from an impact analysis, and the agent will assume it
  was analysed; an empty list is omitted so the common case pays nothing.
- **`coverage` scoped to the change set, not to the repository** — `skipped` counts the skip rows
  among the changed paths, so a change under `src/` reports `0` while `status` reports `1 skipped of
  12 repo-wide` (§2). The list and the count always describe the same paths; the repository-wide
  number is not this tool's to publish.
- **`changed` rows carry the same `state`/`from` as `summary`** — one row shape across the two tools
  that report a change set, so a rename is visible as a move and a deletion keeps its place with
  `symbols: 0`. A path with no node at all stays out of `changed` and into `unmatched_files`, where
  the reason is stated.
- **`totals.unresolved_material` and `payload.unresolved.buckets`** — the breakdown comes from the one row set
  `coverage.unresolved_edges` counted (the flat total is not repeated in the payload), and the material part is in `totals` because
  it is the part of the blast radius the indexer may simply have failed to see. An explicit change
  set that matched nothing reports zeros: it measured nothing, and an absent census would read as
  "nothing unresolved".
- **`gte` on the total, not `eq`** — the list is truncated *and* 321 call sites are unresolved. Two
  independent reasons for the total to be a lower bound; the envelope says so once.

---

## 7. `expand`

**Description:**

> Fetch more detail for one item from a previous result. Pass the id, qualified name or path exactly as
> it appeared. Infers what to expand from the item's kind and says which it chose.

### Parameters

**Example call** (`inputSchema.examples`): `{"target": "src/indexer/resolve.ts", "what": "outline"}`

| name | type | required | default | why |
|---|---|---|---|---|
| `target` | string | **required** | — | A single opaque handle copied verbatim from a prior payload. This is the whole reason the other tools can stay small: detail is addressable instead of pre-shipped. |
| `what` | enum `members`\|`edges`\|`source`\|`coverage`\|`outline` | optional | inferred from kind | Inference keeps the common case to one argument; explicit because sometimes you know. The chosen value is echoed in `payload.what` — inference is never silent. `outline` is the one value never inferred: it is a table of contents for a container whose default detail is already `members`, so the flatter shape has to be asked for by name. |
| `path` | string | optional | repo root | Repo-relative prefix with `search`'s rule (§5), applied to resolution: "the `Widget` under `tests/`" is a handle collision the agent can already meet and has no other way to express. Optional because an unprefixed target is the common case. |
| `range` | array\<integer> | optional | the node's whole extent | `[from, to]`, 1-based and inclusive. Only `what: "source"` reads it. A source view is priced in lines, so a caller that already knows which lines matter should not pay for the rest — and the tool should not grow a second window argument beside it. |
| `budget` | integer | optional | `2500` | Detail is by definition the expensive part, so a larger default than `summary`. |
| `repo` | string | optional | — | The tree the target is resolved in, when the handle came from this server's other tree (§1.3). |

Inference table (disclosed in the response, documented in the instructions):

| target kind | default `what` |
|---|---|
| `file`, `class` | `members` |
| `function`, `method` | `edges` |
| `folder` | `coverage` |
| anything else | none — `not_found` with a hint to pass `what` |

`outline` is never inferred (see the `what` row above). A bare numeric id is not an address: it is
answered `not_found` with a hint naming the `qn` form rather than reinterpreted as a name.

**The `range` clamp.** A source window is read inside the node's own extent, and nothing else:

- both ends clamp into the extent and `why` says so — `range 8-9999 clamped to the node's extent 1006-5859`;
- an inverted pair (`to < from`) selects no lines and says so — `range 8-5 is inverted, so no lines were selected` — rather than being silently reordered into a window the caller never asked for;
- a range that is not exactly two integers is ignored, with a note in `why`;
- none of these throws or returns `error`: a line the node does not occupy is a request this answer cannot honour, not a malformed call.

The effective window is echoed as `payload.window`, so there is one place to read what was returned,
and the clamp note lives in `why` (with any inference note, joined by `; `) rather than in a second field.

A target nothing answers for is `not_found` with `{ target, why, hint }`: the reason it could not be
resolved, and the address forms that would have been accepted. A folder prefix is answered only by
`what: "coverage"`, and the hint says so instead of returning an empty expansion.

A `what: "coverage"` answer scopes its payload to the prefix it was asked about, and not its
`totals.not_indexed_total`: that key is the repo-wide count read from the graph, the same number
`status` and `summary` publish for that generation (§1.1). The prefix's own count is
`coverage.skipped`, which is `Σ count` over `coverage.not_indexed` (§1.1) and is what the answer's
summary sentence prints — never `totals.not_indexed_total`. Read a folder's coverage as "what this
prefix never read", and `status` as "what the repository never read".

### Example output

```json
{
  "status": "ok",
  "summary": "members of GraphStore, showing 25 of 214.",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 530, "skipped": 0, "failed": 3, "unresolved_edges": 321 },
  "totals": { "members_total": 214, "total_relation": "gte" },
  "truncated": true,
  "truncation_reason": "budget",
  "next": "cur_9a02cc7b1e4f3a68",
  "payload": {
    "target": { "id": 1006, "qn": "src/graph.py::GraphStore", "kind": "class", "lines": [1006, 5859] },
    "what": "members",
    "why": "inferred: class -> members",
    "members": [
      { "id": 3211, "name": "resolve_bare_call_targets", "kind": "method", "lines": [3201, 3216], "degree": { "in": 2, "out": 15 } },
      { "id": 1108, "name": "_replace_file_data", "kind": "method", "lines": [1884, 1950], "degree": { "in": 1, "out": 9 } }
    ]
  }
}
```

### Example output — `what: "outline"`

```json
{
  "status": "ok",
  "summary": "outline of src/graph.py: 26.",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 530, "skipped": 0, "failed": 3, "unresolved_edges": 321 },
  "totals": { "members_total": 26, "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "target": { "id": 1003, "qn": "src/graph.py", "kind": "file", "lines": [1, 5859] },
    "what": "outline",
    "path": "src/graph.py",
    "members": [
      { "name": "parse_args", "kind": "function", "lines": [1, 40], "signature": "def parse_args(argv: list[str]) -> Args" },
      { "name": "GraphStore", "kind": "class", "lines": [1006, 5859], "signature": "class GraphStore" }
    ]
  }
}
```

The outline is the graph-only answer to "what does this container declare": `members` for a
class-like node, the file's own declarations for a file node, in the store's source order. Each
member carries `name`, `kind`, `lines` and `signature` so a caller can choose the next target without
opening the file; `signature` is `null` when the grammar gave none, which is not an empty signature.
The header keeps `path`, and `name` is the member's qualified name within that file — the `qn` after
the first `::`, so `Class.method` for a method. Feeding `{name, path}` back to `expand`
(`target: <name>, path: <file>`) or `trace` (`query: <name>, path: <file>`) resolves that member.

### Example output — `what: "source"` with `range`

```json
{
  "status": "ok",
  "summary": "lines 3201-3216 of src/graph.py.",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false, "stale_checked_at": "2026-11-17T14:02:00Z" },
  "coverage": { "complete": false, "indexed": 530, "skipped": 0, "failed": 3, "unresolved_edges": 321 },
  "totals": { "lines_total": 16, "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "target": { "id": 3211, "qn": "src/graph.py::GraphStore.resolve_bare_call_targets", "kind": "method", "lines": [3201, 3216] },
    "what": "source",
    "path": "src/graph.py",
    "source_drift": false,
    "window": [3201, 3216],
    "content": [ { "line": 3201, "text": "    def resolve_bare_call_targets(self) -> int:" } ]
  }
}
```

`source_drift: true` with `content: null` is the other source answer: the file's `sha256` no longer
matches the indexed row, so returning bytes would be returning a stale line the agent could quote as
current.

### Example output — `status: "ambiguous"`

```json
{
  "status": "ambiguous",
  "summary": "\"Widget\" matches 7 nodes, showing 1; pass the qn of the one you meant",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false },
  "coverage": { "complete": false, "indexed": 0, "skipped": 0, "failed": 0, "unresolved_edges": 0 },
  "totals": { "candidates_total": 7, "candidates_shown": 1, "total_relation": "gte" },
  "truncated": true,
  "truncation_reason": "budget",
  "payload": {
    "target": "Widget",
    "candidates": [
      { "id": 4102, "qn": "src/widgets.ts::Widget", "kind": "class", "file": "src/widgets.ts", "lines": [12, 88], "score": 0.9, "why": "exact name, 1 of 7 candidates", "next_call": { "tool": "expand", "target": "src/widgets.ts::Widget" } }
    ],
    "candidates_total": 7,
    "candidates_shown": 1,
    "hint": "pass the qn of the item you meant; expand never picks one of a tie"
  }
}
```

A tie is never answered with a guess. Both the payload and `totals` report `candidates_total` (the
full tie before the cap) and `candidates_shown` (the rows returned after the cap and budget cut).
The summary uses the same counts. Each returned candidate's `next_call` passes its `qn` as an
`expand` target, so the client does not have to reconstruct it from `file` and `lines`.

### Why this output

- **`what` echoed, `why` only when there is a note** — an inferred `what` carries its inference in `why`, so the
  model sees what it got. An explicit successful `what` omits `why`: restating the request adds nothing.
- **`target` block repeated in full** — the agent may be expanding an id it obtained several turns ago;
  restating `{qn, kind, lines}` removes the need for it to keep state and removes a whole class of
  mismatched-id bugs.
- **`degree` on members** — cheap, and it is how the agent picks which member to expand next instead of
  reading the file.
- **`source` exists but is not the default** — measured demand for source-in-payload was ~0. It stays
  available for the case where the agent genuinely wants 20 lines without a file read, but defaults
  point at structure. `range` is what makes it affordable when it is wanted, and the clamp rule above
  is what keeps a bad window an answer instead of an error.
- **`outline` is asked for, never inferred** — it is the cheapest way to choose the next target from a
  container (one row per declaration, with signature), and it stays explicit because inferring a
  flatter shape than `members` would hide the detail the caller did ask for.

---

## 8. `index` (repair tool, registered with the rest)

**Description:**

> Admin: force a full or fast index, or repair a broken one. Not for normal use — the server keeps the
> graph current automatically.

### Parameters

**Example call** (`inputSchema.examples`): `{"mode": "fast"}`

| name | type | required | default | why |
|---|---|---|---|---|
| `force` | boolean | optional | `false` | The only real need an agent has: "the graph looks wrong, rebuild it". |
| `mode` | enum `full`\|`fast` | optional | `full` | `fast` republishes only what changed instead of rebuilding from an empty stage — the cheaper first pass on a huge repository. |
| `repo` | string | optional | — | The tree to reindex; §1.3 orders the fallbacks when it is omitted. |

### Example output

```json
{
  "status": "ok",
  "summary": "Full index published: 539 file(s) parsed, 3 failed in 41.2s.",
  "read_status": { "generation": "g-9c02d1", "indexed_at": "2026-11-17T14:10:02Z", "stale": false, "stale_checked_at": "2026-11-17T14:10:02Z" },
  "coverage": null,
  "totals": { "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "mode": "full",
    "duration_ms": 41203,
    "previous_generation": "g-7f3a91",
    "files": { "scanned": 542, "parsed": 539, "failed": 3 },
    "outcome": "published"
  }
}
```

**Other outcomes** (`coverage` is `null` on every `index` answer; `totals` is `gte` on every `index` answer, because `index` makes no coverage claim):

```json
{
  "status": "ok",
  "summary": "Nothing to do: the graph already matches the working tree (542 files scanned).",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": false, "stale_checked_at": "2026-11-17T14:02:00Z" },
  "coverage": null,
  "totals": { "total_relation": "gte" },
  "truncated": false,
  "payload": {
    "mode": "full",
    "duration_ms": 812,
    "previous_generation": "g-7f3a91",
    "files": { "scanned": 542, "parsed": 0, "failed": 0 },
    "outcome": "nothing_to_do"
  }
}
```

```json
{
  "status": "error",
  "summary": "another indexer (pid 4242) is writing this graph",
  "read_status": { "generation": "g-7f3a91", "indexed_at": "2026-11-17T13:50:15Z", "stale": true, "stale_reason": "the index run did not publish; the live generation is unchanged", "stale_checked_at": "2026-11-17T14:02:00Z" },
  "coverage": null,
  "totals": { "total_relation": "gte" },
  "truncated": false,
  "error": { "code": "index_locked", "message": "another indexer (pid 4242) is writing this graph", "hint": "wait for it to finish and retry; the lock file is <lock path>", "retryable": true, "retry_after_ms": 1500 }
}
```

Wire notes for the examples above: `payload` keys are in the order `mode`, `duration_ms`, `previous_generation`,
`files`, `outcome`. `payload.files.skipped` is absent (not measured). `error` is absent on success and present
only on failure; `error.retryable` and `error.retry_after_ms` are absent unless set. Null `truncation_reason`,
`next` and `payload` are absent on the wire (§1.1), so the error example has no `payload` key. `error` for failures
other than `index_locked` is listed in "`index --json` outcomes" in §0.3. Keys `decisive` and `next_tools` are
never on the wire after cutover.


### Why this tool exists at all, and why it is a repair tool

The measured runs show indexing called **1 081 times** and failing **12.9 %** of the time — the worst
error rate of any real tool, for what is pure infrastructure. It stays in the protocol because *repair*
is a real need, registered with the rest of the seven; there is no profile that hides it. It is a repair
tool: under MCP, call it only when `status` reports no graph (`bootstrapping`) or when a valid graph needs a forced rebuild. It never bypasses an unreadable or wrong-tree database (§0.1). The instructions say: if the graph looks
wrong, call `status` and report — do not rebuild.

The output deliberately reports `previous_generation` and the full file accounting: after a rebuild the
only questions are "did it take" and "what did it still miss", `payload.outcome` and `read_status` answer the first; `status` answers the second, because `index` makes no coverage claim.

---

## 9. Budget defaults, and the argument for each

| Tool | Default budget | Rationale |
|---|---|---|
| `status` | 800 | fixed-size report; CRG's 800-token context tool stayed small |
| `summary(change)` | 1200 | hot path — 43 % of measured traffic |
| `summary(repo/area)` | 1200 (same) | cold scopes must not inflate the hot default |
| `summary(detail: "health")` | 2500 | five dependency chains and twenty-five orphan candidates at four fields a row do not fit the compact 1200 (`HEALTH_DEFAULT_BUDGET_TOKENS`); a `budget` the caller passed is never replaced |
| `trace` | 3200 | 2 hops of a dense symbol |
| `search` | 2000 | ~20 compact hits; `detail: "ranking"` adds score, degree, instability and flags per hit |
| `impact` | 2500 | capped dependents list |
| `expand` | 2500 | detail is where the bytes go, on purpose |

Ceiling: the server refuses `budget > 32000` with `error.code = "budget_too_large"` and a hint. That
ceiling is the installation's `budgets.max_tokens` in `<home>/config.json` (default 32000, and the
file can only lower it; `INDEXING-PIPELINE.md` §3.0), and `budgets.default_tokens` is only the
fallback for a handler that declares no default of its own — the seven per-tool defaults above are
manifests, not settings. An agent that wants 100 KB should page.

Floor: every answer has a smallest size — the nine required envelope fields, the coverage counts and a
continuation token — and a budget below it cannot be cut to fit. The server then refuses with
`budget_too_large` and a hint naming the floor in tokens, rather than answering with a payload several
times the allowance: a response that claims `truncated` while still over budget is worse than a
refusal, because the caller cannot tell the two cases apart. `trace` is the one exception: a budget
below a single neighbour returns a terminal page (`truncated: true`, no `next`) that names the
budget and points at `depth: 1`, since that is a smaller query rather than a smaller answer.

## 10. Total parameter surface

| Tool | required | optional | total |
|---|---|---|---|
| `status` | 0 | 4 | 4 |
| `trace` | 1 | 8 | 9 |
| `summary` | 0 | 7 | 7 |
| `search` | 1 | 6 | 7 |
| `impact` | 0 | 6 | 6 |
| `expand` | 1 | 5 | 6 |
| `index` | 0 | 3 | 3 |

The optional column includes the shared `repo` argument (§1.3), which every tool carries and no tool
defaults.

Every declared argument carries an enum or a description in the published `inputSchema`, and the seven
`example` exports the manifests carry are published as `inputSchema.examples` — §3, §5, §7 and §8
quote theirs in full.

**Seven tools, three required arguments in total.** For comparison: the two parents ship 47 tools and
CBM's `detect_changes` alone takes 9 optional arguments.

## 11. Anti-patterns this spec refuses, with the measurement

| Refused | Measured cost |
|---|---|
| A tool per output size (`detail_level`, `verbose`, `diagnostics`) | 13 of 30 CRG tools carry a `detail_level`; none is validated, so an unknown value silently means `standard` |
| `format: tree|json` | every CBM payload is a rendered table by default, so agents parse text that was meant for humans — the opposite failure from this spec's TOON default, which is the JSON data model in a cheaper spelling, not a drawing of it |
| `project` on every tool | 12.4 % of CBM calls were `list_projects` |
| Free-form query language | 0 calls vs 884 for a constrained enum |
| Source snippets in query payloads | `get_code_snippet` + `get_file_outline` ≈ 0 calls |
| `max_results` / `limit` / `offset` triples | replaced by `budget` + `cursor`; CRG's `max_results` has **no ceiling** on `query_graph_tool` |
| Silent grammar skips | CRG lists `xslt`/`liquid` as supported while both grammars fail to load |
| A bare `0` for "nothing found" | the reason the `total_relation` field exists |

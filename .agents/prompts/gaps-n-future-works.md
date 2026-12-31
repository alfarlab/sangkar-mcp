# Gaps and future works

Plan state and the open work. Entry point: [`AGENTS.md`](../../AGENTS.md).

## Current state and known gaps

[Semantic search](../../.ppm/semantic-search/plan.objective.md) is planned, not shipped. The first gate
compares trimmed Indonesian/English Model2Vec profiles with the full multilingual model before indexing changes.

`Sangkar WebUI` phase 1 is complete (11/11): standalone project API and frontend pages are wired.
The gate passed 1,075 Rust workspace tests (one ignored), 23 frontend tests and the Vite build.
`Sangkar WebUI` phase 2 is complete (14/14): the daemon hosts the dashboard on loopback and `sangkar telemetry` is retired. End-to-end browser verification is the 11-spec Playwright suite in `webui/e2e/dashboard.spec.js`, run by `ci.yml` (including the hostile-markup escape regression).

`tool-output-contract` is complete. The Phase 2 gate (`OUT-209`) passed: 1,035 workspace tests
passed, one ignored, and 60 golden comparisons matched with none skipped. No release was cut.
A separate isolated full index of the dirty cutover tree based on `47ab249` published `g-87925f`.
Its stored rows: 169 files, 4,485 nodes, 15,959 edges, 28,898 unresolved sites, and 264
`not_indexed` paths (SQLite `quick_check`: `ok`). The measurements below were re-taken at `g-fea9d1`
on 2026-12-05 from a fresh full index of this tree; that cutover index is a different generation and
is quoted only here.

One implementation: the nine-crate Rust workspace under `rust/`, shipped as two archives per release —
`sangkar-<version>-x86_64-unknown-linux-gnu.tar.gz` and `sangkar-<version>-x86_64-pc-windows-msvc.zip`, which
the root `install.sh` and `install.ps1` verify and install. The `rust-migration` plan is in its last phase —
`ppm plan_status` is the state, not this file. What the tree carries: `cargo test --workspace` (1,324 passed,
1 ignored, 78 suites), `cargo test -p sangkar-cli --test goldens` (60 goldens, 60 identical, none skipped),
`cargo test -p sangkar-boundary` (8 tests), and the packaging checks — `sh -n install.sh`,
`sh scripts/test-install.sh` (59 checks), the `install.ps1` parse check,
`pwsh -NoProfile -File scripts/test-install.ps1` (57 checks), and the local asset-shape build, whose
`tar -tzf` prints exactly `sangkar`.

Everything in this section, unless marked otherwise, was measured on this tree, not carried over from the
TypeScript implementation. The run:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release --manifest-path rust/Cargo.toml -p sangkar-cli
./rust/target/release/sangkar index --repo-root . --data-dir /tmp/gh-measure-mSehev --mode full
```

That published generation `g-fea9d1` from base commit `a3e536d` with the worktree dirty (the graph-health
diff), in 1 750 ms: **228 files** (184 rust, 31 javascript, 12 typescript, 1 python), **5 274 nodes**,
**19 603 edges** (9 933 `calls`, 5 046 `contains`, 2 714 `references`, 1 467 `tested_by`, 443 `imports`;
10 977 `extracted`, 8 626 `inferred`), **34 456 unresolved** call sites, **2 458 `not_indexed`** paths. Four
things the suite does **not** catch, each with the query that produced its numbers:

1. **`kind: "test"` is a name match, and only a name match.** `rust/crates/sangkar-index/src/extract/declare.rs:116-118`
   derives `is_test = is_test_file || reads_as_test` but hands `kind_of` only `reads_as_test`, so a test body
   with an ordinary name keeps its structural kind. This tree has **2 370** nodes with `is_test = 1` and only
   **70** with `kind = "test"`; **2 122** of the 2 370 are `function` (113 `class`, 65 `file`). Of the 70, 46 sit
   under a `tests/` directory and **24 do not** — `verb_spec`, `TestCensus`, `tests_census`, `spec_for`,
   `base_spec` — so the kind both under-fires under test paths and mis-fires outside them. Every payload that
   renders `kind` carries the mislabel; `search` cannot compensate, since its `kind` enum has five values and
   `test` is not one of them — the fact lives in `node.is_test`.
2. **`kind: "class"` counts declarations, and `kind: "method"` counts trait members.** **670** nodes are
   `class` — 649 Rust and 21 TypeScript. The Rust language row lists `struct_item`, `enum_item` and
   `trait_item` as its class types (`impl_item` deliberately is not one), so the 649 are structs, enums and
   traits — Rust has no `class` to count — and of the 21 TypeScript ones, 18 are interface/type aliases in
   `scripts/parity/`, one (`Session`) is the retired harness's own class, and two (`LayoutRequest`,
   `Quadtree`) sit under `webui/src/pages/sangkar/`. **64** nodes are `method`: the 53 Rust rows are trait
   method signatures — a trait is a class type, an `impl` block is not, so impl members come out as
   `function` — and the 11 TypeScript rows are members of those two webui classes (6 of `Session`, 5 of
   `Quadtree`). Nothing asserts the split: the census goldens pin the labels as they are, so a wrong one
   would have to be caught by reading this paragraph, not by a test.
3. **Binding recall is still the product bottleneck.** **34 456** unresolved call sites against **9 933**
   `calls` edges — 77.6 % of all 44 389 call sites, ≈3.5:1 — of which **19 113** are `material` (the narrow
   population that could be user-defined code). The census the payloads carry splits them: 17 555
   `receiver_type_unknown`, 10 251 `dynamic_property_call`, 3 604 `external_package`, 1 661 `builtin_stdlib`,
   1 378 `ambiguous`, 7 `internal_module`. `total_relation` is therefore `gte` almost everywhere: only **458**
   of 5 274 nodes have a test within two hops (222 at depth 1, 236 at depth 2) and **4 816** have none, so
   `test_gaps` lists unproven coverage beside absent coverage and cannot tell them apart. The Python tree
   measured after phase 2 (below) still leaves **20 078** unresolved sites against **4 267** `calls` edges —
   82.5 %, with 5 858 `receiver_type_unknown` and 2 797 `builtin_stdlib` — so the bottleneck persists even
   where receiver typing now binds annotated parameters and `self` attributes.
4. **Discovery walks a nested `target/` it cannot see the ignore rules for.** `ALWAYS_EXCLUDED` is
   `.git`, `node_modules`, `.sangkar`, `dist`, `vendor`, and the ignore rules come from the root `.gitignore`
   and `.sangkarignore` only — a crate's own `.gitignore` is not read. The two spike workspaces under
   `rust/spikes/` therefore have their 930 MB `target/` trees walked: **9** build-script outputs are indexed as
   real files (9 nodes, 14 unresolved rows) and **2 143** of the 2 458 `not_indexed` rows are under
   `rust/spikes/*/target/` (`.o`, `.rlib`, `.rmeta`, `.d`, `.json`, build-script stdout/stderr). The root
   `rust/target/` is pruned because the root `.gitignore` names it; a third-party crate's is not.

**Python recall and entry points, measured after `tool-response-efficiency` phase 2 (not this tree).** On
2026-12-24 the debug binary full-indexed `/home/ljosalfar-server/Documents/apps/labs/cognesia` (commit
`60ba2b7`, clean tree) into `/tmp/tre-measure`, publishing generation `g-a344fc`; nothing was written inside
the target tree (its `.sangkar` is absent). That tree has **681 files** (677 python, 4 javascript), **5 689
nodes**, **12 132 edges** (5 008 `contains`, 4 267 `calls`, 1 146 `references`, 946 `imports`, 631
`tested_by`, 134 `inherits`), **20 078 unresolved** call sites — 82.5 % of 24 345 call sites, ≈4.7:1 — of
which **7 676** are `material`. The unresolved census (recomputed at read time after the Python
stdlib-receiver fix, which moved 941 sites from `receiver_type_unknown` to `builtin_stdlib`): 7 171
`dynamic_property_call`, 5 858 `receiver_type_unknown`, 3 322 `external_package`, 2 797 `builtin_stdlib`, 930 `ambiguous`, 0
`internal_module`. **149** nodes have `is_entry = 1` and `reachable_count` set; `summary scope=repo` reports
the top 10 (`ENTRY_POINT_LIMIT`) and 3 flows (`FLOW_LIMIT`). The plan's earlier `cognesia-server` baseline
(18 350 nodes, 69 121 edges, 66 066 unresolved, 30 648 `receiver_type_unknown`, 0 entry points at `8b1cceb`)
is a different tree — `cognesia-server` is not on this machine — so the two are not a like-for-like delta.
Remaining gap: receiver typing binds annotated parameters and `self` attributes, yet 20 078 unresolved
sites remain (5 858 `receiver_type_unknown`, 7 171 `dynamic_property_call`) and entry detection is a
decorator-name match on `.py` files only.

**The graph-health columns, measured at the same generation.** The publish derives `ca`, `ce`, `scc_id` and
`in_cycle` over `('calls','imports','inherits','implements')`, and on this tree that subgraph is **10 376**
edges — 9 933 `calls` and 443 `imports`, with no `inherits` and no `implements` edge anywhere — landing on
**3 534** of the 5 274 nodes (`ca + ce > 0`). The census is **45 cycles** and **52 cycle nodes**: four
components hold more than one member (sizes 4, 3, 2 and 2, 11 nodes; the largest is still the four files
under `rust/crates/sangkar-cli/src/webui/` — `mcp.rs`, `service.rs`, `tools.rs`, `tree.rs`) and the other 41
are a single node with a `calls` edge to itself. The census and `circular_dependencies` count and list the
same population, so a self-loop is a component the list can show (last, because the order is by size). **852**
nodes are orphan candidates — `function`/`method`,
not a test, `ca = 0`, and not one of the six framework names. The predicate is 895 rows before the name
exclusion; that exclusion removes 43 (`new` 34, `main` 5, `run` 4), and a further 1 563 `function` rows read
`ca = 0` but are excluded as tests. **654** of the 670 `class` nodes carry `ca = 0` for a structural reason,
not an absence: the graph has no `instantiates` edge kind, `contains` is containment rather than dependency,
and a class is otherwise reached only as a `calls` operand. Only 16 classes have any coupling inbound at
all, and widening afferent coupling to `references` would rescue just 10 of the 654 (1.5 %). That is why
`summary`'s health block reports the count as `ref_classes` and not as dead code.

The hub threshold needs its distribution beside it. Over all 5 274 measured nodes `ca`'s p50 is **0**, p90
**4** and p99 **25** (nearest rank); over the 3 534 nodes with a measured coupling it is **1**, **6** and
**29**. So `HUB_MIN_FAN_IN = 25` sits at this graph's p99, not its p90, and with
`HUB_MAX_INSTABILITY = 0.30` it selects **55** nodes of which **53** are hubs (48 `function`, 5 `file`). The
`search` handler's comment and `.ppm/graph-health` recorded 25 as this repository's p90 and 47 hubs of
5 056 nodes; both halves were wrong, and the comment now carries the measurement above.

The queries behind every number above, against the database the run above publishes:

```sh
./rust/target/release/sangkar status --repo-root . --data-dir /tmp/gh-measure-mSehev --json --detail diagnostics
python3 - /tmp/gh-measure-mSehev <<'PY'
import sqlite3, sys
con = sqlite3.connect(f"file:{sys.argv[1]}/graph.db?mode=ro", uri=True)
q = lambda s, *a: con.execute(s, a).fetchall()
print(q("select language, count(*) from file group by 1 order by 2 desc"))            # the file rows
print(q("select count(*), (select count(*) from edge) from node"))                    # nodes, edges
print(q("select kind, count(*) from edge group by 1 order by 2 desc"))                # the edge split
print(q("select tier, count(*) from edge group by 1"))                               # extracted/inferred
print(q("select kind, is_test, count(*) from node group by 1,2 order by 1,2"))        # gaps 1 and 2
print(q("select count(*) from node n join file f on f.id=n.file_id "
        "where n.kind='test' and f.path like '%/tests/%'"))                           # gap 1, the split
print(q("select f.language, n.kind, count(*) from node n join file f on f.id=n.file_id "
        "where n.kind in ('class','method') group by 1,2 order by 1,2"))              # gap 2, by language
print(q("select tested_depth, count(*) from node_metrics group by 1"))                # gap 3
print(q("select reason, sum(path like '%/target/%'), count(*) from not_indexed group by 1"))  # gap 4
print(q("select count(*) from file where path like '%/target/%'"))                    # gap 4, the 9 files
print(q("select count(*) from unresolved u join file f on f.id=u.file_id "
        "where f.path like '%/target/%'"))                                            # gap 4, their 14 rows
print(q("""select
 (select count(*) from (select scc_id from node_metrics where in_cycle=1
   and scc_id is not null group by scc_id)) cycles,
 (select count(*) from node_metrics where in_cycle=1) cycle_nodes,
 (select count(*) from node_metrics m join node n on n.id=m.node_id
   where n.kind in ('function','method') and n.is_test=0 and m.ca=0
   and n.name not in ('main','index','init','setup','run','new')) orphans,
 (select count(*) from node_metrics where ca>0 or ce>0) coupling_nodes"""))           # the census
print(q("select size, count(*) from (select scc_id, count(*) size from node_metrics "
        "where scc_id in (select scc_id from node_metrics where in_cycle=1) group by 1) "
        "group by 1 order by 1"))                                                      # cycles by size
print(q("select m.scc_id, count(*), group_concat(n.name, ' -> ') from node_metrics m "
        "join node n on n.id=m.node_id where m.scc_id in (select scc_id from node_metrics "
        "where scc_id is not null group by 1 having count(*) > 1) group by 1"))        # multi-member
print(q("select count(*) from node n join node_metrics m on m.node_id=n.id "
        "where n.kind='function' and n.is_test=1 and m.ca=0"))                        # excluded as tests
for p in (0.5, 0.9, 0.99):                                                            # ca percentiles
    print(p, q("select min(ca) from (select ca, row_number() over (order by ca) rn, "
               "count(*) over () n from node_metrics) where rn >= cast(?*n as int)", p),
          q("select min(ca) from (select ca, row_number() over (order by ca) rn, "
            "count(*) over () n from node_metrics where ca>0 or ce>0) "
            "where rn >= cast(?*n as int)", p))
print(q("select count(*) from node_metrics where ca >= 25"))                         # the threshold
print(q("select count(*) from node_metrics where ca >= 25 "
        "and cast(ce as real)/(ca+ce) <= 0.30"))                                     # its hubs
print(q("select n.kind, count(*) from node_metrics m join node n on n.id=m.node_id "
        "where m.ca >= 25 and cast(m.ce as real)/(m.ca+m.ce) <= 0.30 group by 1"))   # hub kinds
print(q("select count(*) from node_metrics m join node n on n.id=m.node_id "
        "where n.kind='class' and m.ca=0"))                                          # ref_classes
print(q("select count(*) from node n join node_metrics m on m.node_id=n.id "
        "where n.kind='class' and m.ca=0 and exists (select 1 from edge e "
        "where e.dst_id=n.id and e.kind='references')"))                             # references would rescue
print(q("select n.name, count(*) from node n join node_metrics m on m.node_id=n.id "
        "where n.kind in ('function','method') and n.is_test=0 and m.ca=0 "
        "and n.name in ('main','index','init','setup','run','new') group by 1"))      # the excluded names
PY
```

`status --json --detail diagnostics` is where the unresolved census comes from (`payload.unresolved`:
`material` and the six buckets, with `coverage.unresolved_edges` the flat total the buckets sum to).
`entryPoints` is also empty on this tree's generation `g-fea9d1`, for a reason the suite pins rather than
catches: `node_metrics.is_entry` is **0** for all 5 274 nodes, so `summary`'s flows are empty and the census
goldens record agreement with the TypeScript build, not an ordering. On the Python tree measured after phase
2 (above), **149** nodes carry `is_entry = 1` with `reachable_count` set, and `summary scope=repo` reports
10 entry points and 3 flows, so entry points and flows are now populated for decorated Python handlers.

One grammar substitution is **measured**, not assumed, and it is the only allowance the Rust census golden
carries: `base.Deposit(amount)` at `rust/tests/parity/fixtures/polyglot/src/Account.cs:22`. The wasm
`tree-sitter-c_sharp.wasm` bundle parses `base` as the named node `base_expression`, which is in neither
`NAME_TYPES` nor `CHAIN_TYPES`, so `calleeSite` returns null and the TypeScript build recorded the site as
`dynamic` with `raw_target: "base.Deposit"`; `tree-sitter-c-sharp` 0.24.0 — the crate this binary links —
makes `base` an anonymous token, so the Rust name chain sees one identifier and records
`receiver_type_unknown` with `raw_target: "Deposit"`. One unresolved site moves bucket, which is why
`rust/tests/golden/census/polyglot.ts.json` names that grammar pair in `allowed_delta`: the delta table
prints `unresolved_by_kind.dynamic` 15 → 14 and `unresolved_by_kind.receiver_type_unknown` 8 → 9, both
allowed, with the 26-row total and every node, edge and per-language count equal.

```sh
cargo test --manifest-path rust/Cargo.toml -p sangkar-index --test census -- --nocapture
# polyglot: 92 keys compared, 0 differ | broken: 27 keys compared, 0 differ
```

There is no second per-language delta: `broken` has no allowed row, and the census compares the six ordered
row sequences (node ids, edge ids, FTS state rowids, entry-point ids, hotspots, duplicate-name ids), so a
grammar change that reorders anything fails rather than shifting a total.

## Future works

The four gaps above are the product work. Two items sit outside them:

1. **Two targets ship; three still do not.** Linux x86_64 and Windows x86_64 are the releases:
   `sangkar-<version>-x86_64-unknown-linux-gnu.tar.gz` and
   `sangkar-<version>-x86_64-pc-windows-msvc.zip`, each with its own installer — `install.sh` (systemd user
   unit) and `install.ps1` (`%LOCALAPPDATA%\Programs\sangkar\bin`, a `Sangkar` logon task through
   `schtasks.exe`) — and each refusing the other platform in one line. macOS, arm64, 32-bit and musl have no
   build. A third target is three pieces of packaging — a row in an installer's gate, a release asset, a job
   in `.github/workflows/release.yml` — plus whatever its platform does differently from the two now
   handled: liveness and file identity moved into `rust/crates/sangkar-core/src/platform.rs`, which asks
   `/proc/<pid>` on Linux and `OpenProcess`/`GetExitCodeProcess` on Windows for whether a pid is alive, and
   reads `ino()` on unix and the volume-serial/file-index fold on Windows for which file a path names.
   That crate is the one carrying `[target.'cfg(windows)'.dependencies] windows-sys`.

   **Two limits ship with Windows.** `MAX_PATH`: no long-path manifest is embedded, so a path past the
   Windows maximum is a limitation of the binary rather than of the tooling around it. And a publish cannot
   land while a SQLite reader holds `graph.db`: `rust/crates/sangkar-store/src/publish.rs` waits a 5 000 ms
   budget in 200 ms steps (`PUBLISH_RETRY_BUDGET_MS`, `PUBLISH_RETRY_STEP_MS`) on the share-mode rule only
   Windows has, and a reader that never lets go costs the publish that budget and then the failure — while
   the previous generation keeps serving, which is why the dashboard stays available through it. The unix
   arm has no sharing rule to wait out and cannot reach that loop.

   **Two gates are Linux-only by construction.** The Playwright suite boots a debug `sangkar daemon run` on
   isolated temp homes, so `webui/e2e/` stays on the `linux` job and the `windows` job runs the dashboard
   *unit* suite instead; the Rust goldens pin absolute `/tmp/...` fixture paths, so they are `#![cfg(unix)]`
   (the gates are listed in [`run-build.md`](run-build.md)) and `cargo test --workspace` on Windows is the
   portable set rather than a subset picked by hand.

   macOS and pre-2.35 glibc still install the last TypeScript build instead, `sangkar-mcp@0.6.0-beta.1`,
   which is on the npm registry and unmaintained.
2. **The capture harness cannot run again.** `scripts/parity/` is TypeScript that imported the deleted tree;
   the committed goldens under `rust/tests/golden/` are the only oracle. A payload that moves on purpose now
   moves its golden in the same commit, and the census test is what keeps the row ids and their order honest.
   Writing the replacement (a Rust capture that reads a fixture and writes a golden) is worth a task the day
   someone needs a new fixture.

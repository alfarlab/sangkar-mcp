# Using the graph: five rules, seven tools, every registered repository

The server serves every registered repository: pass `repo` to answer from another one. A bare name
must match one registered basename (`ambiguous` when two share it). A path (absolute, containing a
slash, or `.` or `..`) matches a registered checkout exactly, or a verified Git linked worktree of
one; it never falls back to a basename match, and never answers from another checkout's graph. Omit
`repo` and the working directory's repository, or the only registered one, is used. Anything else
fails with `not_found` and a hint listing the registry. A read never starts a watcher and never
indexes: the background daemon watches registered repositories and, without registering them, the
linked worktrees it derives from one. So an answer is only as fresh as its `read_status`
generation, and a checkout the daemon may still be building is not one to rebuild. Check before you
trust an answer.

Every answer carries `status`, `summary`, `read_status`, `coverage`, `totals`, `truncated`,
`truncation_reason`, `next` and `payload`; `impact` folds `summary`, `read_status` and `coverage`
into one `meta` object after `status` (`generation`, `stale`, `complete`, `indexed`, `skipped`,
`failed`, `unresolved_edges`) and keeps the remaining keys. The envelope `status` is the outcome: `ok`,
`ambiguous` (candidates listed), `not_found`, or `error` and `bootstrapping`, which carry an `error`
object. The tool `status` is different: it reports what is indexed. Keys absent on the wire mean
null or empty. A `not_indexed` row ending in `/` is a directory with `count` files: ask `status` with
`paths: [dir]` for the list.

## 1. Check freshness and coverage with `status`

Call `status` when freshness or coverage decides the claim. It takes `paths` (default: the
repository root) and reports the index for those paths. Read `read_status` for the generation and
`coverage` for what could not be indexed. On a checkout with no graph it reports the cold
`bootstrapping` state and builds nothing. Call it before you claim that nothing exists, and before
you trust an answer from a generation that is stale.

## 2. Start a task with `summary`

Call `summary` and let `scope` default to `change`. It gives changed files, changed symbols, a risk
score with its drivers, the largest blast radius and the tests that are missing, in a few hundred
tokens. For one directory or file, pass `scope: area` and the path as `target`: same envelope,
scoped to that subtree. A repository-wide summary (`scope: repo`) is a selection, not a census, so
do not infer an area from it.

## 3. Discover with `search`, then `trace` or `expand`

Without a name yet, call `search`. It ranks declarations by keyword and shows in and out degree,
which usually picks the symbol. Then call `trace` with one `query`: a bare name, a dotted name, a
file path or a `@decorator`. It returns callers, callees, implementers, importers and tests. On
`status: ambiguous`, take a candidate and query again with its dotted name or path. Use `expand` on
one id, qualified name or path, exactly as it appeared. Its detail follows the kind: `members` for a
file or class, `edges` for a function or method, `coverage` for a folder. `what: source` is for a
short span only.

## 4. Run `impact` before editing and before merging

`impact` defaults to the working-tree diff, so the common call takes no arguments. Run it before you
edit to see what you are about to break, and again before you merge to see what the reviewer should
check. `payload.impacted` groups rows by directory then file basename; each row names the symbol
after `::` (a `kind: "file"` row omits it) and omits defaults (`kind: "function"`, `hop: 1`,
`via: "calls"`, `tier: "extracted"`, `tested: false`), so non-default `hop`, `via`, `tier`,
`tested` and `entry_point: true` stand out. Follow a node with
`expand(target: <name>, path: <full file path>)` or `trace`. A `test_gaps` reason is a pointer, not a
verdict.

## 5. Continue truncated answers with `cursor`, never a bigger `budget`

Every tool has a `budget` sized for its job. When `truncated` is `true`, `truncation_reason` says
why: `budget`, `item_cap`, `depth` or `page`. `next` holds the cursor for the rest of the list;
pass it back as `cursor`. `totals` keeps the full count per list (`<list>_total`), so `calls_total: 2`
with one item shown means one of two. Raising `budget` to skip a follow-up call turns a small
question into a large answer.

## 6. `index` repairs the graph; it does not answer questions

Call `index` only when `status` says the graph is broken, then call `status` again. A read never
indexes: no query creates a graph or starts a watcher, so a checkout with none waits as
`bootstrapping`. When that checkout is a verified linked worktree of a watched repository, the
daemon builds it on its first pass; retry `status` on the explicit checkout (`repo`, or
`--repo-root`/`--data-dir`) instead of racing it with `index`. With no daemon running, fall back to
`sangkar index --repo-root <path> --no-register`, then verify what landed. An `index` answer reports
the run's own accounting in `payload.files`. Its top-level `coverage` is not graph coverage: it is
`null` after the wire cutover and `complete: false` before it. Read freshness and coverage from
`status`, not from `index`.

## Reading exactness

Judge an answer in this order:

- `payload.project.root`: the checkout you meant. A recorded root that moved is served, disclosed as
  `stale_reason: root_mismatch`; a graph belonging to a different checkout that still exists is
  refused as `wrong_project_db`.
- `read_status.stale`: `true` means the generation predates the working tree. Treat its
  relationships as old.
- `coverage.complete` and `coverage.unresolved_edges`: `false`, or any unresolved edge, means
  absences are not proven.
- `truncated`: `true` means the list is partial.
- `totals.total_relation`: `eq` is exact and appears only when the answer is fresh, complete,
  has no unresolved edges and is not truncated. `gte` is a lower bound: say "at least N".

Claim "none exists" only from `eq` with all of the above clean.

## Confirm in source

`search`, `trace` and `impact` name candidates. An empty or partial list does not prove absence.
Read the file with your own reader before you edit or claim. `trace` returns relationships, not
code.

## Do not

- **Do not read `total_relation: gte` as none.** It is a lower bound. Say at least N, and call
  `status` with the paths you care about before claiming nothing exists.
- **Do not claim absence from a stale or partial answer.** Check `read_status.stale` and
  `coverage.complete` first.
- **Do not act on a relationship before reading its source.** `trace`, `impact` and `search` name
  candidates, and an empty or partial list does not prove absence.
- **Do not use `trace` to read source.** Read files with your own reader; `expand` with
  `what: source` is for the twenty-line case, not a viewer.
- **Do not expect `repo` to work for an unregistered path.** Only a linked worktree of a registered
  checkout is served without registration. Add any other repository with `sangkar repo add <path>`,
  and the next answer can name it.
- **Do not use `index` as a query.** A rebuild is a repair.
- **Do not run `index` to hurry a linked worktree.** The daemon's first pass builds it; retry
  `status` on the explicit checkout instead, then verify what landed before you query it.

The surface is seven tools: `status`, `summary`, `trace`, `search`, `impact`, `expand` and `index`.

---
name: use-sangkar-mcp
description: Use Sangkar MCP or CLI before grep for code relationships — where X is used or called, what X calls or depends on, what breaks if X changes, what a diff touches, and which tests cover it. Use it to check claims that code is absent or unused, or to prepare a new Git linked worktree for queries.
license: MIT
compatibility: Requires the Sangkar MCP server or the sangkar CLI. Native builds support Linux x64 (glibc 2.35+) and Windows 10/11 x64. No native macOS build. Only the launcher shim requires Node.js 18+.
---

# Use Sangkar's code graph

Use the graph to find relationships. Read the original files before editing or making claims that the graph cannot verify.

## 1. Select the checkout and check its index

1. Target the checkout that contains the code you are working on. Keep the same target for every call.
   - **MCP:** Pass `repo` as the registered checkout's absolute path, its unique registered basename, or the absolute path of a linked worktree of a registered checkout. With no `repo`, the server uses its configured `--repo-root`, an exact match for its working directory, or the sole registered checkout, in that order. An explicit `repo` that cannot be resolved never falls back. Do not pass `project`.
   - **CLI:** Pass `--repo-root <path>` to target the checkout directly, even if it is not registered. Do not combine it with `--repo`; the latter takes precedence on queries.
2. Start with the query itself; every answer carries `read_status` and `coverage`, so a separate `status` call first is not needed. Check `read_status.stale: false` with no `stale_reason` on each answer. A graph that belongs to another checkout is refused as `wrong_project_db`, and a moved root is served with `stale_reason: "root_mismatch"`.
3. Call `status` only before claiming that something is absent or unused (see [Before claiming absence or a test gap](#before-claiming-absence-or-a-test-gap)), or when an answer reports `read_status.stale: true`, a `stale_reason`, or `bootstrapping`. Then verify `status: ok`, `payload.project.root` matches the intended checkout, and `coverage.complete: true` when the answer must be exact.
4. If the graph is missing or stale, follow [Prepare a missing or stale index](#prepare-a-missing-or-stale-index). For other failures, see [Handle errors](#4-handle-errors).

### Prepare a missing or stale index

A linked Git worktree has its own graph. Never copy, symlink, or query another checkout's index as a substitute. A read is answered only from the target checkout's own graph: it never starts a watcher, never indexes, and never falls back to a relative's graph. The daemon watches registered checkouts and, without registering them, the verified linked worktrees it derives from a watched checkout. On a checkout with no graph, `status` reports the cold `bootstrapping` state and builds nothing.

| Answer from any tool | Action |
|---|---|
| `status: bootstrapping` or `read_status.stale: true`, with a daemon-started watcher expected to publish or an index run known to be active | Retry `status` on that explicit checkout (`repo`, `--repo-root`, `--data-dir`) while the run finishes. Do not start `index` to hurry it: that duplicates the daemon's run, or meets its writer lock (`index_locked`). Honor `error.retry_after_ms` if present; the hint alone does not prove a watcher exists. |
| `status: bootstrapping` or `read_status.stale: true`, with no daemon or refresh expected | Run `index` for that checkout, then call `status` again. Use `index` for a missing graph, refresh, or repair, not for routine queries. |

With no daemon running or no automation, a temporary worktree still indexes manually: call MCP `index` with `{"repo":"<absolute worktree path>","register":false}`. If MCP cannot resolve it, use `--repo-root` on the CLI for both indexing and queries. Set `worktree` to the worktree's absolute path:

```sh
sangkar index --repo-root "$worktree" --no-register
sangkar status --repo-root "$worktree" --json
```

`register` defaults to `true`. Leave registration enabled only if the checkout should stay in the registry for daemon watching. After any run, call `status` on the same checkout and require `payload.project.root` to be that checkout, `read_status.stale: false` with no `stale_reason`, and `coverage.complete: true` for an exact answer; `totals.total_relation: "gte"` is a lower bound, not a count. If the graph remains unavailable or stale, read the source directly and state that graph verification was unavailable or not current.

## 2. Choose the tool for the task

Start with `summary` for an overview of the current changes. If the task already names a symbol, start with `trace`; if you only have a keyword, start with `search`. Some MCP clients prefix names, for example `sangkar_trace` or `mcp__sangkar__trace`.

| Goal | MCP call | Useful options |
|---|---|---|
| Check freshness or path coverage | `status` with `{"paths":["<path>"]}` | Omit `paths` for repository-wide status. Use `detail: "diagnostics"` for the test census and index diagnostics. |
| Summarize current changes | `summary` with `{}` | Default `scope: "change"` uses the working-tree diff. Set `base` to compare against another revision. |
| Inspect a file, directory, or repository | `summary` with `{"scope":"area","target":"<path>"}` or `{"scope":"repo"}` | Repository scope selects highlights; it is not a census. Use `detail: "health"` for cycle details and orphan candidates. |
| Find a declaration by keyword | `search` with `{"query":"<keyword>"}` | Filter by `kind` or repo-relative `path`. Use `detail: "ranking"` for scores and node degree. |
| Find callers, callees, or call chains | `trace` with `{"query":"<symbol>"}` | Accepts a name, dotted name, file path, or `@decorator`. Narrow with `kinds` or `path`; set `direction` to `in`, `out`, or `all` (default). |
| Assess what a change can reach | `impact` with `{"paths":["<path>"]}` or `{}` | Use `paths` before editing planned files; omit it to analyze the working-tree diff. Recheck before merging with `base` or `paths` covering the full change. Review dependents, entry points, risk drivers, and candidate test gaps. |
| Inspect one result | `expand` with `{"target":"<id, qualified name, or path>"}` | Copy the handle from the result. Default detail depends on its kind: `members`, `edges`, or `coverage`. Request `outline` explicitly. For a short source excerpt, use `what: "source"` with an inclusive, 1-based `range: [from, to]`. For full files, use a file reader. |
| Build or repair an index | `index` | `mode: "full"` rebuilds (default); `"fast"` updates incrementally. See [index preparation](#prepare-a-missing-or-stale-index) before running it. |

For `trace` and `impact`, `depth` defaults to 2 and accepts 1–4 hops. Start shallow and follow only the branches you need.

## 3. Interpret the response

The envelope wraps the result in `payload`. MCP and CLI use TOON by default; CLI `--json` gives structured output. Read the envelope before interpreting the payload.

| Field | How to use it |
|---|---|
| `status` | `ok` means the tool ran, not that the result is complete. `ambiguous` lists candidates. `not_found` means the tool did not resolve the requested target. `error` and `bootstrapping` carry an `error` object with the cause and recovery hints. |
| `read_status` | Check `stale` on each result. When `true`, treat the relationships as historical; refresh before making claims about the current checkout. |
| `coverage` | Inspect `complete`, `skipped`, `failed`, `not_indexed`, and `unresolved_edges`. `index` reports its run, not graph coverage; use `status` for coverage. |
| `totals.total_relation` | `eq` marks an exact count within scope. `gte` marks a lower bound; say “at least N,” not “exactly N.” |
| `truncated`, `truncation_reason`, `next` | Check what was cut. A non-null `next` can continue the same query. A depth cutoff limits the walk, even if no cursor is available. |

### Before claiming absence or a test gap

1. Call `status` with `paths` for the scope of the claim. Include every relevant subtree; checking only a declaration's file cannot rule out callers elsewhere.
2. Require `read_status.stale: false`, `coverage.complete: true`, `coverage.unresolved_edges: 0`, and `truncated: false` for both the coverage check and the relevant query. Require `totals.total_relation: eq` and a relevant zero count before claiming there are no matches. Neither `gte` with a zero count nor `status: not_found` alone proves absence. Check any near misses.
3. If the graph cannot prove the claim, check source directly and report the verified scope. `test_gaps`, `tested: false`, and `coverage.tests.nodes: 0` describe what the graph found, not proof that no test covers the code.

### Continue partial results

- Start with the default `budget`. For `summary`, `search`, `trace`, and `impact`, pass a non-null `next` unchanged as `cursor`. Keep the same checkout and arguments, including any custom `budget`. Stop when you have enough evidence.
- `status` and `expand` do not accept `cursor`. If you cannot page a partial result, narrow the query or use `expand` on one handle. For a depth cutoff, follow the branch you need with `trace`.

## 4. Handle errors

| Outcome | Action |
|---|---|
| `status: ambiguous` | Use a listed ID or qualified name if the tool accepts it. Otherwise narrow with `path` or, for `trace`, `kinds`. Use `search` if you need more candidates. Do not repeat the same query unchanged. |
| `status: not_found` | Check the target spelling, scope, and near misses. Apply the absence checks before ruling anything out. |
| `error.code: not_found` or `ambiguous` during repository selection | Check the registry hint. Use the intended checkout's exact path. If MCP cannot resolve that path, use CLI `--repo-root`. |
| `bootstrapping` or `index_locked` | Follow the index preparation steps. For a writer lock, wait for that run to finish; do not start another index run in a loop. |
| `cursor_invalid`, `cursor_expired`, or `cursor_mismatch` | Drop the cursor and restart at the first page. |
| `budget_too_large` | Remove the custom `budget`. Page or narrow the query. |
| `wrong_project_db` | Check `--repo-root` and `--data-dir`. Use the intended checkout's own graph; do not retry unchanged. A recorded root that no longer exists is served instead, with `read_status.stale_reason: "root_mismatch"` and lower-bound (`gte`) totals. |
| `schema_too_new` or `unsupported_filesystem` | Report the error message and hint. Use source inspection if the graph is unavailable. |
| `internal` | Retry once if the response marks it retryable. Otherwise report the error and inspect source directly. |

## 5. Use the CLI without MCP

Use `sangkar <tool> ... --repo-root <path> --json` for the same query tools. Repeat array flags such as `--paths src/a.rs --paths src/b.rs`. Run `sangkar <tool> --help` to see supported flags.

```sh
sangkar status --repo-root "$worktree" --paths src --json
sangkar trace 'File.rename' --repo-root "$worktree" --direction in --depth 1 --json
sangkar impact --repo-root "$worktree" --paths src/file.rs --json
```

- **Queries:** Exit `0` for `ok`, `ambiguous`, or `not_found`; `1` for `error` or `bootstrapping`; `2` for a usage refusal. For a missing or empty graph, plain `status` prints a message and exits `0`; `status --json` returns `bootstrapping` and exits `1`.
- **Indexing:** Exit `0` for a publish, `1` for a failed run, `2` for no changes (or a usage refusal), `75` for a writer lock. Use `index --json` for the run envelope; progress goes to stderr.
- **Watching:** `sangkar repo add <path>` registers a checkout. `sangkar daemon start` starts watching registered checkouts and the verified linked worktrees it derives from them. Neither is an MCP tool, and no query starts a watcher or runs a worker.

See the [agent setup guide](https://github.com/Alfar-Lab/sangkar-mcp/blob/main/agent/README.md) to install the skill and configure MCP.

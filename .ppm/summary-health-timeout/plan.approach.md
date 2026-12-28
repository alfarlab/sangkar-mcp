## Current state

- [`Health::of`](../../rust/crates/sangkar-tools/src/summary/handler.rs) calls `cycles(5)` only for detail. [WebUI health](../../rust/crates/sangkar-cli/src/webui/health.rs) uses the same store method.
- [`CYCLES_SQL`](../../rust/crates/sangkar-store/src/read/health.rs) is identical in `v0.13.0-beta.3` and `v0.14.0-beta.1`, both with `libsqlite3-sys` 0.40.0. SQLite 3.54.1 chooses `CO-ROUTINE comp` with `SCAN comp` inside the outer node loop, recalculating grouping and ranking repeatedly.
- On a local graph with ~18.4k nodes, normal summary finished in 0.28 s; detail and the standalone original cycle query exceeded a 4 s cutoff. Materialized cycle SQL completed in ~20 ms; that figure is for SQL only.
- A disposable 1,000-node fixture (one pair, one self-loop, 997 acyclic singleton SCCs) gave 36,045,076 VM instructions before and 52,112 after on bundled SQLite, returning three member rows both times. A 1,000,000-step cap gives ample headroom without preserving the regression.

## Design

- Change only `WITH comp AS (` to `WITH comp AS MATERIALIZED (` in production SQL. Add a short comment explaining why: do not rerun the ranked list for each node in the join. Keep filters and order unchanged.
- Unit-test the production constant from its own module so the VM counter can be read directly after consuming the statement. Existing integration tests pin the public ordering and payload. Do not expose SQL or add runtime instrumentation solely for this test.

## Phases

### phase_0: Bound cycle-list query work

TASK-001 adds the red/green work guard and materializes the CTE. TASK-002 checks the result contract at the store and shared consumers after the fix is integrated.

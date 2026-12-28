## Objective

Stop `summary --detail health` from recomputing the ranked cycle list for every node. Keep the existing cycle results and fix the shared read used by the WebUI health drawer too.

## Scope

- In: materialize the ranked `comp` CTE in `CYCLES_SQL`; add a deterministic work-bound regression test; verify store, summary, and WebUI health parity.
- Out: schema changes, new indexes, reindexing, SQLite upgrades, payload or golden changes, and optimization of other health reads.

## Sources

- [Cycle query](../../rust/crates/sangkar-store/src/read/health.rs)
- [Summary health contract](../../docs/my-product/TOOLS-SPEC.md#summary)
- [Current cycle-list tests](../../rust/crates/sangkar-store/tests/read_health.rs)
- [WebUI health parity](../../rust/crates/sangkar-cli/tests/webui_api.rs)

## Done when

- The same test fails on the original query and passes with materialization: a 1,000-node graph returns the expected cycles in under 1,000,000 SQLite VM instructions. No wall-clock assertions.
- Existing store assertions preserve component cap, tiebreak, member order, and self-loops. Summary detail and WebUI still agree without golden changes.
- From `rust/`, `cargo test --locked -j 1 -p sangkar-cli --test webui_api health_routes_agree_with_the_tool_answers -- --exact --test-threads=1` passes after the focused store and summary checks.

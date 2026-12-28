## Risks

- Materialization removes repeated grouping but still groups the entire metrics table once and joins members. If real larger graphs still miss the budget, measure before separately considering `in_cycle = 1` pushdown; do not bundle it with this fix.
- VM instruction counts can change with bundled SQLite upgrades. Assert a generous upper bound on an isolated seed, not exact opcode counts, planner text, or elapsed time. Keep the cap tied to demonstrated red/green separation.
- The local graph reproduces the failure mechanism, not the reporter's exact latency. Other `detail: health` work (including the class count) remains unchanged.

## Open questions

- None blocking. Reporter-graph end-to-end timing is optional follow-up if a read-only snapshot is available; not a test prerequisite.

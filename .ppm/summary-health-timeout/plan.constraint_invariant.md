## Invariants

- Keep `cycles(&Conn, i64) -> Result<Vec<CycleRow>, AppError>`, bound parameters, prepared cache, error mapping, and row folding unchanged.
- Preserve selection predicate, component counts, descending size, smallest member ID tiebreak, member order by `qn`, full membership, and self-loops. `LIMIT ?1` caps components, not member rows.
- No schema, index, publish, dependency, API, budget, response, golden, or dashboard changes. No DB migration or reindex required for users already on the supported schema.

## Verification environment

- Run from the repo's `rust/` directory for pinned Rust 1.100.0. In a stripped shell, prepend `$HOME/.cargo/bin` to `PATH`. Cargo metadata confirmed the three test targets. Bundled SQLite 3.54.1 supports `AS MATERIALIZED`.
- The new regression uses a migrated in-memory SQLite connection and a synthetic fixture created in TASK-001. Existing integration suites create their own temporary DBs and Git fixtures. No live DB, registration, watcher, or daemon operations are needed or allowed.
- Before compiling, check host CPU/RAM once per run as required by the harness. Run one job/test thread at a time, at low priority, capped at 120 seconds per command. If gated or timed out, report the exact check as unverified instead of removing it.

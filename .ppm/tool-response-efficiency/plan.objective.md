## Objective

Fix the seven tool-capability and response-efficiency findings measured against a live 1 235-file Python graph
(`cognesia-server`, generation `g-f07a43`) so every tool spends its budget on answer rows, not on noise, and so
Python graphs resolve method callers and entry points. Agents pay fewer tokens per call and get usable `eq`
claims more often.

## Scope

In:

1. Budget order: `coverage.not_indexed` trimmed before payload lists; `not_indexed` grouped per directory with a `count`.
2. `trace` lists only unresolved rows inside the symbol's line span; Python stdlib receivers (`re.compile`, `json.loads`) bucket as `builtin_stdlib`.
3. Envelope omits empty fields (`truncation_reason`, `next`, `payload` when null; `coverage.not_indexed` when empty); cursor shrinks from ~300 to ~100 chars.
4. `trace` item rows drop the duplicate `file` column; `expand outline` members carry a short `name`, accepted back by `expand`/`trace` with `path`.
5. `search` collapses the `module` + `file` duplicate a Python file emits.
6. Python: decorator-based entry points (`is_entry`, `reachable_count`) and receiver typing from parameter annotations and `self` attributes.
7. One freshness verdict (`check_freshness`) for every tool's `read_status`; repo-scope `skipped` equals `not_indexed_total`.

Out: new tools, schema migrations, new dependencies, non-Python receiver inference, a real type checker, the
`tools/list` descriptions.

## Sources

- Findings and evidence: this plan's `plan.approach.md` `## Current state`.
- Contracts: [TOOLS-SPEC.md](../../docs/my-product/TOOLS-SPEC.md), [DESIGN.md](../../docs/my-product/DESIGN.md), [INSTRUCTIONS.md](../../rust/crates/sangkar-core/assets/INSTRUCTIONS.md).
- Rules: [rules.md](../../.agents/prompts/rules.md), [run-build.md](../../.agents/prompts/run-build.md), [test-map.md](../../.agents/prompts/test-map.md), [gaps-n-future-works.md](../../.agents/prompts/gaps-n-future-works.md).

## Done when

- Every phase's closing task passes the definition of done:
  `cargo fmt --manifest-path rust/Cargo.toml --all --check && cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings && cargo test --manifest-path rust/Cargo.toml --workspace && cargo test --manifest-path rust/Cargo.toml -p sangkar-cli --test goldens`, plus `npm --prefix webui test`.
- Every intentional wire change is pinned by a reviewed recapture (`SANGKAR_PARITY_CAPTURE_DIR`), never a hand edit.
- `TOOLS-SPEC.md`, `DESIGN.md`, `INSTRUCTIONS.md` (with its byte pin) describe the shipped behaviour.
- `gaps-n-future-works.md` carries re-measured binding-recall and entry-point numbers from a fresh index of this tree.

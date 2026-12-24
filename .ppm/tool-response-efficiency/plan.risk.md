## Risks

- **Golden churn.** Wire omission touches all 60 goldens. Mitigation: one recapture task per phase, `git diff` reviewed pointer by pointer against the phase's intended moves; read probes stay strict.
- **Clients reading `null`.** A consumer testing `=== null` breaks when a key is absent. Mitigation: webui reads `envelope.next` by truthiness and `truncation_reason ?? …` (checked); `npm --prefix webui test` runs in every closing task.
- **Cursor vectors.** `rust/tests/vectors/cursor_vectors.json` was produced by the retired TypeScript script; bound-repo tokens change. Mitigation: regenerate from the Rust signer inside `cursor_interop.rs`'s documented path and keep the unbound vectors byte-identical (signing is unchanged).
- **Old cursors.** Cursors minted before the change fail verification. Acceptable: cursors are generation-bound and short-lived; the refusal is the existing `cursor` error.
- **Repo-hash collision.** 64-bit prefix; the HMAC still binds the body. Negligible.
- **Grouping hides a needed path.** Mitigation: a scope path naming the file itself is never grouped (its prefix is the file); `status paths=[dir]` lists every file.
- **Entry-point false positives** (`@cache.get`-style decorators). Mitigation: Python only, fixed callee-name set, `ponytail:` comment naming the upgrade (framework import check).
- **Receiver typing mis-binds** (shadowed names, `Optional[T]`, generics). Mitigation: unwrap only `Optional[T]` / `T | None` and a bare dotted name; anything else stays unresolved; binding tier stays `inferred`.
- **Full workspace test time** may exceed the 120 s per-command limit. Mitigation: run per crate (`-p`) in sequence; ask the user for a longer timeout if one suite alone exceeds it.

## Open questions

- None blocking. The user chose cursor + omit empty fields, short outline names accepted back, and finding 6 as the last phase of this plan.

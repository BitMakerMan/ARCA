# SESSION-001 — Trust contract, canonical content root and signing primitives

**Status:** Planned — not started

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md` and `../target-architecture.md` §2, §3, §6
  before changing anything.
- Confirm D1–D39 against `src/archive.rs`, `src/metainfo/canonical.rs`,
  `src/metainfo/persist.rs`, `src/import.rs`, `src/hf.rs`, `src/sharing/{policy,manager}.rs`,
  `src/sharing/runtime/provider.rs`, `src/runner.rs`, `src/server.rs` and `src/config.rs`; record
  deviations in this note and update the relevant spec document (including the RSA-4096 deviation
  from `RELEASE.md` Ed25519 wording).
- Implement the canonical content-root primitive and golden-vector tests first; then add the
  RustCrypto `rsa` RSA-4096 RSA-PSS/SHA-256 primitives with fixed 32-byte salt, the small custom
  canonical JSON writer (D31), PKCS#8 PEM/SPKI DER key formats and `rsa4096:<sha256-spki>` key-id
  with domain separation (`arca.lock.v1`, `arca.arcalink.v1`), excluding target (D6).
- Add the streaming verification helper and old-lock compatibility fixtures; do not add policy
  enforcement, quarantine integration, runner/UI changes, DHT announce or rate-limit work.
- Confirm launch-gate enforcement points (config + runtime guard, D37), mode names (D26),
  trust-keys schema (D33) and public serving semantics (D34), and record where validation/start
  paths will check them for Session 003.

## Objective

Execute plan Session 001: confirm the trust contract against the current code and implement
deterministic content-root, canonical-JSON and RSA-4096 signature primitives behind offline tests,
without changing existing sharing behavior or schemas.

## Plan tasks attempted

- [ ] Confirm D1–D39 against the current code; record any deviation.
- [ ] Add canonical content-root derivation and golden vectors (single, multi, unicode, empty, git header-only root).
- [ ] Add RustCrypto `rsa` RSA-4096 RSA-PSS/SHA-256 (fixed 32-byte salt), key-id/key-file rules, custom canonical JSON writer and sign/verify primitives with tests.
- [ ] Add streaming bounded-memory verification helper and old-lock compatibility fixtures.
- [ ] Confirm launch-gate enforcement points, mode names, trust-keys schema and serving semantics.
- [ ] Update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and this note.

## Changes

- None yet.

## Verification

- Not run yet.

## Decisions and deviations

- None yet.

## Blockers / failures

- None yet.

## Open questions

- None; all pending decisions were resolved in the 2026-12-24 decision pass (D1–D39), including
  fixed 32-byte RSA-PSS salt and the custom canonical JSON writer. Confirm crate/parameter wiring
  against the chosen crate during this session and record any deviation.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: not yet checked (expected no)
- A new protocol feature added: not yet checked (expected no)
- Untrusted-peer or wide sharing enabled by default or launch gate weakened: not yet checked (expected no)
- Private key/secret/address/content/unbounded identifier leaked: not yet checked (expected no)
- Verification after use instead of before: not yet checked (expected no)
- Failed verification silently re-baselined or deleted source: not yet checked (expected no)
- Heavy/flaky test added to fast PR CI loop: not yet checked (expected no)
- Interop/network claim without recorded evidence: not yet checked (expected no)
- Finding left untriaged: not yet checked (expected no)
- Protocol/archive/public-plane behavior changed instead of additive: not yet checked (expected no)

## Next task

Session 001 task 1: confirm D1–D39 against the current code.

## Session metadata

- Branch:
- Commit:
- Date:
- Session note created by: specification scaffolding (2026-12-24)

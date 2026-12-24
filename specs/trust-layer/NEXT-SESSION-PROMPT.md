# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 2, 3 and 6
5. `specs/trust-layer/plan.md` Session 001
6. `RELEASE.md` Phase 2 (Arca Trust) and Phase 3 entry criteria
7. `SECURITY.md` and `docs/SHARING.md` sharing/security warnings

Then execute **Session 001 — Trust contract, canonical content root and signing primitives**.

## Goal

Confirm the trust contract against the current code and implement deterministic content-root,
canonical-JSON and RSA-4096 signature primitives behind tests, without changing existing sharing
behavior or schemas.

## Tasks

- Confirm D1–D39 against:
  - `src/archive.rs` manifest/lock schema 1;
  - `src/metainfo/canonical.rs` canonical layout/path normalization;
  - `src/metainfo/persist.rs::verify_item`;
  - `src/import.rs` and `src/hf.rs` current quarantine behavior;
  - `src/sharing/{policy,manager}.rs`, `src/sharing/runtime/provider.rs`;
  - `src/runner.rs`, `src/server.rs`, `src/config.rs`.
  Record any deviation, including the RSA-4096 deviation from `RELEASE.md` Ed25519 wording.
- Implement canonical content-root derivation with a versioned domain prefix and deterministic
  sorted `(path, size, sha256)` entries; add golden-vector tests (single file, multi-file, unicode
  path, empty file, empty git header-only root per D32).
- Add RustCrypto `rsa` (RSA-4096, RSA-PSS/SHA-256 with fixed 32-byte salt) compatible with the
  current offline build; confirm PKCS#8 PEM private-key format/permissions, SPKI DER public key,
  `rsa4096:` + SHA-256(SPKI) key id and base64 signature encoding (D25); no private key in
  logs/archive/metrics.
- Implement the small custom canonical JSON writer (D31: sorted keys, compact UTF-8, deterministic
  escaping, strings/ints/arrays/objects only, no floats/duplicates, no new canonicalization crate)
  and sign/verify primitives with domain separation (`arca.lock.v1`, `arca.arcalink.v1`), target
  excluded (D6), round-trip, tamper-failure and golden-byte-vector tests.
- Add a streaming, bounded-memory file verification helper for later sessions and old-lock
  compatibility fixtures.
- Confirm the launch-gate enforcement points (config validation + runtime guard, D37), policy mode
  names (D26), trust-keys schema (D33) and public serving semantics (D34); record where
  validation/start paths will check them.
- Update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and the session note
  (`sessions/SESSION-001.md`).

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not add policy enforcement, quarantine rename/audit, runner/UI changes, DHT announce or rate-limit
  work in Session 001.
- Do not add `.arcalink` network fetch/public route; first-cut ingestion is manual local file/CLI
  only (D36).
- Do not change existing command semantics or public-plane routes.
- Do not enable untrusted-peer/wide sharing or short-circuit the launch gate.
- Do not store private keys in the archive, logs, metrics, config backups or git.
- Run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets`
  before declaring the session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

Content-root, canonical-JSON and RSA-4096 signature golden vectors pass offline tests; existing
archives still load; no sharing behavior changed; the session note records evidence, deviations,
compatibility check and next task.

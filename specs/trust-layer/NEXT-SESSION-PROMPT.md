# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 2.2, 2.3 and 6
5. `specs/trust-layer/plan.md` Session 002
6. `specs/trust-layer/sessions/SESSION-001.md`
7. Relevant source: `src/trust/*`, `src/archive.rs`, `src/metainfo/canonical.rs`,
   `src/metainfo/persist.rs`, `src/server.rs`, `src/config.rs`, `src/import.rs`, `src/runner.rs`

Then execute **Session 002 — Signed lock sidecars, `.arcalink` and trust CLI**.

## Goal

Sign a complete verified item, write the additive trust sidecar under `00_meta/trust/items/<id>.json`,
produce and validate `.arcalink`, and verify them against the current lock/files/content root without
touching manifest schema 1 or lock schema 1.

## Existing Session 001 primitives

`src/trust/` is implemented and tested:

- `content_root::{from_entries, ContentRoot, EMPTY_CONTENT_ROOT_HEX, CONTENT_ROOT_DOMAIN_PREFIX}`
- `verify::{hash_file_streaming, resolve_item_root, verify_item_files, verify_item_content_root,
  READ_BUFFER_BYTES}`
- `canonical_json::{JsonValue, to_canonical_bytes, write_canonical}`
- `crypto::{SigningKey, PublicKey, SigningDomain, signing_input, RSA_KEY_BITS, RSA_PSS_SALT_LEN,
  KEY_ID_PREFIX, SIGNATURE_ALGORITHM, LOCK_SIGNING_DOMAIN_PREFIX, ARCALINK_SIGNING_DOMAIN_PREFIX}`

Use `SigningDomain::Lock` for lock sidecars and `SigningDomain::ArcLink` for `.arcalink`. Keep any
new payload construction based on the typed canonical writer (no new canonicalization crate).

## Tasks

- Add sidecar write/read under `00_meta/trust/items/<safe-id>.json` atomically on writable volumes
  only; read-only volumes refuse writes.
- Define the exact signed payload fields binding item id, source/revision, total bytes, file
  list/hashes, content root, publisher key id and timestamp, excluding target (D6); unknown or
  missing fields fail closed. Follow `target-architecture.md` §2.2.
- Add additive CLI commands: RSA-4096 key generation/export (public), sign item, verify trust status,
  inspect status; all outputs redact private keys; private keys stay outside the archive with 0600 on
  Unix where written.
- Produce and validate `.arcalink` JSON using canonical JSON + RSA-PSS/SHA-256 (D31/D5); manual
  local file/CLI ingestion only (D36); round-trip, unknown-field tolerance, malformed/mismatch
  rejection, and no-secret/machine-local-path leakage tests.
- Verify a signed item matches current lock/files/content root; mismatch, extra/missing file,
  changed hash and changed revision fail; relocating target still verifies (target excluded).
- Keep `arcad verify --hash` semantics unchanged; add trust status alongside it.
- Add old-lock/old-archive compatibility fixtures and deterministic golden vectors.
- Update docs for the actually implemented commands/format; update progress/plan/prompt/note.

## Notes from Session 001 follow-up

D31 now permits JSON booleans (alongside strings/integers/arrays/objects; still no floats/null), and
`JsonValue::Bool`/`JsonValue::boolean` is implemented with tests, so `.arcalink` `gated` stays a
boolean. Lock sidecar payloads contain no booleans.

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not add policy modes/enforcement, quarantine rename/audit, runner/UI changes, DHT announce or
  rate-limit work in Session 002.
- Do not add `.arcalink` network fetch/public route; first-cut ingestion is manual local file/CLI
  only (D36).
- Do not change existing command semantics or public-plane routes.
- Do not store private keys in the archive, logs, metrics, config backups or git.
- Run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets` before declaring the
  session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

A complete item can be signed and verified, `.arcalink` round-trips, tampered items fail, old
archives are unaffected, and no lock/manifest schema changed; the session note records evidence,
deviations, compatibility check and next task.

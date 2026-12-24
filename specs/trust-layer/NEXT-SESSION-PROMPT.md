# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 3, 4, 5, 7.1 and 10
5. `specs/trust-layer/plan.md` Session 003
6. `specs/trust-layer/sessions/SESSION-002.md`
7. Relevant source: `src/trust/*`, `src/config.rs`, `src/engine.rs`, `src/server.rs`,
   `src/import.rs`, `src/runner.rs`, `src/main.rs`, `src/sharing/manager.rs`,
   `src/sharing/runtime/*`, `src/metainfo/persist.rs`, `src/hooks`/existing CLI patterns

Then execute **Session 003 — Trust policy, verification before use and quarantine**.

## Goal

Enforce the additive trust policy at consumer boundaries and isolate failed verification without
breaking local archives or existing command semantics.

## Existing Session 002 primitives

`src/trust/` now provides, in addition to the Session 001 content-root/canonical-JSON/crypto
primitives:

- `sidecar::{build_lock_sidecar, sign_item, write_lock_sidecar, read_lock_sidecar,
  lock_sidecar_path, verify_lock_item, verify_lock_sidecar_signature, verify_sidecar_against_lock,
  lock_trust_status, TrustState, TrustStatus, LockSidecar, LockPayload, PayloadFile}`
- `arcalink::{build_arcalink, build_arcalink_for_item, parse_arcalink, read_arcalink_file,
  write_arcalink_file, verify_arcalink, verify_arcalink_for_item, validate_arcalink, ArcLink,
  ArcLinkDetails}` — local file/CLI only (D36)
- Sidecars live at `00_meta/trust/items/<safe-id>.json`, are written atomically on writable volumes
  only, exclude target from the signed payload (D6), and have strict unknown-field rejection.
  `.arcalink` ignores unknown fields as specified in §2.3.
- Signatures store only `publisher.key_id`; verification currently takes an explicit public key.
  Session 003 adds the trusted-key records in `config/trust-keys.toml` and `[trust]` policy.
- `TrustState` currently covers `unsigned`, `signed` (payload matches but no key check),
  `verified`, `mismatch`, `invalid`; Session 003 adds `trusted`/`revoked`/`quarantined` policy states
  where needed and must keep D19 (never label hash-only integrity as verified).

## Tasks

- Add additive `[trust]` config (modes `local_only`, `lan_trusted`, `strict`, `keys_file`,
  quarantine/enforcement flags, optional `max_signature_age_secs`/`require_current_revision` per
  D35) and versioned `config/trust-keys.toml` (`schema = 1`, `[[keys]]`, `[[revoked]]`, D33); old
  configs load unchanged with `local_only`.
- Implement policy evaluation with structured reasons (unsigned, unknown key, revoked key,
  signature mismatch, content mismatch, malformed descriptor, quarantine) and fail-closed defaults.
- Enforce verification before use at: seed start, completed swarm download publication, runner pull
  install, untrusted import/update, and public serving; implement `local_only` vs `lan_trusted`/
  `strict` public visibility (`404`/hidden in stricter modes; quarantined/revoked blocked in all
  modes; admin retains visibility, D34).
- Implement quarantine as same-volume atomic rename `<target>.trust-bad-<stamp>` plus append-only
  audit record; on read-only/full volume record audit and block without moving/deleting (D27); test
  collisions, restored files, no silent re-baseline, no accidental serving.
- Keep local unsigned reading/verification compatible; do not mark unsigned items verified.
- Add launch-gate enforcement in config validation and runtime start paths (D37): block
  wide/untrusted discovery for untrusted peers while the gate is closed; preserve explicit
  static/private LAN pilot path.
- Tests for each mode (allow/block/deny), old archive compatibility, quarantine recovery,
  structured errors and public/admin access boundaries.
- Update docs/progress/plan/prompt/note.

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not enable untrusted-peer/wide sharing by default or weaken the launch gate.
- Do not add DHT announce wiring, rate-limit/proxy work, seed server, tracker, relay/hole punching,
  v2/hybrid, anonymity transport, UI redesign or key rotation/revocation workflow beyond policy
  records (those belong to Sessions 004–007).
- Do not change existing command semantics or public-plane routes in `local_only`; stricter modes
  intentionally hide unsigned/untrusted public routes per D34.
- Do not store private keys in archives, logs, metrics, config backups or git.
- Run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets` before declaring the
  session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

Trust policy decides allow/deny consistently at every listed boundary; failed verification is
quarantined and audited; default mode keeps existing local behavior and blocks untrusted peers; the
session note records evidence, deviations, compatibility check and next task.

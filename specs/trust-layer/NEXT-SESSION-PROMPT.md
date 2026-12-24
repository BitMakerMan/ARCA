# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 2, 3, 5, 6, 9 and 10
5. `specs/trust-layer/plan.md` Session 004
6. `specs/trust-layer/sessions/SESSION-003.md`
7. Relevant source: `src/trust/*` (especially `policy.rs`, `quarantine.rs`, `enforce.rs`,
   `sidecar.rs`, `arcalink.rs`), `src/config.rs`, `src/engine.rs`, `src/server.rs`,
   `src/import.rs`, `src/runner.rs`, `src/main.rs`, `src/sharing/manager.rs`,
   `src/sharing/runtime/*`, `src/metainfo/persist.rs`

Then execute **Session 004 — Key lifecycle, rotation, revocation and tamper matrix**.

## Goal

Make publisher key changes operationally safe and prove the tamper/replay matrix on top of the
Session 003 policy/quarantine/enforcement primitives.

## Existing Session 003 primitives

- `[trust]` in `arca.toml` with `mode` (`local_only` default, `lan_trusted`, `strict`), `keys_file`
  (relative to config dir; default resolves to `config/trust-keys.toml` in the portable layout),
  `quarantine`, `require_for_sharing`/`require_for_runner` (default false for `local_only`
  compatibility; strict modes always enforce), optional `max_signature_age_secs` (0/absent = no
  cutoff) and `require_current_revision`.
- Versioned `trust-keys.toml` (`schema = 1`): `[[keys]]` with `key_id`, base64 SPKI DER `public_key`
  (RSA-4096, key id must match SHA-256), optional `name`, required `scopes`
  (`seeding`/`runner`/`import`); `[[revoked]]` with `key_id`, RFC3339 `effective`, `reason`.
  Revocations are active when `effective <= now`.
- `TrustPolicy` structured outcomes/reasons (`trusted`, `unsigned`, `unknown_key`, `revoked_key`,
  `signature_mismatch`, `content_mismatch`, `malformed_descriptor`, `quarantined`,
  `freshness_stale`, `revision_mismatch`, `scope_mismatch`), legacy `local_only` compatibility and
  D19 (never label hash-only integrity verified).
- Enforcement at seeding start, completed swarm download publication before lock write, runner
  install, import/engine update and public serving; D34 visibility (strict modes hide
  unsigned/untrusted public routes, quarantined/revoked blocked every mode, admin sees all).
- Quarantine `state/trust-state.json` + append-only `state/trust-audit.jsonl`, same-volume rename
  `<target>.trust-bad-<stamp>` with fallback block/audit, explicit recovery
  (`arcad trust recover <id> [--restore]`, admin `POST /api/admin/trust/recover`).
- Basic launch gate: wide requires explicit `trust.mode = "strict"`; public DNS/DHT discovery blocked
  under `local_only`; static/private LAN pilot path preserved.

## Tasks

- Implement key rotation with overlapping trusted keys and explicit retirement; verification accepts
  both during the overlap and fails after retirement per policy.
- Implement revocation records with effective metadata; revoked signatures fail closed for new
  verification and are surfaced in status; document re-signing flow.
- Add explicit recovery procedures (lost key, compromised key, quarantine inspection/restore) as
  CLI/admin actions and documented runbook.
- Ensure key files, backups and `.arcalink` never leak private material; test redaction and
  permission checks (Unix mode; Windows guidance).
- Build the tamper matrix: modified file, reordered file list, truncated lock/descriptor, wrong key,
  revoked key, replay of an older signed lock, malicious path, missing signature, unknown mode,
  malformed JSON; include optional `max_signature_age`/current-revision freshness cases (D35) and
  target-relocation cases (D6).
- Add bounded verification/checkpoint behavior for large items and tests for streaming memory
  bounds.
- Update docs/progress/plan/prompt/note.

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not enable untrusted-peer/wide sharing by default or weaken the launch gate.
- Do not add DHT announce wiring, rate-limit/proxy work, seed server, tracker, relay/hole punching,
  v2/hybrid, anonymity transport, UI redesign, dependency audit or discovery metrics (Sessions
  005–007).
- Do not store private keys in archives, logs, metrics, config backups or git.
- Keep old configs without `[trust]` loading with `local_only`; preserve existing tests and the
  documented `require_for_*` default deviation unless intentionally changed and recorded.
- Run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets` before declaring the
  session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

Rotation and revocation work end to end with tests; the full tamper matrix passes; recovery is
documented and tested offline; the session note records evidence, deviations, compatibility check
and next task.

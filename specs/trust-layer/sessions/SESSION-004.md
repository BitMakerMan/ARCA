# SESSION-004 — Key lifecycle, rotation, revocation and tamper matrix

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md`
  §7–10, `../plan.md` Session 005 and this note before changing anything.
- Session 004 added key lifecycle management (`src/trust/lifecycle.rs`, `trust key
  list/add/revoke/retire`, admin `/trust/keys/{add,revoke,retire}`), optional
  `not_after` retirement on `[[keys]]`, `retired_key` policy reason, key lifecycle
  state in admin trust status, structured policy lines in `trust verify`/`inspect`,
  lifecycle/sign audit events, the tamper matrix and bounded streaming test.
- Session 005 is next: launch-gate/counts checks, dependency advisory triage,
  exposure/rate-limit posture and counts-only discovery metrics. Do not implement
  Session 006 DHT announce/seed readiness or Session 007 UI/web/release-gate work.
- Keep `require_for_sharing`/`require_for_runner` defaults false in `local_only`
  unless deliberately tightening with a documented compatibility/deviation record.
- Re-run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets`; update
  `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and write
  `sessions/SESSION-005.md`.

## Objective

Execute plan Session 004: make publisher key changes operationally safe with
overlapping trusted keys and explicit retirement/revocation, add lifecycle CLI/admin
actions and recovery runbook/audit, prove the full tamper/replay matrix and keep
large-item verification bounded-memory. Build on S001–S003 without rewriting policy
enforcement, changing schema 1, or adding Sessions 005–007 features.

## Plan tasks attempted

- [x] Implement key rotation with overlapping trusted keys and explicit retirement;
      verification accepts both during the overlap and fails after retirement per
      policy.
- [x] Implement revocation records with effective metadata; revoked signatures fail
      closed for new verification and are surfaced in status; document re-signing
      flow.
- [x] Add explicit recovery procedures (lost key, compromised key, quarantine
      inspection/restore) as CLI/admin actions and documented runbook.
- [x] Ensure key files, backups and `.arcalink` never leak private material; test
      redaction and permission checks (Unix mode; Windows guidance).
- [x] Build the tamper matrix: modified file, reordered file list, truncated
      lock/descriptor, wrong key, revoked key, retired/expired key, replay of an
      older signed lock, malicious path, missing signature, unknown mode, malformed
      JSON; include optional `max_signature_age`/current-revision freshness cases
      (D35) and target-relocation cases (D6).
- [x] Add bounded verification/checkpoint behavior for large items and tests for
      streaming memory bounds.
- [x] Update docs/progress/plan/prompt/note.

## Changes

- `src/trust/policy.rs` — added optional strict RFC3339 `not_after` on `[[keys]]`
  records, `RetiredKey`/`retired_key` structured reason (fails closed and requires
  quarantine), `KeyLifecycleState`/`KeyLifecycleEntry` with active/overlap/retired/
  revoked/scheduled states, `TrustKeys::active_key_count`/`lifecycle_entries`/
  `key_state`, reusable keys-file read/validate model, and `evaluate_arcalink` for
  revoked/retired/scope/freshness/wrong-key/malformed `.arcalink` policy checks.
  Preserved existing sidecar/remote/legacy semantics while checking retirement after
  revocation and before use.
- `src/trust/lifecycle.rs` (new) — atomic public-only keys-file mutations (`add_key`,
  `revoke_key`, `retire_key`, `list_keys`), strict timestamp/scope/duplicate
  validation, preservation of existing keys/revocations, rejection of malformed or
  private-key content without rewriting, canonical TOML rewrite, temp-file cleanup,
  and offline tests for overlap/retirement/revocation/atomicity/validation.
- `src/trust/quarantine.rs` — added `append_lifecycle_audit` reusing
  `state/trust-audit.jsonl` for key lifecycle and sign/re-sign events.
- `src/trust/verify.rs` — factored streaming hashing through an observer helper and
  added a 3 MiB bounded-streaming test proving 64 KiB chunks, content-root match,
  tamper detection and `READ_BUFFER_BYTES`.
- `src/trust/mod.rs` — registered/exported lifecycle, key lifecycle state and
  lifecycle audit helpers; added a shared second RSA-4096 test key.
- `src/trust/arcalink.rs` — extended descriptor tamper test for truncated JSON,
  changed file path and unsafe `../` path.
- `src/main.rs` — added `trust key list/add/revoke/retire` (with `--keys-file`,
  integration fallback state-dir), sign/re-sign audit, structured policy lines in
  `trust verify`/`trust inspect` with fail-closed revoked/retired/strict denials,
  key lifecycle state in inspect, and CLI parse tests.
- `src/admin.rs` — extended `GET /api/admin/trust` with key lifecycle entries/counts
  and added additive `POST /api/admin/trust/keys/{add,revoke,retire}` audited actions.
- `docs/CLI.md`, `docs/CONFIGURATION.md`, `docs/SHARING.md`, `SECURITY.md` —
  documented rotation/overlap/retirement/revocation, re-sign flow, lost/compromised
  key recovery, quarantine restore, new commands/endpoints, audit, private key
  permissions/backup boundary, bounded verification checkpoint decision and explicit
  no-external-audit/RSA-4096-boundary statements.
- `specs/trust-layer/{README.md,progress.md,plan.md,NEXT-SESSION-PROMPT.md}` and this
  note — Session 004 bookkeeping and Session 005 prompt.

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 754 passed, 0 failed,
  0 ignored (7.47 s); main unittests 757 passed, 0 failed, 0 ignored (6.05 s);
  offline with shared RSA-4096 test keys.
- Focused development run: `cargo test --lib trust::` → 71 passed, 0 failed
  (8.19 s) before final bookkeeping.

## Decisions and deviations

- **Retirement field:** added optional `not_after` (strict RFC3339) on `[[keys]]`
  as an additive field because the existing `[[revoked]] effective` timestamp is
  semantically revocation/compromise and should not be overloaded with planned
  retirement. Scheduled retirement via `not_after` yields `scheduled_retirement`
  until effective and then structured `retired_key`; `[[revoked]] effective` keeps
  future `scheduled_revocation` then `revoked_key`. Out-of-range/invalid timestamps
  fail loading; missing keys files behave as in S003.
- **Retired keys fail closed:** `RetiredKey` is treated like `RevokedKey` for
  blocking/quarantine and new verification (still surfaced separately), so an
  expired/retired key cannot silently remain accepted. Operators can recover and
  re-sign explicitly; future-dated retirement keeps both overlapping keys accepted.
- **No persisted checkpoint format:** full cross-process resumable hashing was not
  implemented. SHA-256 midstate is not serialized by the current path and a
  persisted hash checkpoint could bypass verification if untrusted. Verification
  remains bounded-memory (64 KiB read buffer), idempotent and restartable at item
  level; the decision is documented in `docs/CONFIGURATION.md` and is not claimed
  as an implemented checkpoint format.
- **Keys file rewrite:** lifecycle mutations validate existing content first, reject
  malformed/private content without touching it, then atomically rewrite canonical
  TOML preserving all existing key/revocation records. TOML comments/formatting are
  not preserved by the rewrite (records and semantics are).
- **Keys-file recovery path:** `--keys-file` lets lifecycle commands inspect/repair
  a keys file even when `arca.toml` cannot load because the keys file is corrupt;
  in that fallback audit uses `<config-dir>/state`.
- **Admin/CLI exit semantics:** `trust verify` still requires `--public-key` to reach
  `verified`, but now also prints policy outcome and fails closed for blocked
  policy outcomes (revoked/retired/quarantined) and strict-mode denials. Existing
  local-only unsigned flows and explicit-key verification remain compatible.
- **No external audit claim:** docs state the trust boundary is RSA-4096 key
  material and its permissions (Unix 0600 / Windows ACL), not an external audit;
  no OS keyring/HSM/passphrase vault added.

## Blockers / failures

- None. Initial compile issues (audit detail string lifetimes, typed large-file size
  literal, CLI `cli` scope in key subcommand dispatch) were fixed; clippy and full
  tests are clean.

## Open questions

- None blocking Session 005. Session 005 should decide dependency advisory tooling
  availability offline and the exact bounded global rate-limit metrics/labels
  without leaking addresses/ids.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs`
  untouched; sidecars/keys fields are additive and old locks/manifests unchanged.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed
  server) added: no — no transport/protocol/discovery feature added.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no —
  defaults and launch-gate checks unchanged; S004 only tightens retired/revoked
  handling and adds lifecycle tooling.
- Private key, secret, peer address, file content or unbounded identifier leaked
  into logs, metrics, status, `.arcalink` or artifacts: no — keys-file writes are
  public-only and reject private material; CLI/admin inspect outputs/diagnostics use
  key ids/states/reasons only; tests assert absence of private PEM in keys file,
  sidecars and `.arcalink`; private key file permission test remains.
- Verification happened after seeding/downloading/serving/installing instead of
  before use: no — existing S003 enforcement points unchanged; retirement/revocation
  checks happen during policy evaluation before use.
- A failed verification was silently re-baselined or deleted the only source: no —
  lifecycle writes touch only the keys policy file; retirement/recovery remain
  explicit/audited; quarantine/lock/manifest behavior unchanged.
- A heavy or flaky test was added to the fast PR CI loop: no — all new tests are
  offline/local; the 3 MiB streaming test is bounded and full suite runs in seconds.
- An interop or network claim was made without a recorded version/artifact/command:
  no — no network or interop claims; all tests offline.
- A finding was left untriaged: no — fmt/clippy/tests clean.
- A fix changed existing protocol/archive/public-plane behavior instead of being
  additive: no — old configs/commands/schema 1 remain working; changes are additive
  fields/commands/routes/audit events and fail-closed policy checks.

## Next task

Session 005, task 1: confirm and enforce the launch gate in config validation and
start paths (D37), then run/record dependency advisory triage (D14), exposure/rate
limits (D38) and counts-only discovery observability (D16).

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (uncommitted working tree as requested)
- Date: 2026-12-24
- Session note created by: opencode (Session 004 implementation)

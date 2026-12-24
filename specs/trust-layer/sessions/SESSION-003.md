# SESSION-003 — Trust policy, verification before use and quarantine

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md` §3–5/§7.1/§10,
  `../plan.md` Session 004 and `sessions/SESSION-003.md` before changing anything.
- Session 003 added `[trust]`/`trust-keys.toml`, structured `TrustPolicy` evaluation, boundary
  enforcement (seeding, swarm completion, runner, import/update, serving), quarantine/audit state and
  the basic launch gate. Session 004 builds key lifecycle/rotation/revocation and the tamper matrix on
  these records; policy revocation records already fail closed when `effective <= now`.
- Reuse `src/trust/policy.rs` (`TrustPolicy`, `TrustMode`, `TrustScope`, `PolicyOutcome`,
  `PolicyReason`, `TrustKeys`), `src/trust/quarantine.rs` (`TrustStore`, audit events,
  `quarantine_item`, `recover_item`) and `src/trust/enforce.rs` (`TrustContext`, `enforce_lock*`,
  `evaluate_public_item`). Do not duplicate key parsing or policy reasons.
- Public visibility is enforced per request in `src/server.rs` (`item_public`); admin endpoints keep
  the unfiltered index plus additive `GET /api/admin/trust` and `POST /api/admin/trust/recover`.
  `.arcalink` ingestion is still CLI/local only; runner pulls use the additive `trust.sidecar` field
  on `/api/items/{id}` for visible items.
- Record any new deviations in `progress.md` and the Session 004 note. Keep `require_for_sharing`/
  `require_for_runner` defaults false in `local_only` unless you deliberately tighten with a
  documented compatibility/deviation record.
- Re-run `cargo fmt --all`, `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`
  and `cargo test --all-targets`; update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and write
  `sessions/SESSION-004.md`.

## Objective

Execute plan Session 003: additive `[trust]` configuration and versioned keys file, structured policy
evaluation, verification before use at all listed consumer boundaries, D34 public serving visibility
with admin visibility retained, D27 quarantine + audit with fallback, D37 basic launch-gate
enforcement and offline tests while preserving existing tests and schema 1.

## Plan tasks attempted

- [x] Add additive `[trust]` config (modes `local_only`, `lan_trusted`, `strict`, `keys_file`,
      quarantine/enforcement flags, optional `max_signature_age_secs`/`require_current_revision` per
      D35) and versioned `config/trust-keys.toml` (`schema = 1`, `[[keys]]` with validated base64
      SPKI DER and matching `key_id`, `[[revoked]]`, D33); old configs load unchanged with
      `local_only`.
- [x] Implement policy evaluation with structured reasons (unsigned, unknown key, revoked key,
      signature mismatch, content mismatch, malformed descriptor, quarantine) and fail-closed
      defaults.
- [x] Enforce verification before use at: seed start, completed swarm download publication, runner
      pull install, untrusted import/update, and public serving; implement `local_only` vs
      `lan_trusted`/`strict` public visibility (`404`/hidden in stricter modes; quarantined/revoked
      blocked in all modes; admin retains visibility, D34).
- [x] Implement quarantine as same-volume atomic rename `<target>.trust-bad-<stamp>` plus append-only
      audit record; on read-only/full volume record audit and block without moving/deleting (D27);
      test collisions, restored files, no silent re-baseline, no accidental serving.
- [x] Keep local unsigned reading/verification compatible; do not mark unsigned items verified.
- [x] Add launch-gate enforcement in config validation and runtime start paths (D37): block
      wide/untrusted discovery for untrusted peers while the gate is closed; preserve explicit
      static/private LAN pilot path.
- [x] Tests for each mode (allow/block/deny), old archive compatibility, quarantine recovery,
      structured errors and public/admin access boundaries.
- [x] Update docs/progress/plan/prompt/note.

## Changes

- `src/config.rs` — added `TrustConfig` (`mode`, `keys_file`, `quarantine`,
  `require_for_sharing`, `require_for_runner`, `max_signature_age_secs`, `require_current_revision`)
  with `default` old-config compatibility, relative `keys_file` resolution from the configuration
  directory (default `trust-keys.toml` -> `config/trust-keys.toml` in portable layout), mode
  normalization/validation, keys-file validation through `TrustPolicy`, and launch-gate validation
  (wide requires explicit `trust.mode = strict`; public DNS seed/DHT blocked when sharing is enabled
  under `local_only`).
- `src/trust/policy.rs` (new) — `TrustMode`, `TrustScope`, `PolicyReason`, `PolicyOutcome`,
  `TrustDenied`, versioned `trust-keys.toml` loader (`schema = 1`, base64 SPKI DER RSA-4096
  validation, key-id SHA-256 match, scopes, revocations, private-material rejection), structured
  sidecar/remote policy evaluation (unsigned, unknown/revoked key, scope, scope mismatch, freshness,
  signature, revision, content, malformed, quarantine), current-revision and age checks, and a
  local-only legacy mode.
- `src/trust/quarantine.rs` (new) — persistent `state/trust-state.json` schema 1, append-only
  `state/trust-audit.jsonl` events (item id, reason, key id, content root, timestamp, target,
  destination, volume, detail), same-volume atomic rename `<target>.trust-bad-<stamp>` with
  collision suffixes, read-only/disabled/rename-failure fallback block+audit with files left in
  place, idempotent repeat quarantine, explicit recovery with optional restore, audit loader.
- `src/trust/enforce.rs` (new) — `TrustContext`, `enforce_lock`/`enforce_lock_with_policy`,
  `enforce_outcome`, denial/audit helpers, read-only public evaluation and visibility decision.
- `src/trust/mod.rs` — registered/re-exported policy/quarantine/enforce modules and added shared
  test helpers for base64 keys file fixtures.
- `src/sharing/runtime/{mod.rs,driver.rs,orchestrator.rs,tests.rs}` — optional `TrustContext` on
  session/provisional requests; `DownloadFinalizer` verifies trust (Import scope) after existing
  file verification and before clearing `.incomplete`/writing the lock; tests cover strict denial
  without a lock and strict signed completion; existing runtime literals updated with `trust: None`.
- `src/sharing/manager.rs` — seeding start enforces trust with disk content verification and
  quarantine/audit; download start rejects persistently blocked items; passes trust context to
  runtime requests; launch-gate runtime guard for wide; live discovery endpoints skipped while the
  gate is closed (static peers preserved); tests for strict trusted/tampered seeding, unsigned
  denial, quarantine persistence across restart and wide gate denial; reachability fixture signed
  and configured with explicit strict trust; static manager fixtures disable DHT.
- `src/runner.rs` — optional `trust_policy`/`trust_state_dir` on `PullOptions`, additive
  `trust.sidecar` on remote item, verification before writing blobs/manifest, structured denial and
  optional audit, report fields `trust_state`, `trust_reason`, `publisher_key_id`; strict trusted and
  unsigned denial tests.
- `src/import.rs` — evaluates prospective lock/trust sidecar (including signed source-archive
  sidecar inheritance and preservation) before copying/writing; strict unsigned import denied;
  update with changed content/no new valid signature fails closed without changing lock/sidecar/
  files; signed source archive import succeeds; existing `.bad-*` quarantine behavior unchanged.
- `src/engine.rs`, `src/ollama.rs` — upstream HF/git/Ollama download/update paths enforce trust
  before writing the lock; strict unsigned engine download test; Ollama downloads receive optional
  `Config` to apply policy.
- `src/server.rs` — public visibility filtering for `/api/catalog` (with filtered totals/volume
  counts), `/api/items/{id}`, `/api/docs/{id}`, `/files/...`, `/zip/{id}`, HF resolve/tree/refs/
  paths-info and OCI routes; additive `trust.sidecar` on visible item detail for runner; admin
  index remains unfiltered; tests for strict public hiding/admin visibility and local-only
  quarantined blocking.
- `src/admin.rs` — additive `GET /api/admin/trust` policy/quarantine view and
  `POST /api/admin/trust/recover`; `status` includes additive `trust` summary.
- `src/main.rs` — `runner pull` loads `[trust]` from the config when present; additive
  `trust quarantine list` and `trust recover <ID> [--restore]` CLI.
- `docs/CONFIGURATION.md`, `docs/CLI.md`, `docs/SHARING.md`, `SECURITY.md` — documented implemented
  trust config/keys schema/modes, boundary enforcement, public visibility, quarantine/audit/
  recovery, launch gate and runner behavior; no S007 UI/release-gate claims.
- `specs/trust-layer/{README.md,progress.md,plan.md,NEXT-SESSION-PROMPT.md}` and this note —
  Session 003 bookkeeping and Session 004 prompt.

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 744 passed, 0 failed, 0 ignored
  (5.07 s); main unittests 746 passed, 0 failed, 0 ignored (5.81 s); offline with the shared
  RSA-4096 test key.
- Focused development runs: `cargo test --lib trust::` 61 passed; new focused server/runner/import/
  manager/runtime/engine/config tests passed; full suite green before bookkeeping.

## Decisions and deviations

- **`require_for_sharing` / `require_for_runner` defaults:** default `false` (not the `true` shown
  in the target-architecture sample) so configurations without `[trust]` preserve D26 `local_only`
  legacy local/static unsigned flows and existing sharing/runner tests. In `lan_trusted`/`strict`
  signatures are always required; setting either flag `true` also requires the corresponding
  signature in `local_only`. Recorded as the compatibility deviation requested by the spec/task.
- **Default keys path:** `keys_file` defaults to `trust-keys.toml` and is resolved relative to the
  configuration directory like volumes/state, so the portable layout (`config/arca.toml`) resolves
  to `config/trust-keys.toml`; docs state this explicitly.
- **Mode semantics:** `local_only` allows unsigned/unknown-key local/static flows unless a
  signature/integrity failure, revocation or persistent quarantine is present; `lan_trusted` and
  `strict` require a valid trusted signature. Serving visibility accepts any trusted key with a
  non-empty scope; `seeding`, `runner` and `import` scopes are checked at their explicit boundaries.
  Unsigned/unknown-key/scope denials are hidden/denied but not moved to quarantine; integrity/
  provenance failures (revoked, signature, content, malformed, freshness, revision) are quarantined
  or blocked+audited. Public routes never mutate volumes/state; they hide blocked/untrusted items
  with `404` while admin sees the full archive.
- **Revocation effective:** a revocation applies when `effective <= now`; future-dated records are
  loaded/validated but not yet active, and all reasons are required. Full revocation/rotation workflow
  remains Session 004.
- **Swarm publication scope:** completed swarm download publication uses the `import` scope; engine
  upstream download/update uses `import`; seeding start uses `seeding`; runner install uses `runner`.
- **Quarantine rename target:** quarantine renames the item target directory in place to
  `<target>.trust-bad-<stamp>` (the lock stays untouched under `00_meta/locks`); read-only/disabled/
  rename-failure fallbacks record the block/audit and leave files in place. Existing import `.bad-*`
  file quarantine behavior is unchanged.
- **Launch gate:** configuration validation rejects active `sharing.mode = "wide"` unless
  `trust.mode = "strict"`, and rejects public DNS seed/DHT discovery when sharing is enabled under
  `local_only`; inert disabled-wide configuration still loads for existing settings tests, while the
  runtime start path repeats the wide gate check and `endpoints()` skips live discovery when the gate
  is closed. Existing config/reachability tests that exercise wide mode now opt into explicit strict
  trust (and the reachability fixture is signed); manager static-pilot fixtures disable DHT. Static
  `sharing.peers` remain allowed under `local_only`.
- **Runner:** without a config file `runner pull` keeps legacy `local_only` compatibility; with a
  config file it applies `[trust]` to the sidecar exposed additively by visible `/api/items/{id}`
  responses. Reports include trust state/reason/key id without secrets.
- **`.arcalink`:** remains local CLI/file only; Session 003 uses the same structured reason model for
  malformed sidecar/descriptor envelopes and does not add network descriptor fetch or a public
  fetch route.

## Blockers / failures

- None. One clippy pass fixed needless borrows in server tests, an over-wide function signature
  (`evaluate_with_sidecar`), a collapsible condition and boolean comparisons in tests; after fixes
  clippy and all tests were clean.

## Open questions

- None blocking Session 004. Session 004 should decide how overlap windows and retirement surface
  in status/CLI, and whether `.arcalink` policy evaluation should expose a dedicated boundary
  helper in addition to the sidecar/remote evaluators.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs` untouched;
  sidecars/quarantine state are additive and old locks/manifest bytes are unchanged.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  no — no transport/protocol/discovery feature added; launch gate only tightens wide/discovery.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no — default
  remains `sharing.enabled = false` and `trust.mode = local_only`; wide requires explicit strict
  trust; public discovery is blocked under `local_only`; static/private LAN pilot path preserved.
- Private key, secret, peer address, file content or unbounded identifier leaked into logs, metrics,
  status, `.arcalink` or artifacts: no — policy files reject private material and contain public
  keys only; audit/state/status use item ids/reasons/key ids/content roots and local paths only;
  public item detail exposes public sidecar provenance only; tests use fixture keys/temp paths.
- Verification happened after seeding/downloading/serving/installing instead of before use: no —
  seeding start, swarm finalization before lock write, runner before store write, import/engine
  update before lock write, and public visibility checks all run before use/exposure.
- A failed verification was silently re-baselined or deleted the only source: no — quarantine only
  renames the target on the same volume and audits; fallbacks leave files in place; lock/manifest
  never rewritten; update/import denials happen before writes; recovery is explicit and audited.
- A heavy or flaky test was added to the fast PR CI loop: no — all new tests are offline and reuse
  the shared RSA-4096 test key; full suite completed in 5.07 s (lib) / 5.81 s (main).
- An interop or network claim was made without a recorded version/artifact/command: no — no network
  or interop claims; all new tests are offline/local.
- A finding was left untriaged: no — fmt/clippy/tests clean.
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: no —
  `local_only` keeps existing route/CLI/archive behavior; stricter modes intentionally hide
  unsigned/untrusted public routes per D34; changes are additive fields/routes/commands and policy
  state.

## Next task

Session 004, task 1: implement key rotation with overlapping trusted keys and explicit retirement
(verification accepts both during overlap and fails after retirement per policy).

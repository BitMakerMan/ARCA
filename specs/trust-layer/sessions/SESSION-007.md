# SESSION-007 — Trust UX, admin status, docs and release gate

**Status:** Done — 2026-12-24

## Handoff for next session

- The trust-layer program (Sessions 001–007) is complete; there is no Session 008 in
  `plan.md`. Read `../progress.md`, `../release-gate.md`, `../README.md` and this note before any
  future maintenance work.
- Session 007 added the unified per-item trust status (`unsigned`, `unverified`, `verified`,
  `revoked`, `retired`, `tampered`, `quarantined`) with publisher key id/content root and live
  `checked_at` (`checked_at_source: "live"`, not persisted), audited admin re-verify/sign/recover
  controls, additive EN/IT web UI trust surfaces, the docs sweep including RSA-4096 `RELEASE.md`
  wording, and `specs/trust-layer/release-gate.md`.
- Staged D39 decision: `lan_trusted` is opened for the explicit trusted static/private LAN pilot;
  `strict`/wide public untrusted-peer release support remains CLOSED pending named gates
  (`seed/production-seed-and-operator-service`, `release/external-audit`,
  `release/windows-ci-observation`, `release/git-hardening-review`,
  `security/key-store-hardening`, `security/dependency-exceptions`, expiry `2027-03-24`).
- Defaults are unchanged (`sharing.enabled=false`, `trust.mode=local_only`); sharing remains
  experimental/off by default. Do not claim Phase 2/3 fully release-supported until the named
  external gates are resolved or renewed as written accepted risks; do not implement a seed
  server/tracker/relay/v2/anonymity transport or break schema 1.
- Do not commit unless asked. Re-run the verification commands below and update
  progress/plan/prompt/note.

## Objective

Execute plan Session 007: make trust state visible and usable for operators, close the evidence
trail and make an explicit staged gate decision while remaining honest about what is and is not
proven — additive per-item trust status and admin controls, additive EN/IT web UI trust
summary/warnings with no redesign, a docs sweep (including RSA-4096 wording replacing Ed25519 in
`RELEASE.md`), release-gate evidence assembly with accepted risks, and explicit D39 gate opening.

## Plan tasks attempted

- [x] Add additive per-item trust status to CLI/admin status/item API: unsigned/trusted/verified/
      revoked/tampered/quarantined, publisher key id, last verification time; never label
      hash-only integrity as verified.
- [x] Add additive admin controls (with confirmation/audit) for key list/revocation summary,
      sign/re-verify, quarantine inspect/recovery; keep tokens/private keys out of responses.
- [x] Add additive web UI trust summary/warnings (EN/IT strings), no redesign; ensure "Sharing"
      remains clearly experimental/off until gates pass.
- [x] Update docs: `docs/SHARING.md`, `docs/DISCOVERY.md`, `docs/CONFIGURATION.md`, `docs/CLI.md`,
      `docs/API.md`, `SECURITY.md`, `RELEASE.md` (including RSA-4096 wording replacing Ed25519),
      `CHANGELOG.md`/release notes; state signed vs unsigned, verify/rotate/revoke, residual risks
      and no external-audit claim.
- [x] Assemble the release-gate evidence: deterministic vectors, tamper matrix, rotation/revocation/
      replay, quarantine, old-archive compatibility, launch-gate negatives, dependency triage,
      exposure/rate-limit, discovery metric tests; triage any finding or record accepted risk.
- [x] Apply staged gate opening (D39): verify `lan_trusted` evidence (S004+S005) and `strict`/wide
      evidence (S006+S007); any waiver is a written accepted risk with expiry.
- [x] Run the full verification commands (`cargo fmt`, `clippy`, `test`, web script check and
      relevant gated tests) and record evidence.
- [x] Update progress/plan/prompt/note; mark gates passed or list explicit accepted risks with
      expiry.

## Changes

- `src/trust/status.rs` (new) — unified `ItemTrustState` (`unsigned`, `unverified`, `verified`,
  `revoked`, `retired`, `tampered`, `quarantined`), `ItemTrustStatus`, `ItemTrustCounts`,
  `evaluate_item_status{,_at,_for_config,_for_config_at}` and `CHECKED_AT_SOURCE = "live"`.
  `checked_at` is computed live per evaluation and not persisted; `signed_at`/`blocked_at` are
  persisted. Maps policy reasons (`Trusted`, `Unsigned`, `UnknownKey`, `RevokedKey`, `RetiredKey`,
  signature/content/malformed/freshness/revision mismatch, `ScopeMismatch`, `Quarantined`) and
  preserves blocked fallback when no lock is present. 5 unit tests.
- `src/trust/mod.rs` — registered/re-exported `status`.
- `src/server.rs` — public `GET /api/items/{id}` now always carries additive `trust` (unified
  fields, live check time, key id/content root/signed_at, sidecar_present, optional blocked_at) and
  keeps the existing `trust.sidecar` field; public D34 visibility unchanged. Added two route tests
  (item API/admin trust status without secrets; admin verify/sign audit and lock/manifest
  immutability) and a UI trust wiring/translation regression test.
- `src/admin.rs` — `GET /api/admin/trust` now returns per-item `items` for all indexed items plus
  persisted blocked entries, `counts`, shared `checked_at`/`checked_at_source` besides existing
  keys/lifecycle/blocked fields. Added audited `POST /api/admin/trust/verify` (default
  `verify_disk=true`, full file/content-root check) and `POST /api/admin/trust/sign`
  (server-local key path, verifies files/content root, writes only sidecar, never lock/manifest,
  returns public metadata only). Existing key add/revoke/retire and recover endpoints retained.
- `src/main.rs` — `trust verify`/`trust inspect` print the unified per-item status and live
  `checked_at`; `verify --hash` trust line includes key id and live check timestamp; `arcad info`
  prints additive trust mode/key/blocked/keys-file summary. No command semantics broken.
- `src/web/app.js` — additive trust badge/warning/detail panel on item detail; admin state loads
  `/api/admin/trust`; admin Overview trust summary and Sharing trust detail panels (key lifecycle
  table with confirm-gated revoke/retire, per-item trust table with re-verify and confirm-gated
  recover/recover+restore, sign form with confirmation); sharing remains explicitly experimental
  and off by default.
- `src/web/i18n.js` — added English→Italian strings for all new trust UI labels, warnings,
  confirmations and notices; no raw untranslated keys added.
- `src/web/style.css` — additive trust badge state styling.
- `docs/SHARING.md` — updated experimental/off warning, trust status/admin controls/timestamp
  semantics, release-gate reference and staged gate decision; `lan_trusted` pilot vs closed
  strict/wide release support.
- `docs/DISCOVERY.md` — updated announce/trust status, privacy/launch-gate decision reference,
  strict/wide not release-supported, no production seed server.
- `docs/CONFIGURATION.md` — documented per-item status/admin controls/timestamps, admin
  verify/sign endpoints and D39 gate decision; defaults unchanged.
- `docs/CLI.md` — documented unified status/timestamps in `trust verify`/`inspect`/`verify --hash`,
  `info` trust summary, admin verify/sign endpoints and release-gate reference.
- `docs/API.md` — documented public item `trust` object, additive admin trust endpoints/actions,
  all-item admin view, live `checked_at` semantics and no private keys/tokens.
- `SECURITY.md` — updated trust status/controls/timestamp semantics, D39 decision reference and
  added trust-layer accepted risks (no external audit, no key store/HSM/keyring, Windows CI/ACL
  unobserved, no production seed/seed ops, git hardening outside program, time-boxed dependency
  exceptions, pickle/arcalink caveats).
- `RELEASE.md` — Phase 2 replaces Ed25519 with RSA-4096 RSA-PSS/SHA-256 (D5/D25 rationale/decision
  reference); honest Phase 2/3 status (core trust implemented; external audit, Windows CI, git
  hardening review and accepted risks remain; `lan_trusted` pilot open, strict/wide not
  release-supported); G8 and R6 updated.
- `README.md` — updated top warning, sharing bullet and roadmap item 7/8 for implemented trust
  layer, RSA-4096 and staged gate decision; sharing stays experimental/off.
- `CHANGELOG.md`, `docs/RELEASE-NOTES.md` — Sessions 001–007 entries for per-item trust status,
  admin controls, UI, docs/RSA-4096 wording and staged gate decision with no overclaim.
- `specs/trust-layer/release-gate.md` (new) — per-session evidence, accepted risks with owner role/
  rationale/evidence/expiry, finding triage, test counts/commands, D39 staged gate decision and
  forbidden-change check.
- `specs/trust-layer/{README.md,progress.md,plan.md,NEXT-SESSION-PROMPT.md}` and this note —
  program-complete bookkeeping and handoff.
- `specs/trust-layer/sessions/SESSION-007.md` (this file).

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 784 passed, 0 failed, 0 ignored
  (20.66 s); main unittests 787 passed, 0 failed, 0 ignored (19.16 s); offline; 8 new tests
  (5 unified trust-status unit tests, 2 admin item API/verify/sign route tests, 1 UI trust
  wiring/translation test).
- `node --check src/web/app.js && node --check src/web/i18n.js` → success (exit 0).
- `/tmp/arca-tools/bin/cargo-deny --locked check` → success (exit 0; `advisories ok, bans ok,
  licenses ok, sources ok`; no dependency change; duplicate-entry warnings only).

## Decisions and deviations

- **Timestamp semantics:** `checked_at`/`checked_at_source: "live"` is computed live per response
  and is explicitly not persisted; persisted timestamps remain `signed_at` (signed sidecar) and
  `blocked_at` (quarantine state). No state file schema change was added for a last-check cache.
- **Verification depth:** public item API and admin list evaluate sidecar/signature/key policy
  without re-hashing every file on each request (consistent with public visibility and avoiding
  read-path DoS); `trust verify`, `verify --hash`, admin re-verify, signing and enforcement
  boundaries perform full on-disk content-root verification. `trust inspect` is metadata/policy
  only; this is documented.
- **Admin sign:** added as an explicit audited action with a server-local private key path; it
  verifies files/content root and writes only the sidecar, never lock/manifest, never returns the
  key; UI adds confirmation. Key revoke/retire and quarantine recovery are confirmation-gated in
  the console and audited server-side (no breaking API `confirm` requirement was added).
- **Unified status additive mapping:** `unknown_key` and `scope_mismatch` map to `unverified`;
  signature/content/malformed/freshness/revision failures map to `tampered`; exact structured
  `reason` is preserved. Revoked/retired/quarantined are distinct states. `verified` is never
  derived from hash-only integrity.
- **D39 gate decision:** `lan_trusted` opened for explicit trusted static/private LAN pilots
  (S004+S005 evidence); `strict`/wide public untrusted-peer release support kept closed pending
  named external/operational gates. The existing explicit `wide` + `strict` configuration path
  and tests remain gated; defaults and launch-gate checks are unchanged; sharing stays
  experimental/off.
- **Release wording:** `RELEASE.md` Phase 2 now says RSA-4096 RSA-PSS/SHA-256 with D5/D25 decision
  reference; Phase 2/3 statuses do not claim full release support while external audit, Windows
  CI observation, git hardening review, accepted risks and production seed/operator service remain.

## Blockers / failures

- None. Clippy flagged `evaluate_item_status_at` argument count; fixed by adding the standard
  `#[allow(clippy::too_many_arguments)]` used elsewhere in the trust code. No other failures.

## Open questions

- None blocking this program. Remaining external release gates are recorded as named accepted
  risks with owner/evidence/expiry `2027-03-24` in `../release-gate.md` and `RELEASE.md`.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs` untouched;
  old-lock fixtures pass; trust artifacts remain additive.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  no — only trust status/admin/UI/docs/release-gate work; no seed server/crawler.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no — defaults
  remain `sharing.enabled=false`, `trust.mode=local_only`; D34 visibility and launch-gate checks
  unchanged; `lan_trusted` opens only for explicit trusted static/private LAN pilot.
- Private key, secret, peer address, file content or unbounded identifier leaked into logs,
  metrics, status, `.arcalink` or artifacts: no — tests assert admin trust responses contain no
  private-key strings; admin sign never returns the key; metrics remain counts-only/fixed-label.
- Verification happened after seeding/downloading/serving/installing instead of before use: no —
  existing boundaries unchanged; admin sign verifies files/content root before writing the sidecar.
- A failed verification was silently re-baselined or deleted the only source: no — quarantine,
  lock/manifest immutability (asserted in S007 sign test) and explicit recovery unchanged.
- A heavy or flaky test was added to the fast PR CI loop: no — new tests are offline deterministic
  unit/route tests with existing RSA test key; no network.
- An interop or network claim was made without a recorded version/artifact/command: no — no
  interop/network claim; all commands and offline tests recorded.
- A finding was left untriaged: no — `cargo-deny --locked check` passes; findings/accepted risks
  triaged in `../release-gate.md`.
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: no —
  API/CLI/config/public routes additive; `trust.sidecar` preserved; existing item/config fields
  and defaults unchanged.

## Next task

Program complete — no unchecked tasks remain in `../plan.md`. Remaining external release gates are
tracked in `../release-gate.md` and `../../RELEASE.md`.

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (uncommitted working tree as requested)
- Date: 2026-12-24
- Session note created by: opencode (Session 007 implementation)

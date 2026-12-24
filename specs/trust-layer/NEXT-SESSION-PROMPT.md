# Next-session prompt

The trust-layer program (Sessions 001–007) is **complete** on branch
`feat/trust-layer`. There is no Session 008 in this specification. Use this
file as the handoff summary if a future maintenance session picks up the
remaining external release gates.

## Final handoff

- Read `progress.md`, `release-gate.md`, `README.md`, `context.md` and the
  session notes before making further changes.
- Session 007 delivered: additive unified per-item trust status
  (`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`,
  `quarantined`) with publisher key id, content root and live `checked_at`
  (`checked_at_source: "live"`, not persisted); token/private-key-safe audited
  admin re-verify/sign/recover/key-lifecycle controls; additive EN/IT web UI
  trust panels/warnings; docs sweep with `RELEASE.md` Phase 2 updated from
  Ed25519 to RSA-4096 RSA-PSS/SHA-256 (D5/D25) and honest Phase 2/3 status; and
  `specs/trust-layer/release-gate.md` with evidence, accepted risks, finding
  triage and the staged D39 decision.
- Defaults remain `sharing.enabled = false`, `trust.mode = "local_only"`,
  startup inert, static/private peers as the legacy pilot path; sharing stays
  experimental/off by default.

## Staged D39 decision (recorded in `release-gate.md`)

- **`lan_trusted`**: opened for the explicit trusted static/private LAN pilot
  after S004 trust/tamper and S005 dependency/exposure evidence.
- **`strict`/wide public untrusted-peer release support**: **closed pending
  named gates** — `seed/production-seed-and-operator-service`,
  `release/external-audit`, `release/windows-ci-observation`,
  `release/git-hardening-review`, `security/key-store-hardening`, and
  `security/dependency-exceptions` (ringbuf/chrono expiry `2027-03-24`).
  The explicit `wide` + `strict` configuration path remains gated and tested
  for controlled pilots and is not advertised as release-supported.

## If a future session resumes

- Do not claim Phase 2/3 is fully release-supported until the named gates above
  are resolved or renewed as written accepted risks with owner/evidence/expiry.
- Do not implement a production seed server/crawler, tracker, relay/hole
  punching, v2/hybrid, anonymity transport or breaking manifest/lock schema 1
  change without a new spec.
- Keep sharing off by default and keep the launch gate and D34 visibility rules
  intact; keep tokens/private keys out of responses, logs, metrics and artifacts.
- Re-run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`,
  `node --check src/web/app.js`, `node --check src/web/i18n.js` and
  `/tmp/arca-tools/bin/cargo-deny --locked check` (if available).
- Do not commit unless the user asks.

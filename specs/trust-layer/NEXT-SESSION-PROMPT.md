# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 3, 4, 6, 7, 9, 11 and 12
5. `specs/trust-layer/plan.md` Session 007
6. `specs/trust-layer/sessions/SESSION-006.md`
7. Relevant source: `src/trust/*`, `src/sharing/manager.rs`, `src/sharing/runtime/provider.rs`,
   `src/admin.rs`, `src/server.rs`, `src/main.rs`/CLI trust commands, web UI strings/views,
   `docs/{SHARING,DISCOVERY,CONFIGURATION,CLI,API}.md`, `SECURITY.md`, `RELEASE.md`,
   `CHANGELOG.md`, `docs/RELEASE-NOTES.md`, `specs/sharing-hardening/release-gate.md`

Then execute **Session 007 — Trust UX, admin status, docs and release gate**.

## Goal

Make trust state visible and usable for operators, close the evidence trail and open launch gates
only when justified: additive per-item trust status and admin controls, additive web UI trust
summary/warnings, docs sweep (including `RELEASE.md` RSA-4096 wording replacing Ed25519), release-
gate evidence assembly and explicit staged gate decisions. Do not implement Session 006 work again or
a production seed server/crawler.

## Existing S001–S006 primitives

- Content root, canonical JSON, RSA-4096/RSA-PSS-SHA-256 primitives, signed lock sidecars,
  `.arcalink`, trust policy (`local_only` default; `lan_trusted`/`strict`), verification before use,
  quarantine/audit, key lifecycle/rotation/retirement/revocation and tamper matrix (S001–S004).
- Launch gate enforced in config validation and runtime start/metadata/endpoint paths; default
  `sharing.enabled=false`, `trust.mode=local_only`, startup inert; wide requires strict; public
  DNS-seed/DHT blocked under `local_only`; static/private LAN pilot preserved; process-wide global
  connection bounds; counts-only discovery stats in admin JSON and 26 OpenMetrics signals (S005).
- Session-aware DHT announce wired in the live provider: seed sessions only, allowed verified trust
  decision, explicit `wide` + `strict`, effective bound listener port, bounded
  `sharing.discovery.dht.announce_interval_secs` cooldown (default 900, clamp 60..=86400),
  lookup-only startup/download/metadata/lan paths, static reason labels in counts/debug logs; seed
  operator readiness contract documented without a seed server/crawler (S006).
- The `RELEASE.md` Ed25519 wording deviation from D5/D25 RSA-4096 is still pending for Session 007.

## Tasks

- Add additive per-item trust status to CLI/admin status/item API: unsigned/trusted/verified/
  revoked/tampered/quarantined, publisher key id, last verification time; never label hash-only
  integrity as verified.
- Add additive admin controls (with confirmation/audit) for key list/revocation summary,
  sign/re-verify, quarantine inspect/recovery; keep tokens/private keys out of responses.
- Add additive web UI trust summary/warnings (EN/IT strings), no redesign; ensure "Sharing" remains
  clearly experimental/off until gates pass.
- Update docs: `docs/SHARING.md`, `docs/DISCOVERY.md`, `docs/CONFIGURATION.md`, `docs/CLI.md`,
  `docs/API.md`, `SECURITY.md`, `RELEASE.md` (including RSA-4096 wording replacing Ed25519),
  `CHANGELOG.md`/release notes; state signed vs unsigned, verify/rotate/revoke, residual risks and
  no external-audit claim.
- Assemble release-gate evidence: deterministic vectors, tamper matrix, rotation/revocation/replay,
  quarantine, old-archive compatibility, launch-gate negatives, dependency triage,
  exposure/rate-limit, discovery metric tests, announce gate/cooldown tests and seed readiness
  contract; triage any finding or record accepted risk with expiry.
- Apply staged gate opening (D39): verify `lan_trusted` evidence (S004+S005) and `strict`/wide
  evidence (S006+S007); any waiver is a written accepted risk with expiry.
- Run the full verification commands (`cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, web script check and
  relevant gated tests) and record exact output.
- Update progress/plan/prompt/note; mark gates passed or list explicit accepted risks with expiry.

## Constraints

- Do not implement a production seed server/crawler, tracker, relay/hole punching, v2/hybrid or
  anonymity transport.
- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not enable untrusted-peer/wide sharing by default or weaken the launch gate; keep `local_only`
  default and static/private pilot behavior.
- Do not add addresses, item ids, swarm keys/info hashes or secrets to logs/metrics; keep counts-only
  labels fixed and the series cap.
- Do not store private keys in archives, logs, metrics, config backups or git.
- Do not claim an external audit or claim gates are open without recorded evidence; any waiver is a
  written accepted risk with expiry.
- Run the verification commands before declaring the session done; do not commit unless the user
  asks; do not touch production or interrupt an active download.

## Exit

Operators can see and act on trust state, docs accurately describe what is signed and the RSA-4096
choice, all trust/hardening gates have recorded evidence, and any gate opening is explicit and
recorded; no seed server/new protocol feature added.

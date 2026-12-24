# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 8.2, 8.3, 9, 10 and 12
5. `specs/trust-layer/plan.md` Session 006
6. `specs/trust-layer/sessions/SESSION-005.md`
7. Relevant source: `src/sharing/runtime/provider.rs`, `src/sharing/runtime/driver.rs`,
   `src/sharing/manager.rs`, `src/sharing/session/*`, `src/discovery/{dht,pipeline,stats}.rs`,
   `src/config.rs`, `src/admin.rs`, `docs/DISCOVERY.md`, `docs/SHARING.md`,
   `docs/CONFIGURATION.md`, `SECURITY.md`

Then execute **Session 006 — Bootstrap exposure: DHT announce and seed readiness**.

## Goal

Prepare wide/bootstrap exposure so it cannot run ahead of trust and verification, without
implementing a production seed server: wire session-aware DHT announce inputs gated by
shared + verified + mode-permitted + effective listener port, bound announce frequency, test every
branch and counts/privacy, and document the seed operator readiness contract.

## Existing S001–S005 primitives

- Content root, canonical JSON, RSA-4096/RSA-PSS-SHA-256 primitives, signed lock sidecars,
  `.arcalink`, trust policy (`local_only` default; `lan_trusted`/`strict`), verification before use,
  quarantine/audit, key lifecycle/rotation/retirement/revocation and tamper matrix (S001–S004).
- `rsa` upgraded to 0.10.0 in S005 (fixes RUSTSEC-2023-0071); remaining ringbuf/chrono advisories
  are time-boxed in `deny.toml`; `security/dependency-audit` is closed.
- Launch gate enforced in config validation and runtime start/metadata/endpoint paths; default
  `sharing.enabled=false`, `trust.mode=local_only`, startup inert; wide requires strict; public
  DNS-seed/DHT blocked under `local_only`; static/private LAN pilot preserved.
- Process-wide global connection bounds in `src/sharing/runtime/global.rs`:
  `sharing.global_max_connections` (default 128) and `sharing.global_connection_rate_per_sec`
  (default 64), shared across sessions/metadata downloads; per-session limits remain.
- Shared manager-owned `DiscoveryStats` exposed counts-only in admin status JSON (`discovery`,
  `global_limits`, `exposure`) and 26 fixed OpenMetrics signals (`arca_sharing_*`) with whitelisted
  labels/100-series cap.
- The live provider still calls `AnnounceInput::lookup()` (`runtime/provider.rs`), so DHT announce is
  not wired yet — this is the Session 006 gap.

## Tasks

- Replace `AnnounceInput::lookup()` in the live provider with session-aware announce input:
  shared + verified (trust) + mode-permitted + effective listener port.
- Announce only from seed sessions for trusted/verified items; download-only lookups and startup
  never announce; bound announce frequency and avoid announce-on-every-refresh hot loops.
- Add tests for each gate branch (shared/unshared, verified/unverified, lan/wide, port zero,
  trust denied) and for counts/log privacy.
- Document the seed operator readiness contract per `peer-discovery` D20: authoritative DNS,
  A/AAAA/TXT `v1`, TTL/refresh rotation, liveness removal, no swarm key/credentials/extra leakage,
  private LAN seed pilot and failure fallback.
- Confirm production seed server/crawler remains a separate future spec; no implementation here.
- Update operator docs (`DISCOVERY.md`, `SHARING.md`, `CONFIGURATION.md`, `SECURITY.md` as needed)
  and progress/plan/prompt/note.

## Constraints

- Do not implement Session 007 (web UI trust UX, final release-gate assembly, `RELEASE.md` Ed25519
  wording), a production seed server/crawler, tracker, relay/hole punching, v2/hybrid or anonymity
  transport.
- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not enable untrusted-peer/wide sharing by default or weaken the launch gate; keep `local_only`
  default and static/private pilot behavior.
- Do not add addresses, item ids, swarm keys/info hashes or secrets to logs/metrics; keep counts-only
  labels fixed and the series cap.
- Do not store private keys in archives, logs, metrics, config backups or git.
- Run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets` and, if available,
  `cargo deny --locked check` before declaring the session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

DHT announce is gated by trust/verified/mode/port with tests; seed readiness contract is documented;
bootstrap cannot expose untrusted/unverified items; no seed server added; the session note records
evidence, deviations, compatibility check and next task.

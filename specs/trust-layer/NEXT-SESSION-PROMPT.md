# Next-session prompt

Copy this into the next working session.

---

We are working on the **trust layer and untrusted-peer launch gates** program for Arca. Read, in this
order:

1. `specs/trust-layer/progress.md`
2. `specs/trust-layer/README.md`
3. `specs/trust-layer/context.md`
4. `specs/trust-layer/target-architecture.md` sections 5, 6, 7, 8.1, 9 and 10
5. `specs/trust-layer/plan.md` Session 005
6. `specs/trust-layer/sessions/SESSION-004.md`
7. Relevant source: `src/trust/*` (especially `policy.rs`, `lifecycle.rs`, `quarantine.rs`,
   `enforce.rs`, `sidecar.rs`), `src/config.rs`, `src/sharing/manager.rs`,
   `src/sharing/runtime/*`, `src/discovery/*`, `src/admin.rs`, `src/main.rs`, `src/server.rs`,
   `docs/SHARING.md`, `docs/DISCOVERY.md`, `SECURITY.md`, `Cargo.toml`, `deny.toml`,
   `specs/sharing-hardening/release-gate.md`

Then execute **Session 005 — Launch gate, dependency advisory triage and exposure controls**.

## Goal

Close the operational security gaps that do not require trust artifacts to be deployed, while
keeping untrusted-peer exposure closed: confirm/enforce the launch gate, triage dependency
advisories, add bounded global exposure/rate-limit posture and expose counts-only discovery
observability.

## Existing S001–S004 primitives

- Content root, canonical JSON, RSA-4096/RSA-PSS-SHA-256 primitives, signed lock sidecars and
  `.arcalink` verification (S001–S002).
- `[trust]` config and versioned `config/trust-keys.toml` (`schema = 1`) with multiple overlapping
  keys, optional strict RFC3339 `not_after` retirement, `[[revoked]] effective`, structured
  reasons (`revoked_key`, `retired_key`, etc.), policy enforcement at seeding/swarm completion/
  runner/import-update/serving, D34 visibility, quarantine/audit and explicit recovery (S003–S004).
- Additive lifecycle commands `trust key list/add/revoke/retire`, key lifecycle/audit helpers,
  admin trust lifecycle endpoints/status, and full tamper/replay/freshness/relocation/quarantine
  tests (S004). No persisted cross-process checkpoint format; streaming verification uses a 64 KiB
  buffer.
- Basic launch gate: `sharing.mode = "wide"` requires explicit `trust.mode = "strict"`; public
  DNS-seed/DHT discovery blocked under `local_only`; static/private LAN pilot path preserved.

## Tasks

- Confirm and enforce the launch gate in config validation and start paths (D37): default sharing
  off, wide/public discovery blocked for untrusted peers until trust gates pass, explicit errors and
  docs.
- Run `cargo audit`/RustSec (or document the tool cannot run offline), triage every finding into fix
  or accepted risk with owner/rationale/evidence/expiry; update `deny.toml`/release notes and close
  `security/dependency-audit` where evidence supports it.
- Implement the exposure/rate-limit posture (D38): add bounded in-process global connection/rate
  limits for the sharing listener and document/test the mandatory reverse-proxy/firewall contract
  for any non-loopback/wide exposure; keep existing per-session limits.
- Expose counts-only discovery observability on the admin plane: seed/DHT/PEX counts, failures,
  timeouts, fallbacks, caps; fixed labels/series cap; no addresses/ids/hashes/secrets in metrics;
  tests for shape/redaction/cardinality.
- Add negative tests proving startup remains inert and banned modes/peers cannot start while the
  gate is closed.
- Update docs (`SHARING.md`, `DISCOVERY.md`, `SECURITY.md`, release notes) and
  progress/plan/prompt/note.

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not enable untrusted-peer/wide sharing by default or weaken the launch gate.
- Do not add DHT announce wiring/seed readiness (Session 006), UI/web/release-gate rewrites
  (Session 007), seed server, tracker, relay/hole punching, v2/hybrid or anonymity transport.
- Do not store private keys in archives, logs, metrics, config backups or git.
- Keep old configs without `[trust]` loading with `local_only`; preserve existing tests and the
  documented `require_for_*` default deviation unless intentionally changed and recorded.
- Run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets` before declaring the
  session done.
- Do not commit unless the user asks; do not touch production or interrupt an active download.

## Exit

Launch gate is enforced and tested; dependency findings are triaged/fixed or accepted with expiry;
exposure posture is explicit; discovery counters are observable without leaking data; the session
note records evidence, deviations, compatibility check and next task.

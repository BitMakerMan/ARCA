# Progress

**Status:** Planned — specification written and decisions resolved (2026-12-24); no implementation sessions executed
**Branch:** not started (spec package untracked)
**Created:** 2026-12-24

## Status table

| Session | Scope | Status | Notes |
|---|---|---|---|
| 000 | Spec scaffolding | Done | Created this package; docs only, no code changed |
| 001 | Trust contract, content root, signing primitives | Not started | Next session; confirm D1–D39 and implement root/canonical-JSON/RSA-4096 primitives |
| 002 | Signed lock sidecar, `.arcalink`, trust CLI | Not started | Depends on S001 |
| 003 | Trust policy, verification before use, quarantine | Not started | Depends on S001/S002 |
| 004 | Key lifecycle, rotation/revocation, tamper matrix | Not started | Depends on S003 |
| 005 | Launch gate, dependency triage, exposure, discovery metrics | Not started | Can start after S001 contract confirmation; must close before untrusted exposure |
| 006 | DHT announce wiring and seed readiness | Not started | Depends on S003 trust gating and S005 exposure controls |
| 007 | Trust UX/admin/docs/release gate | Not started | Depends on all prior sessions |

## Baseline observations

- `main` at study time: release line `0.7.0`, commit `1488089`; working tree only untracked spec
  packages (`specs/metadata-exchange/`, `specs/nat-traversal/`, `specs/peer-discovery/`,
  `specs/sharing-transport/`, `specs/swarm-identity/`) plus this new package.
- `src/archive.rs` defines manifest schema 1 and lock schema 1; lock holds file SHA-256 hashes and
  optional piece fields; no signature/content root/publisher identity exists.
- `src/metainfo/persist.rs::verify_item` verifies files/pieces; `src/metainfo/canonical.rs` provides
  canonical layout/path normalization; no streaming content-root primitive exists yet.
- `src/import.rs` and `src/hf.rs` quarantine conflicting/mismatched files as `.bad-*`; there is no
  trust policy or audit-backed trust quarantine.
- `src/sharing/policy.rs` evaluates licence/gated/redistributable and stores fingerprinted
  acknowledgements; it is a redistribution guardrail, not legal verification.
- `src/sharing/manager.rs::endpoints()` builds static + live discovery; `runtime/provider.rs:85`
  always calls `AnnounceInput::lookup()`, so live DHT announce is not wired. `runtime/driver.rs:440`
  refreshes endpoints every 60 s (`runtime/limits.rs::discovery_refresh`).
- `src/discovery/` has DNS seed, DHT, PEX, peer set, pipeline and `DiscoveryStats`; discovery stats
  are not exposed in `SharingStatus`/admin metrics.
- No production seed server exists (`specs/peer-discovery` D20); DNS seed is global and carries no
  swarm key; PEX needs a first connected peer; no LAN mDNS/broadcast.
- `src/runner.rs` verifies blob size/SHA-256 but has no publisher-signature check.
- `specs/sharing-hardening/release-gate.md` records accepted risks including
  `security/dependency-audit` (no `cargo audit`/RustSec scan), `soak/request-queue-depth`,
  `release/windows-ci-observation` and the out-of-matrix qBittorrent observation.
- `SECURITY.md` and `docs/SHARING.md` state sharing is experimental and must stay off until the
  Trust-layer review; `RELEASE.md` makes Phase 2 Trust an entry criterion for Phase 3 Share.
- `Cargo.toml` has no signature dependency yet (`rsa` is not present); `sha2` and `hex` are already
  present. The decision pass selects RustCrypto `rsa` (RSA-4096, RSA-PSS/SHA-256).
- `Config::load` validates additive optional sections with `#[serde(default)]`; default
  `sharing.enabled=false`, `dns_seed.enabled=true` (host required when sharing enabled), DHT
  defaults to public bootstrap routers.

## Session log

- **Session 000 — Specification and study (2026-12-24).** Created `specs/trust-layer/` with README,
  context, target architecture, plan, progress, risks, next-session prompt, session-note instructions
  and pre-created Session 001 note. Framed the trust artifacts (content root, signed lock sidecar,
  `.arcalink`, policy modes, quarantine, key lifecycle), the launch gate and exposure/dependency/
  observability gates, and the post-trust DHT announce/seed readiness order. No production code,
  tests, dependencies, configuration or tracked docs changed.
- **Decision pass (2026-12-24).** Resolved Q1–Q18 with the operator and recorded them as D23–D39
  (plus D6 target exclusion, D5/D25 crypto and D31 canonical JSON): canonical JSON signing payload
  via a small custom deterministic writer, RSA-4096 RSA-PSS/SHA-256 with fixed 32-byte salt via
  RustCrypto `rsa` with PKCS#8 PEM/SPKI DER/base64 signatures, separate versioned
  `config/trust-keys.toml`, `local_only` default, hiding untrusted/unsigned items in
  `lan_trusted`/`strict` public routes, fail-closed quarantine fallback on read-only/full volumes,
  optional freshness checks, manual `.arcalink` ingestion, config+runtime launch-gate guard,
  global limits + proxy contract, staged gate opening, header-only empty git root, and exclusion of
  target from signed payloads. Docs only.

## Questions and resolutions

| ID | Question | Recorded in | Status |
|---|---|---|---|
| Q1 | Content-root canonicalization | D23, `target-architecture.md` §2.1, `plan.md` S001 | Resolved — domain-separated SHA-256 over sorted `(path, size, sha256)` entries; golden vectors |
| Q2 | Signature placement | D24, `target-architecture.md` §2.2–2.3 | Resolved — sidecar `00_meta/trust/items/<id>.json` and `.arcalink`; lock schema 1 unchanged |
| Q3 | Signing payload serialization | D31, `target-architecture.md` §2.2 | Resolved — canonical JSON (sorted keys, compact UTF-8, deterministic escaping, no floats) with domain prefix |
| Q4 | Publisher crypto and key format | D5/D25, `target-architecture.md` §6 | Resolved — RSA-4096 RSA-PSS/SHA-256 with fixed 32-byte salt via RustCrypto `rsa`; PKCS#8 PEM private key (0600), SPKI DER public key, `rsa4096:sha256` key id, base64 signature; departs from `RELEASE.md` Ed25519 wording (S007 updates) |
| Q5 | Trust policy storage schema | D33, `target-architecture.md` §3 | Resolved — `[trust]` in `arca.toml` + versioned `config/trust-keys.toml` with `[[keys]]`/`[[revoked]]` |
| Q6 | Default policy mode | D26, `target-architecture.md` §3 | Resolved — `local_only` default; `lan_trusted`/`strict` explicit |
| Q7 | Untrusted/unsigned public serving | D34, `target-architecture.md` §4.5 | Resolved — `local_only` keeps local serving; `lan_trusted`/`strict` hide untrusted/unsigned from public catalog/routes (`404`), admin still sees; quarantined/revoked blocked in all modes |
| Q8 | Quarantine behavior and fallback | D27, `target-architecture.md` §5 | Resolved — same-volume atomic rename + audit; on read-only/full volume audit and block without moving/deleting; explicit recovery |
| Q9 | Empty git content root | D32, `target-architecture.md` §2.1 | Resolved — header-only empty-list root; repo/commit/revision signed separately |
| Q10 | Target in signed payload | D6, `target-architecture.md` §2.2 | Resolved — target excluded; moving/restoring does not invalidate signature |
| Q11 | Replay/freshness policy | D35, `target-architecture.md` §3 | Resolved — bind id/root/source/revision/timestamp; optional `max_signature_age`/current-revision checks; no default cutoff |
| Q12 | `.arcalink` transport | D36, `target-architecture.md` §2.3 | Resolved — manual local file/CLI/JSON only; no network fetch/public route in first cut |
| Q13 | Launch gate enforcement | D37, `target-architecture.md` §7.1 | Resolved — config validation plus runtime start-path guard; explicit opt-in to open |
| Q14 | Rate-limit/exposure posture | D38, `target-architecture.md` §7.2 | Resolved — bounded in-process global limits plus documented/tested reverse-proxy/firewall for non-loopback |
| Q15 | Gate opening criteria | D39, `target-architecture.md` §7.1, §12 | Resolved — `lan_trusted` after S004+S005 evidence; `strict`/wide after S006+S007 evidence; written accepted risks with expiry |
| Q16 | Bootstrap order | D30, `target-architecture.md` §8, §12 | Resolved — trust first, then static/private seed, then DHT announce/wide; seed server separate spec |
| Q17 | RSA-PSS salt length | D25, `target-architecture.md` §2.2, §6 | Resolved — fixed 32 bytes (SHA-256 digest length), explicit on sign and verify |
| Q18 | Canonical JSON implementation | D31, `target-architecture.md` §2.2 | Resolved — small custom deterministic writer for the typed envelope, no new canonicalization crate, golden byte vectors |

## Blockers

- No blocker for Session 001. It is a confirmation plus primitives session; it needs only local code
  and adding the RustCrypto `rsa` crate (confirm it resolves/builds in the offline environment).
  All policy/crypto/JSON-format decisions are fixed (D1–D39; salt = 32 bytes; custom canonical JSON
  writer).
- Later gates depend on them:
  - Trust release gate (`RELEASE.md` Phase 2): required before untrusted-peer sharing.
  - `security/dependency-audit`: needs `cargo audit`/RustSec or a recorded environment limitation and
    triage.
  - Windows CI observation remains an accepted risk until CI is observed.
- No production seed server implementation exists; it remains a separate future spec per
  `specs/peer-discovery` D20. Session 006 covers only announce gating and seed readiness contract.

## Verification log

- Session 000 is documentation-only; no build, test or lint command was run.
- Baseline read for the spec: `README.md`, `SECURITY.md`, `RELEASE.md`, `PLAN.md`, `Cargo.toml`,
  `src/archive.rs`, `src/config.rs`, `src/sharing/policy.rs`, `src/sharing/manager.rs`,
  `src/sharing/runtime/{provider,driver,limits}.rs`, `src/discovery/*`, `src/metainfo/*`,
  `src/import.rs`, `src/runner.rs`, `src/server.rs`, `src/admin.rs`, `docs/*` and existing
  `specs/*` packages.
- `git status --short` at scaffolding time showed only untracked spec packages; no tracked file
  changed by this session.
- Future sessions must record exact commands and outcomes here and in their session note.

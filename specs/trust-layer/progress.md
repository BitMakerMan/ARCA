# Progress

**Status:** Complete — Sessions 001–007 done (2026-12-24); staged gate decision recorded in `release-gate.md`
**Branch:** `feat/trust-layer`
**Created:** 2026-12-24

## Status table

| Session | Scope | Status | Notes |
|---|---|---|---|
| 000 | Spec scaffolding | Done | Created this package; docs only, no code changed |
| 001 | Trust contract, content root, signing primitives | Done | Confirmed D1–D39; added `src/trust` content root, canonical JSON, RSA-4096 RSA-PSS/SHA-256 primitives, streaming verification and old-lock fixture tests; no behavior changes |
| 002 | Signed lock sidecar, `.arcalink`, trust CLI | Done | Added atomic sidecar read/write, signed lock verification, `.arcalink` sign/verify, `arcad trust` CLI and additive `verify --hash` trust status; no policy modes or schema changes |
| 003 | Trust policy, verification before use, quarantine | Done | Added `[trust]`/`trust-keys.toml`, structured policy evaluation, boundary enforcement (seeding, swarm completion, runner, import/update, serving), D34 visibility, quarantine/audit fallback, basic launch gate; old configs/tests remain compatible |
| 004 | Key lifecycle, rotation/revocation, tamper matrix | Done | Added additive `not_after` retirement, key lifecycle CLI/admin/audit, `retired_key` policy reason, `.arcalink` policy checks, full tamper matrix, bounded streaming test and recovery/rotation runbook; no persisted checkpoint format (recorded deviation) |
| 005 | Launch gate, dependency triage, exposure, discovery metrics | Done | Launch gate enforced/tested with inert-startup negatives; real cargo-audit scan triaged (rsa 0.10 fixes RUSTSEC-2023-0071; ringbuf/chrono time-boxed accepted in deny.toml); global connection/rate bounds; documented/tested exposure contract; 26 counts-only OpenMetrics signals + status JSON discovery/global/exposure views |
| 006 | DHT announce wiring and seed readiness | Done | Live provider session-aware announce gated by seed + verified trust outcome + explicit wide/strict + effective bound port, bounded `announce_interval_secs` cooldown, counts-only decisions, all gate/cooldown/startup tests; seed operator readiness documented; no seed server/crawler |
| 007 | Trust UX/admin/docs/release gate | Done | Added unified per-item trust status (API/CLI/admin/UI EN+IT), audited admin verify/sign controls, docs sweep with RSA-4096 `RELEASE.md` wording, release-gate evidence/accepted risks and staged D39 decision (`lan_trusted` pilot open; strict/wide release support closed pending named gates) |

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
- `src/sharing/manager.rs::endpoints()` builds static + live discovery; at study time
  `runtime/provider.rs:85` always called `AnnounceInput::lookup()`, so live DHT announce was not
  wired (superseded by Session 006 session-aware announce). `runtime/driver.rs:440` refreshes
  endpoints every 60 s (`runtime/limits.rs::discovery_refresh`).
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
- `Cargo.toml` baseline had no signature dependency (`rsa` was not present); `sha2` and `hex` were
  already present. Session 001 added RustCrypto `rsa` 0.9.10, `rand_core` 0.6 and `base64` 0.22 for
  RSA-4096, RSA-PSS/SHA-256 (D5/D25).
- `Config::load` validates additive optional sections with `#[serde(default)]`; default
  `sharing.enabled=false`, `dns_seed.enabled=true` (host required when sharing enabled), DHT
  defaults to public bootstrap routers.

## Session log

- **Session 007 — Trust UX, admin status, docs and release gate (2026-12-24).** Added
  `src/trust/status.rs` with unified `ItemTrustState`/`ItemTrustStatus`/`ItemTrustCounts`
  (`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`, `quarantined`) and
  `checked_at`/`checked_at_source: "live"` (computed live; not persisted; `signed_at` and
  `blocked_at` persisted). Surfaced additively in `GET /api/items/{id}` (kept `trust.sidecar`),
  `GET /api/admin/trust` (all items, counts, keys, blocked), `trust verify`/`inspect`,
  `verify --hash`, `arcad info`, item detail and admin Overview/Sharing UI with EN/IT strings.
  Added audited admin `POST /api/admin/trust/verify` (full disk content-root check) and
  `POST /api/admin/trust/sign` (verifies files/content root, writes only sidecar, never
  lock/manifest, never returns private key) plus UI confirmations for key revoke/retire and
  quarantine recovery. Updated docs (`SHARING`, `DISCOVERY`, `CONFIGURATION`, `CLI`, `API`,
  `SECURITY`, `RELEASE`, `README`, `CHANGELOG`, `RELEASE-NOTES`), replacing `RELEASE.md` Phase 2
  Ed25519 wording with RSA-4096 RSA-PSS/SHA-256 (D5/D25) and honest Phase 2/3 status. Created
  `specs/trust-layer/release-gate.md` with per-session evidence, accepted risks (owner/rationale/
  evidence/expiry), finding triage and the staged D39 decision: `lan_trusted` opened for the
  explicit trusted static/private LAN pilot; `strict`/wide release support closed pending named
  gates (seed/operator service, external audit, Windows CI observation, git hardening review,
  key-store hardening, dependency exceptions). Defaults unchanged (`sharing.enabled=false`,
  `trust.mode=local_only`); no seed server/tracker/relay/v2/anonymity/schema change; no commit.
  See `sessions/SESSION-007.md`.
- **Session 006 — Bootstrap exposure: DHT announce and seed readiness (2026-12-24).** Replaced the live
  provider's lookup-only path with `SessionAnnounce` carrying seed intent, the existing `enforce_lock`
  verification decision, explicit `wide` + `strict` mode permission, and the effective bound listener
  port from `Listeners::effective_port()` (real TCP/uTP socket port, never the config string). Live
  announce is refused for download-only sessions, startup, metadata lookups, `lan`, missing/zero
  ports, and unsigned/untrusted/unverified/quarantined/trust-denied items; verified decisions are
  counted through existing `announce_allowed`/`announce_refused` and debug-logged with static
  reasons only. Added additive `sharing.discovery.dht.announce_interval_secs` (default 900, clamped
  60..=86400) with a per-session cooldown consumed before the network result to prevent hot loops.
  Added offline tests for every gate branch, injected-time cooldown, pipeline announce fixture,
  trust decisions, startup inertness, effective bound port and privacy. Documented the seed operator
  readiness contract (authoritative DNS A/AAAA/TXT `v1`, TTL/rotation, liveness removal,
  global/private scope, no leakage, client config, fallbacks, PEX ordering) in `docs/DISCOVERY.md`
  and `docs/SHARING.md`; no production seed server/crawler was added. No Session 007 work, schema
  change or commit. See `sessions/SESSION-006.md`.
- **Session 005 — Launch gate, dependency advisory triage and exposure controls (2026-12-24).** Confirmed
  and enforced the launch gate in config validation and runtime start/metadata/endpoint paths (`wide`
  requires strict; public DNS-seed/DHT blocked under `local_only`; static/private peers preserved) and
  added inert-startup/blocked-path negative tests. Ran a real `cargo-audit` 0.23.0 RustSec scan (DB
  1691 advisories): fixed RUSTSEC-2023-0071 by upgrading `rsa` 0.9.10 to 0.10.0 (adapted crypto
  primitives; PKCS#8/SPKI/key IDs/signatures remain compatible), accepted RUSTSEC-2026-0293
  (`ringbuf 0.4.8` via `librqbit-utp 0.7.0`, unreachable `u8` Drop path) and unmaintained-warning
  RUSTSEC-2026-0543 (`chrono 0.4.46`) in `deny.toml` with owner/evidence/expiry `2027-03-24`;
  `cargo deny --locked check` passes and the `security/dependency-audit` accepted risk is closed in
  `specs/sharing-hardening/release-gate.md`. Added process-wide `global_max_connections` (default 128)
  and `global_connection_rate_per_sec` (default 64) limits shared across sessions/metadata downloads via
  RAII permits and deterministic gate tests, plus the documented/tested plain-HTTP trusted-LAN
  reverse-proxy/firewall exposure contract. Wired one shared `DiscoveryStats` through live discovery
  into admin status JSON (`discovery`, `global_limits`, `exposure`) and extended OpenMetrics from 12 to
  26 fixed count-only signals with whitelisted labels/100-series cap and redaction/saturation tests. No
  Session 006/007 work, schema change or commit. See `sessions/SESSION-005.md`.
- **Session 004 — Key lifecycle, rotation, revocation and tamper matrix (2026-12-24).** Added
  `src/trust/lifecycle.rs` atomic public-only keys-file mutations (`add/list/revoke/retire`) with
  strict validation and preservation/rejection of invalid content; optional strict RFC3339
  `not_after` on `[[keys]]` for planned retirement and structured `retired_key` (plus existing
  `[[revoked]] effective` scheduled revocation); multiple active keys overlap and lifecycle states
  in `trust key list`, `trust inspect`/`verify` policy lines and admin trust status; key add/revoke/
  retire/sign audit in `state/trust-audit.jsonl`; additive admin key endpoints and CLI commands;
  `.arcalink` policy evaluation; full tamper/replay/freshness/relocation/quarantine matrix tests;
  3 MiB bounded 64 KiB streaming test. Recorded deviation: no persisted cross-process checkpoint
  format (bounded streaming, item-level restartable verification documented). Updated docs with
  rotation/overlap/retirement/revocation/re-sign/lost/compromised-key/quarantine runbook and
  RSA-4096-permission/no-external-audit boundary. No schema 1 change, no Sessions 005–007 work, no
  commit. See `sessions/SESSION-004.md`.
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
- **Session 003 — Trust policy, verification before use and quarantine (2026-12-24).** Added
  `[trust]` config and versioned `trust-keys.toml` loader (base64 SPKI DER, RSA-4096, key-id match,
  scopes, revocations, fail-closed), `src/trust/policy.rs` structured evaluation/reasons,
  `src/trust/quarantine.rs` persistent blocked state + append-only audit + same-volume rename with
  read-only/rename fallback and explicit recovery, and `src/trust/enforce.rs` boundary helpers.
  Enforced trust before use at seed start, completed swarm download publication (before lock write),
  runner pull install, import/engine update and public serving, with D34 public hiding (`404`),
  quarantined/revoked blocking in every mode and admin visibility retained (plus additive admin
  trust view/recover). Added basic launch gate: wide requires explicit strict trust; public DNS/DHT
  discovery blocked under `local_only`; static peers preserved. Added offline tests across all
  boundaries and updated docs; no schema 1 changes or commits. See `sessions/SESSION-003.md`.
- **Session 002 — Signed lock sidecars, `.arcalink` and trust CLI (2026-12-24).** Added
  `src/trust/payload.rs` (canonical trust file lists/timestamps/atomic write),
  `src/trust/sidecar.rs` (strict signed lock envelope, atomic writable-volume sidecar storage at
  `00_meta/trust/items/<id>.json`, read-only refusal, item/lock/files/content-root verification,
  target-relocation support, `TrustState`/`TrustStatus`), and `src/trust/arcalink.rs` (canonical
  `arca.arcalink.v1` descriptor sign/parse/verify, unknown-field tolerance, local item matching,
  source path sanitization and round-trip). Added additive `arcad trust` CLI (`key generate`,
  `key export-public`, `sign`, `verify`, `inspect`/`status`, `arcalink create`/`verify`/`inspect`),
  optional `verify --trust-public-key` and additive trust status lines on `verify --hash` without
  changing integrity errors/exit behavior. Added docs and tests (shared RSA-4096 test key via
  `OnceLock`, signature/tamper matrix, relocation, old-lock unchanged fixture, golden canonical
  envelope vectors). No policy modes, quarantine, runner/sharing/UI/server behavior or schema 1
  changes; no commit made. See `sessions/SESSION-002.md`.
- **Session 001 — Trust contract and primitives (2026-12-24).** Confirmed D1–D39 against the code
  (no contradiction; RSA-4096 deviation from `RELEASE.md` Ed25519 wording remains recorded for
  Session 007). Added `src/trust/`: domain-separated content root with golden vectors and header-only
  empty-list root (D23/D32), custom deterministic canonical JSON writer (D31), RSA-4096
  RSA-PSS/SHA-256 with fixed 32-byte salt via RustCrypto `rsa` 0.9.10 (D5/D25), PKCS#8 PEM/SPKI
  DER/key-id/base64 helpers, domain separation, streaming bounded-memory file verification and
  old-lock compatibility fixtures/tests. Recorded planned Session 003 enforcement points (D26/D33/
  D34/D37). No manifest/lock schema, config, sharing, runner, server, CLI or policy behavior changed;
  no commit made. See `sessions/SESSION-001.md`.

## Questions and resolutions

| ID | Question | Recorded in | Status |
|---|---|---|---|
| Q1 | Content-root canonicalization | D23, `target-architecture.md` §2.1, `plan.md` S001 | Resolved — domain-separated SHA-256 over sorted `(path, size, sha256)` entries; golden vectors |
| Q2 | Signature placement | D24, `target-architecture.md` §2.2–2.3 | Resolved — sidecar `00_meta/trust/items/<id>.json` and `.arcalink`; lock schema 1 unchanged |
| Q3 | Signing payload serialization | D31, `target-architecture.md` §2.2 | Resolved — canonical JSON (sorted keys, compact UTF-8, deterministic escaping, strings/ints/booleans/arrays/objects, no floats/null) with domain prefix |
| Q4 | Publisher crypto and key format | D5/D25, `target-architecture.md` §6 | Resolved — RSA-4096 RSA-PSS/SHA-256 with fixed 32-byte salt via RustCrypto `rsa`; PKCS#8 PEM private key (0600), SPKI DER public key, `rsa4096:<sha256-spki-hex>` key id, base64 signature; departs from `RELEASE.md` Ed25519 wording (S007 updates) |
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
| Q19 | Trusted key material in keys file | D33, `target-architecture.md` §3 | Resolved — `[[keys]]` carries base64 SPKI DER `public_key`; loader requires RSA-4096 and validates `key_id` matches SHA-256(SPKI DER), fail-closed |
| Q20 | Planned retirement vs revocation | S004, `target-architecture.md` §3/§6 | Resolved — additive optional `not_after` (strict RFC3339) on `[[keys]]` reports `scheduled_retirement`/`retired` and fails with `retired_key`; `[[revoked]] effective` remains revocation (`scheduled_revocation`/`revoked_key`) |
| Q21 | Large-item checkpoint format | S004, `docs/CONFIGURATION.md` | Resolved — no persisted cross-process checkpoint format (SHA-256 midstate not serialized; untrusted checkpoint could bypass verification); bounded 64 KiB streaming and item-level restartable verification documented/tested |
| Q22 | Global sharing connection/rate bounds | S005, `src/sharing/runtime/global.rs`, `docs/CONFIGURATION.md` | Resolved — process-wide gate shared by all sessions/metadata downloads: `global_max_connections=128` (1..=4096) and `global_connection_rate_per_sec=64` (1..=65536) over a deterministic one-second attempt/accept window; RAII permits; per-session limits remain |
| Q23 | Dependency advisory triage | S005, `deny.toml`, `specs/sharing-hardening/release-gate.md` | Resolved — real cargo-audit 0.23.0 scan; RUSTSEC-2023-0071 fixed by `rsa 0.10.0`; RUSTSEC-2026-0293 (ringbuf) and RUSTSEC-2026-0543 (chrono warning) time-boxed accepted risks with owner/evidence/expiry `2027-03-24`; `security/dependency-audit` closed |
| Q24 | DHT announce frequency bound | S006, `src/config.rs`, `src/sharing/runtime/provider.rs`, `docs/DISCOVERY.md` | Resolved — additive `sharing.discovery.dht.announce_interval_secs` (default 900, clamped 60..=86400); per-session cooldown consumed before the network result; static reason labels only in counts/debug logs |
| Q25 | Last verification/check time semantics | S007, `src/trust/status.rs`, `docs/CONFIGURATION.md`, `docs/API.md` | Resolved — `checked_at` + `checked_at_source: "live"` is computed live per evaluation and is not persisted; persisted timestamps remain sidecar `signed_at` and quarantine `blocked_at`; hash integrity alone never `verified` (D19) |
| Q26 | D39 staged gate decision | S007, `specs/trust-layer/release-gate.md` | Resolved — `lan_trusted` opened for explicit trusted static/private LAN pilot (S004+S005 evidence); `strict`/wide release support closed pending named gates (`seed/production-seed-and-operator-service`, `release/external-audit`, `release/windows-ci-observation`, `release/git-hardening-review`, `security/key-store-hardening`, `security/dependency-exceptions`) with accepted risks owner/evidence/expiry `2027-03-24`; defaults unchanged |

## Blockers

- Session 001 completed with no blocker. The RustCrypto `rsa` crate was not pre-cached, but
  `cargo fetch` resolved and downloaded `rsa` 0.9.10 and its dependencies in this environment;
  builds/tests pass offline afterward from the local Cargo cache.
- Session 002 completed with no blocker. Note for Session 003: sidecars/descriptors store only the
  publisher key id (per D25/§2.2–2.3), so cryptographic verification requires an explicit public key
  until the trust-keys policy in Session 003 supplies trusted key records. `verify --hash` reports
  `signed` (not `verified`) when no public key is supplied, preserving D19 and its integrity exit
  behavior.
- Session 003 completed with no blocker. Deviation recorded: `require_for_sharing` and
  `require_for_runner` default to `false` to keep configs without `[trust]` compatible with D26
  `local_only` legacy flows; `lan_trusted`/`strict` always require trusted signatures and explicit
  `true` flags enforce in `local_only`. `verify --hash` still uses an explicit public key; policy
  evaluation does not change its exit behavior.
- Session 001 follow-up (resolved 2026-12-24): `.arcalink` carries `gated` as a boolean; D31 was
  amended to allow booleans (alongside strings/integers/arrays/objects, still no floats/null) and
  the typed canonical writer supports booleans with tests. Lock sidecar payloads contain no booleans.
- Session 004 completed with no blocker. Deviations recorded: optional `not_after` added to
  `[[keys]]` for planned retirement (keeping `[[revoked]] effective` for revocation); no persisted
  cross-process checkpoint format (bounded 64 KiB streaming + item-level restartable verification
  documented instead); keys-file lifecycle rewrites are atomic canonical TOML preserving records
  but not comments/formatting.
- Session 005 completed with no blocker. The environment had network access, so `cargo-audit`
  and `cargo-deny` were installed under `/tmp/arca-tools` and run; RUSTSEC-2023-0071 was fixed by
  moving to `rsa 0.10.0`, and remaining ringbuf/chrono findings are recorded with expiry in
  `deny.toml`. Global limits use a fixed one-second window (documented) and cover inbound accepts
  plus outbound connect attempts; discovery duration is exported as integer microseconds.
- Session 006 completed with no blocker. Deviation/decision recorded: announce cooldown is an
  additive `sharing.discovery.dht.announce_interval_secs` key (default 900, clamp 60..=86400) with a
  per-session pre-network attempt timestamp; effective listener port prefers bound TCP then uTP when
  an ephemeral `:0` bind yields distinct ports; mode permission requires `wide` + `strict` in
  addition to the launch gate. No production seed server/crawler exists or was added (separate
  future spec per `peer-discovery` D20).
- Later gates depend on them:
  - Trust release gate (`RELEASE.md` Phase 2): required before untrusted-peer sharing.
  - `security/dependency-audit`: closed 2026-12-24 by Session 005 with real scan evidence;
    ringbuf/chrono remain time-boxed `deny.toml` exceptions expiring 2027-03-24.
  - Windows CI observation remains an accepted risk until CI is observed.
- Session 007 completed with no blocker. Final verification is green; the staged D39 decision,
  accepted risks (with owner/evidence/expiry `2027-03-24`) and finding triage are recorded in
  `release-gate.md`. Remaining items are external to this program and tracked there as named
  gates/accepted risks: production seed/operator service, external audit, Windows CI/ACL
  observation, git hardening review, passphrase/HSM/OS keyring, and time-boxed dependency
  exceptions. No schema/protocol change, no seed server, no commit.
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
- **Session 001 (2026-12-24):**
  - `cargo fetch` → resolved/downloaded `rsa` v0.9.10, `rand_core` v0.6.4, `base64` v0.22 and
    transitive crates; succeed.
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings; the pre-existing
    `package.homepage` manifest warning did not appear with cargo 1.100.1).
  - `cargo test --all-targets` → success (exit 0): lib unittests 694 passed, 0 failed; main
    unittests 667 passed, 0 failed; no ignored tests.
  - Future sessions must record exact commands and outcomes here and in their session note.
- **Session 002 (2026-12-24):**
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
  - `cargo test --all-targets` → success (exit 0): lib unittests 713 passed, 0 failed, 0 ignored
    (7.16 s); main unittests 715 passed, 0 failed, 0 ignored (includes CLI parse/export tests,
    2.43 s); no ignored tests; one shared RSA-4096 test key.
  - Session note: `sessions/SESSION-002.md`.
- **Session 003 (2026-12-24):**
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
  - `cargo test --all-targets` → success (exit 0): lib unittests 744 passed, 0 failed, 0 ignored
    (5.07 s); main unittests 746 passed, 0 failed, 0 ignored (5.81 s); offline with the shared
    RSA-4096 test key.
  - Session note: `sessions/SESSION-003.md`.
- **Session 004 (2026-12-24):**
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
  - `cargo test --all-targets` → success (exit 0): lib unittests 754 passed, 0 failed, 0 ignored
    (7.47 s); main unittests 757 passed, 0 failed, 0 ignored (6.05 s); offline with shared
    RSA-4096 test keys.
  - Focused development run: `cargo test --lib trust::` → 71 passed, 0 failed (8.19 s).
  - Session note: `sessions/SESSION-004.md`.
- **Session 005 (2026-12-24):**
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
  - `cargo test --all-targets` → success (exit 0): lib unittests 765 passed, 0 failed, 0 ignored
    (28.15 s); main unittests 768 passed, 0 failed, 0 ignored (47.89 s); offline.
  - `cargo install cargo-audit --locked --root /tmp/arca-tools` → success (exit 0;
    cargo-audit 0.23.0 installed outside the repo).
  - `/tmp/arca-tools/bin/cargo-audit audit --file Cargo.lock` before upgrade → exit 1:
    2 vulnerabilities (RUSTSEC-2026-0293 ringbuf 0.4.8, RUSTSEC-2023-0071 rsa 0.9.10) and
    1 warning (RUSTSEC-2026-0543 chrono 0.4.46 unmaintained); RustSec DB 1691 advisories.
  - `/tmp/arca-tools/bin/cargo-audit audit --file Cargo.lock` after `rsa 0.10.0` (final) → exit 1:
    1 vulnerability (RUSTSEC-2026-0293 ringbuf 0.4.8) and 1 warning (RUSTSEC-2026-0543
    chrono 0.4.46) scanning 350 crate dependencies; rsa advisory cleared.
  - `cargo tree -i ringbuf` → `ringbuf v0.4.8 -> librqbit-utp v0.7.0 -> arcad`;
    `cargo tree -i chrono` → `arcad` + `librqbit-dht v9.1.0`.
  - `cargo install cargo-deny --locked --root /tmp/arca-tools` → success (exit 0;
    cargo-deny 0.22.3).
  - `/tmp/arca-tools/bin/cargo-deny --locked check` → success (exit 0;
    `advisories ok, bans ok, licenses ok, sources ok`).
  - Session note: `sessions/SESSION-005.md`.
- **Session 006 (2026-12-24):**
  - `cargo fmt --all` → success (exit 0).
  - `cargo fmt --all -- --check` → success (exit 0).
  - `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
  - `cargo test --all-targets` → success (exit 0): lib unittests 776 passed, 0 failed, 0 ignored
    (22.16 s); main unittests 779 passed, 0 failed, 0 ignored (16.73 s); offline; 11 new tests
    (session announce input, provider gate/cooldown/privacy, pipeline recording fixture, effective
    bound port, manager announce/trust/startup-gate coverage).
  - `/tmp/arca-tools/bin/cargo-deny --locked check` → success (exit 0; `advisories ok, bans ok,
    licenses ok, sources ok`; no dependency change).
  - Session note: `sessions/SESSION-006.md`.
- **Session 007 (2026-12-24):**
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
  - Session note: `sessions/SESSION-007.md`; release gate: `release-gate.md`.

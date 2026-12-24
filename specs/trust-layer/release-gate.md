# Release gate report — trust layer and untrusted-peer launch gates

**Date:** 2026-12-24
**Branch:** `feat/trust-layer`
**Crate version:** `0.7.0` (unchanged; the trust layer is additive and does not
require a semver bump in this program)
**Gate model:** D21/D39 — a gate is **pass**, **fail**, or **accepted risk** with
owner role, rationale, evidence and expiry. This report records the status at the
end of Session 007. It does not replace the per-session notes.

## Gate summary

| Gate | Result | Evidence |
|---|---|---|
| Content root / canonical JSON golden vectors | **Pass** | S001/S002 frozen byte vectors, ordering/escaping/type rules, streaming and relocation tests |
| RSA-4096 key format and signatures | **Pass** | S001/S005 RSA-PSS/SHA-256 fixed 32-byte salt, `rsa 0.10.0`, PKCS#8/SPKI/key-id tests, redaction and permission tests |
| Signed sidecar and `.arcalink` | **Pass** | S002 round-trip/tamper/unknown-field/relocation matrices; S004 full tamper/replay matrix |
| Policy enforcement and boundaries | **Pass** | S003 boundary tests for seeding, swarm completion, runner, import/update and public serving; D34 visibility |
| Rotation / overlap / retirement / revocation / replay | **Pass** | S004 lifecycle, overlap, `retired_key`/`revoked_key`, freshness/current-revision and replay tests |
| Quarantine / audit / fallback / recovery | **Pass** | S003/S004 same-volume rename, collision, read-only/rename-failure fallback, explicit restore, no lock/manifest rewrite |
| Old-archive compatibility | **Pass** | S001/S002/S007 old-lock fixtures; manifest/lock schema 1 unchanged |
| Launch gate negatives and inert startup | **Pass** | S005/S006 config + runtime rejects, inert startup, blocked discovery/metadata paths |
| Dependency advisory triage | **Pass with time-boxed exceptions** | S005 real `cargo-audit 0.23.0` scan; `rsa 0.10.0` fix; ringbuf/chrono accepted risks in `deny.toml` |
| Exposure and global connection/rate limits | **Pass** | S005 global limits, deterministic tests, reverse-proxy/firewall exposure contract |
| Discovery metrics and announce gates | **Pass** | S005 26 fixed count-only signals, cap/redaction tests; S006 all-branch announce/cooldown/privacy tests |
| Seed operator readiness | **Pass (contract only)** | S006 docs and offline loopback seed fixture; no production seed server/crawler |
| Trust UX, admin status and controls | **Pass** | S007 per-item status API/CLI/admin/UI tests, audited re-verify/sign/recover, EN/IT strings |
| Docs/release wording | **Pass on Linux; Windows CI unobserved** | S007 docs sweep, RSA-4096 `RELEASE.md` wording, accepted risks; Windows not observed here |

## 1. Content root, canonical JSON and RSA-4096 primitives (S001/S005)

- Domain-separated content root over sorted canonical `(path, size, sha256)`
  entries with golden vectors for single file, multi-file order independence,
  unicode paths, empty file, empty git header-only root (D23/D32) and strict
  path/hash/collision validation.
- Custom deterministic canonical JSON writer (D31): sorted keys, compact UTF-8,
  minimal/deterministic escaping, integers/strings/booleans/arrays/objects only,
  no floats/null/duplicate keys; frozen byte vectors for lock and `.arcalink`
  envelopes.
- RSA-4096 RSA-PSS/SHA-256 with fixed 32-byte salt (D5/D25); PKCS#8 PEM private
  key (mode `0600` on Unix), SPKI DER public key, `rsa4096:<sha256-spki-hex>`
  key id, base64 signature; wrong key/tamper/wrong domain/bad base64 failures;
  private-key debug redaction and permission tests.
- Dependency upgrade RUSTSEC-2023-0071 fix: `rsa` 0.9.10 -> 0.10.0 with adapted
  primitives; golden/round-trip vectors remain compatible (S005).
- Streaming verification uses a fixed 64 KiB buffer and a 3 MiB test proves
  bounded chunks, root match, tamper detection and restartable item-level
  verification (S004). No persisted cross-process checkpoint is claimed.

Evidence: [SESSION-001](sessions/SESSION-001.md),
[SESSION-004](sessions/SESSION-004.md),
[SESSION-005](sessions/SESSION-005.md), `src/trust/{content_root,canonical_json,crypto,verify}.rs`.

## 2. Signed lock sidecar and `.arcalink` (S002/S004/S007)

- Additive sidecar at `00_meta/trust/items/<id>.json`, atomic writes on writable
  volumes only, read-only refusal, strict schema 1 with `deny_unknown_fields`,
  target excluded from signed payload (D6) and relocation support.
- `.arcalink` descriptor (`arca.arcalink.v1`) round-trip, unknown-field
  tolerance, local item match, source path sanitization, malformed/missing/
  mismatched/wrong-domain rejection; manual local ingestion only (D36).
- Tamper matrix: modified file, reordered list, truncated lock/sidecar,
  extra/missing file, changed revision/source/content root/total bytes, wrong
  key, revoked/retired key, replay/older signature freshness/current revision,
  malicious/unsafe path, missing signature, unknown mode, malformed JSON and
  target relocation.
- S007 API test confirms `/api/items/{id}` keeps the additive `trust.sidecar`
  field alongside the unified status and that admin sign updates only the
  sidecar (lock and manifest bytes unchanged).

Evidence: [SESSION-002](sessions/SESSION-002.md),
[SESSION-004](sessions/SESSION-004.md),
[SESSION-007](sessions/SESSION-007.md), `src/trust/{sidecar,arcalink,payload}.rs`.

## 3. Policy, verification before use and visibility (S003/S004/S007)

- Additive `[trust]` (default `local_only`) and versioned
  `config/trust-keys.toml` (`schema = 1`, base64 SPKI DER RSA-4096, derived key
  id match, scopes, `not_after`, revocations, private-material rejection,
  fail-closed).
- Structured policy reasons (`trusted`, `unsigned`, `unknown_key`,
  `revoked_key`, `retired_key`, `signature_mismatch`, `content_mismatch`,
  `malformed_descriptor`, `quarantined`, `freshness_stale`,
  `revision_mismatch`, `scope_mismatch`).
- Enforcement before use at seed start, completed swarm download publication,
  runner pull install, import/update and public serving; D34 public hiding
  (`404`) in `lan_trusted`/`strict`, admin still sees all items, quarantined/
  revoked/retired/tampered blocked in every mode; default `local_only` preserves
  legacy local/static flows with `require_for_sharing`/`require_for_runner`
  default false.
- S007 unified per-item status (`unsigned`, `unverified`, `verified`, `revoked`,
  `retired`, `tampered`, `quarantined`) exists in `src/trust/status.rs`; hash
  integrity alone is never `verified`. `checked_at` is a live per-response
  timestamp (`checked_at_source: "live"`, not persisted); `signed_at` and
  `blocked_at` are persisted. Public item API, admin trust view (all items +
  counts), CLI (`trust verify`/`inspect`, `verify --hash`, `info`) and web UI
  (item detail + admin Overview/Sharing) expose it. Admin re-verify/sign/
  recover/key lifecycle actions are audited and never return private keys/tokens.

Evidence: [SESSION-003](sessions/SESSION-003.md),
[SESSION-004](sessions/SESSION-004.md),
[SESSION-007](sessions/SESSION-007.md), `src/trust/{policy,enforce,status}.rs`,
`src/admin.rs`, `src/server.rs`, `src/main.rs`.

## 4. Key lifecycle, quarantine and recovery (S003/S004)

- Overlapping active keys during rotation; explicit `not_after` retirement
  (`scheduled_retirement` -> `retired_key`) and `[[revoked]] effective`
  revocation (`scheduled_revocation` -> `revoked_key`); re-sign flow; lost-key
  and compromised-key runbooks; public-only atomic keys-file mutations that
  reject invalid/private content without rewriting.
- Quarantine is same-volume atomic rename `<target>.trust-bad-<stamp>` with
  collision suffix, append-only `state/trust-audit.jsonl` and persistent
  `state/trust-state.json`; read-only/disabled/rename-failure fallback records
  audit and blocks without deleting/moving, never re-baselines lock/manifest,
  never creates an early valid lock; explicit recovery with optional restore is
  audited and idempotent; repeat quarantine does not duplicate audit.
- Lifecycle/sign/re-sign/verify/recover audit events; private keys never enter
  archive, `.arcalink`, logs, metrics, config backups, admin responses or git.

Evidence: [SESSION-003](sessions/SESSION-003.md),
[SESSION-004](sessions/SESSION-004.md), `src/trust/{lifecycle,quarantine}.rs`.

## 5. Old-archive compatibility (S001/S002/S007)

- Manifest schema 1 and lock schema 1 are unchanged; old lock fixtures load,
  derive the expected content root and remain `unsigned` without sidecars.
- Sidecars/descriptors are optional; old archives keep loading locally in
  `local_only` and are never silently trusted. Old-config tests confirm missing
  `[trust]` defaults to `local_only` with safe flags and keys-file resolution.
- S007 kept existing API fields/routes additive (`trust.sidecar` still present;
  catalog/public/config routes unchanged; defaults unchanged).

## 6. Launch gate, exposure and dependencies (S005/S006/S007)

- Defaults remain `sharing.enabled = false`, `trust.mode = "local_only"`,
  persisted master switch off and inert startup (no listener/discovery/network
  at startup). Config validation and runtime start/metadata/endpoint paths
  reject `wide` without `strict` and public DNS-seed/DHT under `local_only`;
  static/private LAN pilot preserved. Negative tests cover inert startup and
  blocked start/metadata/discovery paths.
- Process-wide `global_max_connections` (default 128) and
  `global_connection_rate_per_sec` (default 64) share one deterministic gate with
  RAII permits across sessions/metadata downloads; per-session bounds remain;
  exposure classification and reverse-proxy/firewall contract documented and
  tested.
- Real `cargo-audit 0.23.0` scan (RustSec DB 1691 advisories, 2026-12-24):
  RUSTSEC-2023-0071 fixed by `rsa 0.10.0`; RUSTSEC-2026-0293 (`ringbuf 0.4.8`
  via `librqbit-utp 0.7.0`, unreachable `u8` Drop path) and RUSTSEC-2026-0543
  (`chrono 0.4.46` unmaintained warning) recorded in `deny.toml` with owner,
  evidence and expiry `2027-03-24`. `/tmp/arca-tools/bin/cargo-deny --locked
  check` passes advisories, bans, licences and sources.
- Counts-only discovery observability: admin status JSON + 26 fixed OpenMetrics
  signals, fixed label whitelists, 100-series cap, no addresses/ids/hashes/
  secrets; saturation/redaction/cardinality tests. S006 session-aware DHT
  announce is seed-only, requires allowed verified trust decision, explicit
  `wide` + `strict` and effective bound listener port, consumes per-session
  `announce_interval_secs` cooldown before network result, and logs/counts only
  static labels. Seed operator readiness contract is documented; no production
  seed server/crawler exists or was implemented.

Evidence: [SESSION-005](sessions/SESSION-005.md),
[SESSION-006](sessions/SESSION-006.md), `deny.toml`, `src/config.rs`,
`src/sharing/runtime/global.rs`, `src/sharing/manager.rs`, `src/discovery/*`.

## 7. Test counts and commands (S007 final)

- `cargo fmt --all` -> success (exit 0).
- `cargo fmt --all -- --check` -> success (exit 0).
- `cargo clippy --all-targets -- -D warnings` -> success (exit 0, no warnings).
- `cargo test --all-targets` -> success (exit 0): lib unittests 784 passed,
  0 failed, 0 ignored (20.66 s); main unittests 787 passed, 0 failed, 0 ignored
  (19.16 s); offline; no ignored tests.
- `node --check src/web/app.js && node --check src/web/i18n.js` -> success
  (exit 0).
- `/tmp/arca-tools/bin/cargo-deny --locked check` -> success (exit 0;
  `advisories ok, bans ok, licenses ok, sources ok`; no dependency change in
  S007; duplicate-entry warnings only).

Per-session test counts: S001 lib 694 / main 667; S002 lib 713 / main 715;
S003 lib 744 / main 746; S004 lib 754 / main 757; S005 lib 765 / main 768;
S006 lib 776 / main 779; S007 lib 784 / main 787. All runs offline (except the
S005 dependency scan) and deterministic.

## 8. Staged D39 gate decision

The D39 evidence criteria and gate decision are recorded explicitly:

- **`lan_trusted` — OPENED for the explicit trusted static/private LAN pilot.**
  Required S004 trust/tamper/rotation/revocation evidence and S005 dependency/
  exposure evidence are present and green. Defaults remain unchanged
  (`sharing.enabled = false`, `trust.mode = "local_only"`); sharing stays
  experimental/off by default, and opening still requires explicit config +
  persisted switch + item opt-in. Public DNS/DHT exposure and untrusted peers
  remain gated; see the accepted risks below.
- **`strict` / wide public/untrusted-peer release support — CLOSED pending
  named gates.** S006 announce/seed-readiness and S007 evidence are complete for
  the in-tree explicit-opt-in path, but release support is not claimed because
  the following named gates remain open (also recorded as accepted risks):
  - `seed/production-seed-and-operator-service` (production seed/crawler/hosting
    and external seed operations remain a separate future spec; no external seed
    was operated or observed);
  - `release/external-audit` (no external security audit);
  - `release/windows-ci-observation` (Windows CI/ACL not observed here);
  - `release/git-hardening-review` (pinned commit/hook/submodule/LFS checkout
    hardening remains outside this program);
  - `security/key-store-hardening` (no passphrase/OS keyring/HSM; file
    permissions and operator backup are the boundary);
  - `security/dependency-exceptions` (`ringbuf`/`chrono` time-boxed exceptions
    expire `2027-03-24`).
  The explicit `wide` + `strict` configuration path and its launch-gate and
  announce tests remain gated and are not advertised as release-supported.
  No default was changed and the launch gate was not weakened.

## Accepted risks

| Gate / risk | Owner role | Rationale | Evidence | Expiry |
|---|---|---|---|---|
| `release/external-audit` | security maintainer | Internal review, offline tamper/policy tests and documented risks substitute for an external audit in this program; no external audit claim is made. | This report; [SESSION-007](sessions/SESSION-007.md); `SECURITY.md` | 2027-03-24 |
| `security/key-store-hardening` | security maintainer | No passphrase-protected key store, OS keyring or HSM; RSA-4096 PKCS#8 PEM file permissions (`0600` Unix, explicit Windows ACL) and operator backups are the boundary. | `src/trust/crypto.rs` tests; `docs/CONFIGURATION.md`; `SECURITY.md` | 2027-03-24 |
| `release/windows-ci-observation` | release engineering | Local Linux gates pass; Windows target/CI and Windows ACL behavior were not observed here. CI matrix still defines Windows; no green Windows run is claimed. | `.github/workflows/ci.yml`; [SESSION-007](sessions/SESSION-007.md) | 2027-03-24 |
| `release/git-hardening-review` | maintainer / release engineering | `RELEASE.md` Phase 2 lists git hardening (pinned checkout, no hook execution, no submodule/LFS surprises); that review is outside the trust-layer program and remains an explicit Phase 2 release condition. | `RELEASE.md` Phase 2 status note; [SESSION-007](sessions/SESSION-007.md) | 2027-03-24 |
| `seed/production-seed-and-operator-service` | release engineering / seed operations (future spec) | A production seed server, crawler, hosting automation and external seed operations are out of scope per `specs/peer-discovery` D20; only the contract, offline fixture and gated announce wiring exist. | `docs/DISCOVERY.md`; [SESSION-006](sessions/SESSION-006.md) | 2027-03-24 |
| `security/dependency-exceptions` (`ringbuf`/`chrono`) | dependency/security maintainer | `ringbuf 0.4.8` RUSTSEC-2026-0293 and unmaintained `chrono 0.4.46` RUSTSEC-2026-0543 are time-boxed in `deny.toml`; `rsa 0.10.0` fixed RUSTSEC-2023-0071. | `deny.toml`; `/tmp/arca-tools/bin/cargo-deny --locked check`; [SESSION-005](sessions/SESSION-005.md) | 2027-03-24 |
| `security/no-external-audit-claim` | security maintainer | Docs/release notes state residual risks and that checksums/signatures are provenance/integrity, not legal permission or an external audit. | `SECURITY.md`; `RELEASE.md`; `README.md`; S007 docs sweep | 2027-03-24 |

The existing sharing-hardening accepted risks (`soak/request-queue-depth`,
`release/windows-ci-observation`, optional out-of-matrix qBittorrent
observation) remain recorded in
[`specs/sharing-hardening/release-gate.md`](../sharing-hardening/release-gate.md);
`security/dependency-audit` there is closed by S005.

## Finding triage

| Finding | Source | Status |
|---|---|---|
| Content-root/canonical JSON ambiguity | S001 design review | **Closed** — frozen golden vectors and strict type/escaping/order tests |
| RSA-4096 deviation from `RELEASE.md` Ed25519 wording | S001/S007 docs review | **Closed** — D5/D25 rationale recorded; `RELEASE.md` updated in S007 |
| Sidecar/descriptor malformed/tamper/relocation gaps | S002/S004 tests | **Closed** — strict validation and tamper/relocation matrix |
| Retired keys could remain accepted | S004 design review | **Closed** — explicit `not_after` and fail-closed `retired_key` |
| No persisted cross-process verification checkpoint | S004 decision | **Accepted limitation** — bounded 64 KiB streaming + item-level restartable verification documented/tested (not a claim) |
| rsa Marvin Attack (RUSTSEC-2023-0071) | S005 RustSec | **Fixed** — upgraded `rsa` 0.9.10 -> 0.10.0 |
| ringbuf Drop-panic double free (RUSTSEC-2026-0293) | S005 RustSec | **Accepted risk** — unreachable `u8` path via `librqbit-utp 0.7.0`; `deny.toml`, expires 2027-03-24 |
| chrono unmaintained (RUSTSEC-2026-0543) | S005 RustSec | **Accepted warning** — no fixed release; `deny.toml`, expires 2027-03-24 |
| Wide/strict untrusted-peer release support | S007 staged gate review | **Closed pending named gate** — `lan_trusted` pilot opened; strict/wide not release-supported until named external/operational gates close |
| No external audit / Windows CI unobserved / git hardening / seed ops | S007 release review | **Accepted risks** — table above with owner, evidence, expiry |
| Untriaged findings | S007 review | **None** |

## Forbidden-change check

The session inspected the branch diff from `main` and the S007 working tree.
Manifest schema 1 and lock schema 1 are unchanged; public routes remain
read-only and existing item/lock/config fields are preserved; `sharing.enabled`
and `trust.mode = local_only` remain the defaults; no tracker, relay, hole
punching, v2/hybrid, anonymity transport, production seed server or crawler was
added; no private keys/secrets were added to archives, logs, metrics,
`.arcalink`, config backups, git or admin responses; no verification was moved
after use and no silent re-baseline/delete of quarantined sources was introduced.
Details and exact commands are in [SESSION-007](sessions/SESSION-007.md).

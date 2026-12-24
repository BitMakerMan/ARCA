# SESSION-005 — Launch gate, dependency advisory triage and exposure controls

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md`
  §8.2–8.3, `../plan.md` Session 006 and this note before changing anything.
- Session 005 completed launch-gate hardening and negative tests, dependency
  advisory triage (including the `rsa 0.10.0` upgrade that fixed
  RUSTSEC-2023-0071), process-wide connection/rate bounds, the documented
  exposure contract and counts-only discovery observability (admin status JSON
  plus 26 fixed OpenMetrics signals).
- Session 006 is next: wire session-aware DHT announce gating
  (`AnnounceInput` must not stay lookup-only), bound announce frequency, test
  each shared/verified/mode/port/trust branch, and document the seed operator
  readiness contract per `peer-discovery` D20. Do not implement a seed server.
- Keep the launch gate closed by default and do not implement Session 007 UI,
  final release-gate assembly or `RELEASE.md` Ed25519 wording changes here.
- Do not commit unless asked. Re-run `cargo fmt --all`,
  `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test --all-targets` (and `cargo deny --locked check` if available),
  then update progress/plan/prompt/note.

## Objective

Execute plan Session 005: close operational security gaps that do not require
trust artifacts to be deployed while keeping untrusted-peer exposure closed —
confirm/enforce the launch gate in config and runtime start paths, run and triage
a real dependency advisory scan, add bounded process-wide sharing
connection/rate limits with a tested reverse-proxy/firewall exposure contract,
and expose counts-only discovery observability with tests for shape, labels,
cardinality and redaction.

## Plan tasks attempted

- [x] Confirm and enforce the launch gate in config validation and start paths
      (D37): default sharing off, wide/public discovery blocked for untrusted
      peers until trust gates pass; explicit errors and docs.
- [x] Run `cargo audit`/RustSec (or document the tool cannot run offline),
      triage every finding into fix or accepted risk with
      owner/rationale/evidence/expiry; update `deny.toml`/release notes and
      close `security/dependency-audit` where evidence supports it.
- [x] Implement the exposure/rate-limit posture (D38): add bounded in-process
      global connection/rate limits for the sharing listener and document/test
      the mandatory reverse-proxy/firewall contract for any non-loopback/wide
      exposure; keep existing per-session limits.
- [x] Expose counts-only discovery observability on the admin plane:
      seed/DHT/PEX counts, failures, timeouts, fallbacks, caps; fixed
      labels/series cap; no addresses/ids/hashes/secrets in metrics; tests for
      shape/redaction/cardinality.
- [x] Add negative tests proving startup remains inert and banned modes/peers
      cannot start while the gate is closed.
- [x] Update docs (`SHARING.md`, `DISCOVERY.md`, `CONFIGURATION.md`,
      `SECURITY.md`, release notes/CHANGELOG) and progress/plan/prompt/note.

## Changes

- `src/config.rs` — added `enforce_launch_gate` / `enforce_runtime_launch_gate`
  structured checks, normalized launch-gate validation, additive
  `[sharing] global_max_connections` (default `128`, clamp `1..=4096`) and
  `global_connection_rate_per_sec` (default `64`, clamp `1..=65536`), exposure
  helpers (`listen_is_loopback`, `requires_reverse_proxy_or_firewall`) and tests
  for defaults/clamps, explicit opt-in, runtime wide rejection and exposure
  classification.
- `src/sharing/manager.rs` — repeated the runtime launch guard in seed start,
  metadata downloads and endpoint construction; shared one manager-owned
  `DiscoveryStats` into every `LiveEndpoints`; added `discovery`,
  `global_limits` and `exposure` to `SharingStatus`/JSON; wired runtime global
  limits from config; added inert-startup (no bound listener/no discovery),
  blocked-discovery-path and shared-discovery-stats/JSON tests.
- `src/sharing/runtime/global.rs` (new) — process-wide
  `GlobalConnectionGate` with concurrency cap, deterministic one-second
  connection-attempt/accept window, RAII permits and counts-only snapshot;
  deterministic injected-time tests for concurrency and rate bounds.
- `src/sharing/runtime/{limits,mod,orchestrator,driver}.rs` — added global limit
  fields/methods, one gate per `SharingRuntime` shared by every session, gate
  checks on outbound connect attempts and inbound accepts, permits held by peer
  tasks and released on disconnect/stop, and `global_limits()` snapshot.
- `src/sharing/runtime/provider.rs`, `src/discovery/pipeline.rs` — added
  `LiveEndpoints::from_config_with_stats` / `LiveDiscovery::from_config_with_stats`
  so discovery counters accumulate across sessions instead of per ephemeral
  instance.
- `src/discovery/stats.rs` — derived `Serialize` for the counts-only
  `DiscoveryStatsSnapshot` used by admin status JSON.
- `src/admin.rs` — extended OpenMetrics from 12 to **26** fixed families with
  discovery (`lookups`, `endpoints`/`failures` by whitelisted source,
  `pex_dropped`, `dht_fallbacks`, `stage_timeouts`, `caps_hit`, `announces` by
  whitelisted outcome, `duration_microseconds`) and global connection bounds
  (`connections`, `connections_max`, `connection_rate_limit`, `attempts`,
  `rejections` by whitelisted reason); kept fixed labels, 100-series cap,
  counts-only redaction and added snapshot/saturation/malformed-label tests.
- `src/sharing/settings.rs` — exposed the additive global limit keys in the
  default sharing block, structured view and structured save path.
- `src/trust/crypto.rs`, `src/trust/policy.rs` — migrated from `rsa 0.9.10` to
  `rsa 0.10.0` (RUSTSEC-2023-0071 fix): `PrivateKey`/`PublicKey`, `SysRng`,
  PSS over `rsa::sha2::Sha256`, `bit_width()` key-size validation; preserved
  PKCS#8/SPKI format, key id and signatures.
- `Cargo.toml`, `Cargo.lock` — `rsa = "0.10"` (resolved 0.10.0),
  `getrandom` with `sys_rng`, removed direct `rand_core 0.6` and obsolete
  `num-bigint-dig` dev profile override; lock updates for RSA 0.10 transitive
  crates.
- `deny.toml` — documented Session 005 advisory triage and time-boxed accepted
  risks (owner/evidence/expiry `2027-03-24`) for ringbuf RUSTSEC-2026-0293 and
  chrono RUSTSEC-2026-0543; rsa advisory removed by the upgrade.
- `docs/SHARING.md`, `docs/DISCOVERY.md`, `docs/CONFIGURATION.md`,
  `SECURITY.md`, `README.md` — documented launch-gate defaults and negative
  behavior, global limits, exposure/reverse-proxy/firewall contract, 26-signal
  metrics and discovery counters, dependency triage outcome and remaining
  advisory exceptions; corrected DISCOVERY privacy text to note announce is not
  wired in this cut.
- `CHANGELOG.md`, `docs/RELEASE-NOTES.md` — added an Unreleased trust-layer
  hardening entry limited to implemented Session 005 behavior (no release-gate
  or Session 006 claims).
- `specs/sharing-hardening/release-gate.md` — closed
  `security/dependency-audit` with real scan evidence, recorded rsa fix and
  ringbuf/chrono time-boxed exceptions, and noted the metrics extension.
- `specs/trust-layer/{plan.md,progress.md,NEXT-SESSION-PROMPT.md,README.md}`
  and this note — Session 005 bookkeeping and Session 006 refresh.

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 765 passed, 0
  failed, 0 ignored (28.15 s); main unittests 768 passed, 0 failed, 0 ignored
  (47.89 s); offline; includes all new launch-gate/global-limit/discovery-metric
  and RSA 0.10 migration tests.
- `cargo install cargo-audit --locked --root /tmp/arca-tools` → success (exit
  0; installed cargo-audit 0.23.0 outside the repo).
- `/tmp/arca-tools/bin/cargo-audit audit --file Cargo.lock` (before rsa
  upgrade) → exit 1: vulnerabilities `RUSTSEC-2026-0293` ringbuf 0.4.8 and
  `RUSTSEC-2023-0071` rsa 0.9.10; warning `RUSTSEC-2026-0543` chrono 0.4.46
  unmaintained; RustSec DB 1691 advisories.
- `/tmp/arca-tools/bin/cargo-audit audit --file Cargo.lock` (after rsa 0.10.0
  upgrade, final) → exit 1: only vulnerability `RUSTSEC-2026-0293` ringbuf
  0.4.8; warning `RUSTSEC-2026-0543` chrono 0.4.46 unmaintained; scanning 350
  crate dependencies; rsa advisory gone.
- `cargo tree -i ringbuf` → `ringbuf v0.4.8 -> librqbit-utp v0.7.0 -> arcad`;
  `cargo tree -i chrono` → direct + `librqbit-dht v9.1.0`.
- `cargo install cargo-deny --locked --root /tmp/arca-tools` → success (exit 0;
  cargo-deny 0.22.3).
- `/tmp/arca-tools/bin/cargo-deny --locked check` → success (exit 0;
  `advisories ok, bans ok, licenses ok, sources ok`; accepted ringbuf/chrono
  entries with expiry `2027-03-24`).

## Decisions and deviations

- **Dependency fix vs acceptance:** RUSTSEC-2023-0071 in the newly added `rsa`
  crate was fixed by upgrading to `rsa 0.10.0` rather than accepting it. The
  migration is internal to `src/trust/crypto.rs`/`policy.rs`; PKCS#8 PEM/SPKI
  DER, `rsa4096:` key IDs, fixed 32-byte RSA-PSS/SHA-256 signatures and golden
  fixtures remain compatible (all trust tests pass). `rsa 0.10` uses digest
  `sha2 0.11` for PSS while the rest of the crate keeps `sha2 0.10` for content
  hashing; no protocol or artifact format changed.
- **Remaining advisories:** `ringbuf 0.4.8` is pulled by `librqbit-utp 0.7.0`
  (latest), which requires `ringbuf ^0.4.7`; the advisory path needs a panicking
  `Drop`, impossible for the `u8` elements used here. `chrono 0.4.46` is an
  unmaintained warning with no fixed release and predates sharing. Both are
  recorded as accepted risks in `deny.toml` with owner role
  `security-review`, rationale/evidence and expiry `2027-03-24`.
- **Global limits design:** additive keys are
  `sharing.global_max_connections` (default 128; clamped 1..=4096) and
  `sharing.global_connection_rate_per_sec` (default 64; clamped 1..=65536). One
  `GlobalConnectionGate` per `SharingRuntime` is shared by every session and
  metadata download; inbound accepted connections and outbound connect attempts
  both consume a slot and a deterministic fixed one-second window token.
  Permits are RAII-held by peer tasks, so disconnect/stop releases them. The
  gate is defense in depth; per-session limits and byte-rate limits remain, and
  the HTTP plane is not given a new global request limiter.
- **Runtime wide guard preservation:** `Config::enforce_runtime_launch_gate`
  rejects `sharing.mode = "wide"` without `trust.mode = "strict"` even when
  `sharing.enabled` was constructed false outside `Config::load`, preserving
  the existing runtime test while config validation continues to apply the
  public-discovery checks only when sharing is enabled.
- **Discovery stats sharing:** the manager owns one `DiscoveryStats` and passes
  a clone into each `LiveEndpoints`/`LiveDiscovery`; admin status JSON adds
  `discovery`, `global_limits` and `exposure`; OpenMetrics grows from 12 to 26
  fixed families (duration exported as integer microseconds to keep numeric
  samples bounded), with no addresses/ids/hashes/secrets and the 100-series cap
  retained.
- **Exposure contract:** Arca remains plain-HTTP/trusted-LAN by default; the
  non-loopback/wide reverse-proxy/firewall contract is documented in
  `docs/SHARING.md`/`SECURITY.md`/`README.md` and represented by the
  `exposure` status summary and config helper tests; no TLS/proxy code was
  added.

## Blockers / failures

- None. Network access was available, so `cargo-audit`/`cargo-deny` were
  installed under `/tmp/arca-tools` and executed; no environment limitation
  remains for the dependency scan.

## Open questions

- None blocking Session 006. Session 006 should confirm the session-aware
  announce frequency bound and metrics/log privacy for announce attempts using
  the existing counts-only counters.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no —
  `src/archive.rs` untouched; RSA upgrade preserves key IDs, SPKI DER, PKCS#8
  PEM and signature/integrity formats (golden and old-lock fixtures pass).
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity,
  seed server) added: no — no protocol/discovery feature added; announce wiring
  remains lookup-only pending Session 006.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened:
  no — defaults remain `sharing.enabled=false`, `trust.mode=local_only`,
  master switch off; config and runtime guards were tightened/tested, not
  weakened.
- Private key, secret, peer address, file content or unbounded identifier leaked
  into logs, metrics, status, `.arcalink` or artifacts: no — new metrics are
  counts-only with fixed labels/cap; discovery snapshot has only counts/duration;
  no keys or peer identifiers were added to logs/artifacts.
- Verification happened after seeding/downloading/serving/installing instead of
  before use: no — existing trust enforcement boundaries were not changed.
- A failed verification was silently re-baselined or deleted the only source:
  no — quarantine/lock/manifest behavior unchanged.
- A heavy or flaky test was added to the fast PR CI loop: no — all new tests are
  offline/deterministic (injected `Instant` for rate windows; loopback socket
  reuse check); full suite completes in tens of seconds.
- An interop or network claim was made without a recorded version/artifact/
  command: no — no interop/network claim; only recorded local cargo-audit/
  cargo-deny commands and outputs.
- A finding was left untriaged: no — two RustSec vulnerabilities + one warning
  triaged (RUSTSEC-2023-0071 fixed, RUSTSEC-2026-0293/RUSTSEC-2026-0543
  accepted with owner/evidence/expiry); fmt/clippy/tests/deny clean.
- A fix changed existing protocol/archive/public-plane behavior instead of being
  additive: no — changes are additive config/status/metrics/runtime guards;
  existing configs load with defaults and public-plane behavior is unchanged.

## Next task

Session 006, task 1: replace `AnnounceInput::lookup()` in the live provider with
a session-aware announce input gated by shared + verified + mode-permitted +
effective listener port, then add branch/privacy tests and document the seed
operator readiness contract (no seed server implementation).

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (uncommitted working tree as requested)
- Date: 2026-12-24
- Session note created by: opencode (Session 005 implementation)

# Context: Arca before the Trust layer

This document records the baseline studied on 2026-12-24 against `main` (release line 0.7.0) before
any code change for the trust-layer program. It is specific about files and contracts so a later
session does not have to rediscover them. The target design is in
[`target-architecture.md`](target-architecture.md).

---

## 1. Current state

Arca is one Rust executable with three planes:

- `arcad` binary with HTTP server, embedded web UI, admin console, download engine, index,
  documentation pipeline, release/blob layer, runner client and sharing runtime;
- configuration in `config/arca.toml` and `config/state/`;
- archive data in volumes with `manifest.json`, `00_meta/` and content folders.

The public plane is read-only; the admin plane is separate and protected by loopback or admin token.
There is no database, no external runtime, and no mandatory network access at startup.

### Manifest and lock

`src/archive.rs` defines:

- `Manifest` schema 1 (`MANIFEST_SCHEMA = 1`) with item fields `id`, `kind`, `repo`, `target`,
  `revision`, `tier`, `license`, `gated`, `redistributable`, `format`, `size_gb`, `allow`, `ignore`,
  `select`, `docs`, `tags`, `variant`;
- `Lock` with `id`, `repo`, `repo_type`, `commit`, `revision_requested`, `downloaded_at`,
  `source_url`, `source_revision_url`, `target`, `total_bytes`, `files: [{path, size, sha256}]`,
  optional `selection`, `repo_meta`, `piece_size`, `pieces`, `piece_protocol`, `info_dict`.

Locks are written last and atomically after files verify. The lock is the completion proof, not an
authenticity proof: anyone who can write files can write consistent hashes. There is no signature,
publisher identity or content root over the file list.

### Verification and quarantine today

- `src/metainfo/canonical.rs` normalizes paths and builds a canonical file layout.
- `src/metainfo/persist.rs::verify_item` verifies files/pieces against the lock; `backfill` derives
  piece fields for complete locks.
- `src/import.rs` hashes files, detects conflicts and renames conflicting files as `.bad-<timestamp>`
  (`quarantine()`); `src/hf.rs` does the same for mismatched download targets.
- `verify_item` proves bytes match the lock. It does not prove the lock was issued by a trusted
  publisher, and existing import quarantine is a filename collision mechanism, not a trust
  quarantine with an audit/policy state.

### Sharing and runtime

- `src/sharing/policy.rs` evaluates licence/`gated`/`redistributable` and records fingerprinted
  acknowledgements in `state/sharing.json` schema 2. It is a redistribution guardrail, not legal
  verification.
- `src/sharing/manager.rs` owns global master switch, per-item opt-in, session start/stop, listener
  binding, bounded metadata download and status. `sharing.start` binds the listener per session; only
  one live session can own `sharing.listen` at a time (`docs/SHARING.md`).
- `src/sharing/runtime/provider.rs` exposes `CombinedEndpoints` (static peers first, then live
  discovery). `LiveEndpoints::endpoints()` always calls discovery with `AnnounceInput::lookup()`
  (`provider.rs:85`), so the live path never announces to DHT.
- `src/sharing/runtime/driver.rs` spawns a discovery loop (`driver.rs:440`) that refreshes endpoints
  every 60 s (`limits.rs::discovery_refresh`); PEX only activates after the first connected peer.
- `src/sharing/reachability/` maps ports only with `mode = wide`, explicit opt-in, finite leases.
- `docs/SHARING.md` and `README.md` warn that P2P sharing is experimental, must stay off until the
  Trust-layer review, and untrusted peers are not supported. `SECURITY.md` states the same.

### Discovery and bootstrap

- `src/discovery/` implements DNS seed (`dns.rs`), Mainline DHT (`dht.rs`), PEX (`pex.rs`), peer set
  (`peer_set.rs`), pipeline (`pipeline.rs`) and stats (`stats.rs`).
- Config defaults: `sharing.enabled=false`; when sharing is enabled with the default
  `dns_seed.enabled=true`, `dns_seed.host` is required (`config.rs:707-710`); DHT defaults to public
  bootstrap routers (`config.rs:393-399`); `mode = lan` does not disable DNS/DHT.
- Discovery has no LAN mDNS/broadcast. Bootstrap today is static `sharing.peers`, a private DNS seed
  or configured DHT bootstrap nodes.
- No production seed server/crawler exists (`specs/peer-discovery` D20); the DNS seed contract is
  validated only with a fixture and carries no swarm key.
- `DiscoveryStats` exists and is count-only, but `SharingStatus` / admin metrics do not expose it
  (`manager.rs::status`), so bootstrap failures are hard to diagnose.

### Security and hardening baseline

- `specs/sharing-hardening/release-gate.md` reports passes for parsers/fuzzing, 16/16 required
  interop cells, soak, crash/restart, security review and observability.
- Accepted risks: `soak/request-queue-depth`, `security/dependency-audit` (no `cargo audit`/RustSec
  scan executed), `release/windows-ci-observation`, an out-of-matrix qBittorrent encryption
  observation, and status JSON retaining ids/endpoints.
- `SECURITY.md` residual risks: plain HTTP, admin token in `sessionStorage`, query-string tokens,
  `ringbuf` advisory, unmaintained `chrono`, no global rate limiting, MSE/PE is not authentication,
  release artifacts are checksummed but not signed, no external audit, no Trust layer.
- `RELEASE.md` defines Phase 2 "Arca Trust" (content root, Ed25519-signed locks, `.arcalink`, trust
  policy, verification before sharing/downloading, quarantine, rotation/revocation, git hardening,
  tamper tests) and makes it an entry criterion for Phase 3 "Arca Share". The operator decision for
  this program replaces Ed25519 with **RSA-4096 (RSA-PSS/SHA-256)**; Session 007 updates the
  `RELEASE.md` wording and records the deviation (D5/D25).

### Runner and public plane

- `src/runner.rs` (`arcad runner pull`) reads public API, verifies every blob size/SHA-256, resumes
  partial blobs and writes the Ollama manifest last. It trusts size/hash and the Arca server; there is
  no publisher signature check.
- `src/server.rs` serves only complete items; public routes are read-only. An item with a lock is
  served even if untrusted; there is no trust status field yet.

### Configuration

`src/config.rs` uses `#[serde(default)]` + `Default` on every section and validates in
`Config::load`. Additive optional sections load old files unchanged. Relevant keys are
`[sharing]`, `[sharing.discovery.*]`, `[sharing.reachability]` and `[registry]`. Existing keys and
semantics must be preserved.

---

## 2. Vocabulary and model

| Term | Meaning |
|---|---|
| **Integrity** | Bytes match a hash or piece root (SHA-256/SHA-1). |
| **Trust / provenance** | A signature by a publisher key that the local policy trusts. |
| **Content root** | Deterministic, versioned SHA-256 over an item's canonical file list. |
| **Publisher key** | RSA-4096 key pair; the SPKI public key is the identity, key id derived from it. |
| **Signed lock** | Additive signature sidecar over a canonical lock payload including content root. |
| **`.arcalink`** | Portable JSON descriptor carrying provenance, content root and signature. |
| **Trust policy** | Configuration/state naming trusted keys, mode, revocation and enforcement scope. |
| **Verification before use** | Check policy and signature before seeding/downloading/importing/serving/installing. |
| **Quarantine** | Isolated state for failed verification; no silent re-baseline, no accidental serving. |
| **Launch gate** | Explicit restriction keeping untrusted-peer sharing off until trust gates pass. |
| **Bootstrap exposure** | Who can find/announce to a swarm: static peers, private seed, DHT announce, seed service. |
| **Recovery** | Operator action to inspect/quarantine/re-sign/restore after key or verification failure. |

---

## 3. Problem framing

The sharing review produced this ordered risk list:

1. **Integrity without authenticity.** Hashes prove bytes match a swarm key; a peer can seed any
   content under any info hash. The Trust layer is the missing gate.
2. **Dangerous content.** Pickle-based formats can execute code when loaded; Arca warns but does not
   execute. Users can still receive malicious models or files.
3. **Malicious input.** Wire/metadata/PEX/gateway parsers are fuzzed and bounded, but untrusted
   input remains an attack surface; dependency advisories are unaudited.
4. **Resource exhaustion.** Per-session bounds exist, but no global rate limiting; public exposure
   needs a proxy/firewall contract or global controls.
5. **No peer authentication/anonymity.** MSE/PE is obfuscation; the info hash is the capability;
   anyone with the hash can join and observe peers.
6. **Discovery poisoning/privacy.** Seed/DHT/PEX can inject dead or adversarial endpoints; discovery
   leaks IP and swarm interest; no production seed server exists.
7. **Seeding/distribution exposure.** Serving to unknown peers creates licence/redistribution,
   content and exposure risk.
8. **Path/archive integrity.** Metadata paths and crash points are hardened, but untrusted swarms
   still need safe-path enforcement and quarantine.
9. **Operator-plane leakage.** Admin status retains ids/endpoints; metrics stay counts-only.

The operational review then established the priority order:

1. Trust layer first.
2. Keep the hard launch gate until then.
3. In parallel, close cheap gaps: dependency advisory scan, rate-limit/exposure posture, discovery
   counters.
4. Only then wire DHT announce and operate a seed service.

---

## 4. Boundary definition

In scope:

- content root derivation and verification primitive;
- RSA-4096 key generation, RSA-PSS/SHA-256 signatures, signed locks and `.arcalink`;
- trust policy configuration/state and enforcement modes;
- verification-before-use in seeding, downloading, runner pull, untrusted import/update, serving;
- trust quarantine with audit and recovery;
- key rotation, revocation and recovery;
- launch-gate enforcement for sharing/discovery/wide mode;
- dependency advisory scan/triage and exposure/rate-limit posture;
- counts-only discovery observability on the admin plane;
- DHT announce wiring gated by shared+verified+mode and seed operator readiness contract;
- docs, CLI/admin additive controls, tests and evidence.

Out of scope:

- production seed server/crawler/hosting (separate future spec);
- trackers, relays/TURN, hole punching, v2/hybrid, anonymity;
- public distribution governance or legal advice;
- model execution, inference or training;
- breaking manifest/lock or public-plane changes;
- UI redesign beyond additive trust status/controls;
- external security audit.

---

## 5. Architectural constraints

- One item lives entirely on one volume; no remote mounts; no automatic deletion without preview.
- The lock is still the completion proof and stays last; trust metadata is additive.
- The public plane stays read-only; admin plane stays separate.
- Verification must be streaming/bounded; multi-GB items must not be loaded into memory.
- Fail closed: missing signature, unknown/revoked key, mismatch, missing file or policy ambiguity
  never yields "verified".
- No mandatory network access at startup; sharing/discovery remain inert until explicit opt-in.
- Existing archives with unsigned locks must keep loading locally; they must not become trusted for
  untrusted peers by default.
- Evidence must be reproducible and offline by default; network/interop tests remain gated.
- No new secrets in logs, metrics, `.arcalink`, manifests, config backups or git.

---

## 6. Resolved decisions (2026-12-24)

All pending decisions were resolved in the decision pass before implementation. The authoritative
table is in [`README.md`](README.md) (D1–D39, Q1–Q19). Key points for implementers:

- Signed payloads use canonical JSON produced by a small custom deterministic writer (D31) and
  exclude the target path (D6).
- Publisher crypto is RSA-4096 RSA-PSS/SHA-256 with fixed 32-byte salt via RustCrypto `rsa`;
  PKCS#8 PEM private key, SPKI DER public key, `rsa4096:<sha256-spki>` key id, base64 signature
  (D5/D25).
- Content root is domain-separated SHA-256 over sorted `(path, size, sha256)` entries; empty git file
  lists use a header-only empty-list root (D23/D32).
- Trust policy lives in `[trust]` plus versioned `config/trust-keys.toml`; default mode `local_only`
  (D26/D33).
- Public serving: `local_only` keeps local unsigned serving; `lan_trusted`/`strict` hide
  untrusted/unsigned items from public catalog/routes (admin still sees them); quarantined/revoked
  are always blocked (D34).
- Quarantine is same-volume atomic rename + audit; on read-only/full volume record audit and block
  without moving/deleting (D27).
- Replay/freshness uses optional `max_signature_age`/current-revision checks, no default cutoff (D35).
- `.arcalink` ingestion is manual local file/CLI only (D36).
- Launch gate is enforced in config validation and runtime start paths; rate limits are in-process
  global bounds plus a reverse-proxy/firewall contract; gate opening is staged (D37–D39).

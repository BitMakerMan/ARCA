# Execution plan

Sessions are PR-sized and ordered by dependency. Each session must leave the tree buildable, the
existing test suite green, old archives readable, and sharing behavior unchanged unless the session
explicitly tightens the launch gate. Update the checkboxes here and record details in `progress.md`
and `sessions/SESSION-NNN.md`.

The policy questions Q1–Q18 were resolved in the decision pass and recorded as D23–D39 (plus D6
target exclusion, D5/D25 crypto and D31 canonical JSON). Session 001 confirms them against the code;
it does not re-open them unless a fact contradicts the decision.

---

## Session 000 — Specification and study

**Status:** Done — 2026-12-24.

- [x] Study the current manifest/lock, verification/import/quarantine, sharing policy and runtime,
      discovery/bootstrap, runner, public serving, config and release/security docs.
- [x] Record the baseline in `context.md`.
- [x] Define the trust artifacts, policy modes, verification flows, launch gate and bootstrap order.
- [x] Define sessions, risks, decisions and open questions.
- [x] Pre-create `sessions/SESSION-001.md` and `NEXT-SESSION-PROMPT.md`.

**Exit:** a durable, reviewable specification; no production code changed.
**Non-goals:** no code, dependency, schema, configuration or docs outside the spec package.

---

## Session 001 — Trust contract, canonical content root and signing primitives

**Status:** Done — 2026-12-24.

**Goal:** confirm the trust contract against the current code and implement the deterministic content
root plus the RSA-4096 key/signature primitives behind tests, without changing sharing behavior.

- [x] Confirm D1–D39 against `src/archive.rs`, `src/metainfo/canonical.rs`,
      `src/metainfo/persist.rs`, `src/import.rs`, `src/sharing/*`, `src/runner.rs`, `src/server.rs`
      and `src/config.rs`; record any deviation (including the RSA-4096 deviation from `RELEASE.md`
      Ed25519 wording).
- [x] Add a canonical content-root implementation with a documented versioned domain prefix and
      golden vectors (single file, multi-file, unicode paths, empty file, empty git header-only
      root per D32).
- [x] Add the RustCrypto `rsa` dependency (RSA-4096, RSA-PSS/SHA-256 with fixed 32-byte salt),
      deterministic key-id `rsa4096:` + hex(SHA-256(SPKI DER)), PKCS#8 PEM private-key file (0600)
      and SPKI DER public key rules (D25); no private key in logs/archive/metrics.
- [x] Implement the small custom canonical JSON writer (D31: sorted keys, compact UTF-8, deterministic
      escaping, strings/ints/booleans/arrays/objects only, no floats/null/duplicates) and sign/verify
      primitives for the payload domain strings (`arca.lock.v1`, `arca.arcalink.v1`), excluding
      target (D6), with round-trip and tamper-failure tests and golden byte vectors.
- [x] Add a streaming file verification helper usable by later sessions (bounded memory) and
      old-lock compatibility tests.
- [x] Confirm the launch gate enforcement points (config validation + runtime guard, D37), policy
      mode names (D26), trust-keys schema (D33) and public serving semantics (D34); record where
      validation/start paths will check them.
- [x] Update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and the session note.

**Exit:** content root golden vectors and signature primitives pass offline tests; existing archives
still load; no sharing behavior changed yet.
**Non-goals:** no policy enforcement, no quarantine integration, no runner/UI changes, no announce or
rate-limit work.

---

## Session 002 — Signed lock sidecars, `.arcalink` and trust CLI

**Status:** Done — 2026-12-24.

**Goal:** sign a complete verified item, write the additive sidecar, produce/validate `.arcalink`, and
verify them against the current lock/files without touching the lock schema.

- [x] Add sidecar write/read under `00_meta/trust/items/<safe-id>.json` atomically on writable
      volumes only; read-only volumes refuse writes.
- [x] Define the exact signed payload fields binding item id, source/revision, total bytes, file
      list/hashes, content root, publisher key id and timestamp, excluding target (D6); unknown or
      missing fields fail closed.
- [x] Add additive CLI commands: RSA-4096 key generation/export (public), sign item, verify trust
      status, inspect status; all outputs redact private keys.
- [x] Produce and validate `.arcalink` JSON using canonical JSON + RSA-PSS/SHA-256 (D31/D5); manual
      local file/CLI ingestion only (D36); round-trip, unknown-field tolerance, malformed/mismatch
      rejection, and no-secret/machine-local-path leakage tests.
- [x] Verify a signed item matches current lock/files/content root; mismatch, extra/missing file,
      changed hash and changed revision fail; relocating target still verifies (target excluded).
- [x] Keep `arcad verify --hash` semantics unchanged; add trust status alongside it.
- [x] Add old-lock/old-archive compatibility fixtures and deterministic golden vectors.
- [x] Update docs for the actually implemented commands/format; update progress/plan/prompt/note.

**Exit:** a complete item can be signed and verified, `.arcalink` round-trips, tampered items fail,
old archives are unaffected, and no lock/manifest schema changed.
**Non-goals:** no policy modes, no quarantine rename/audit, no runner pull enforcement, no sharing
start enforcement.

---

## Session 003 — Trust policy, verification before use and quarantine

**Status:** Done — 2026-12-24.

**Goal:** enforce trust policy at the consumer boundaries and isolate failed verification without
breaking local archives or existing command semantics.

- [x] Add additive `[trust]` config (modes `local_only`, `lan_trusted`, `strict`, `keys_file`,
      quarantine/enforcement flags, optional `max_signature_age_secs`/`require_current_revision` per
      D35) and versioned `config/trust-keys.toml` (`schema = 1`, `[[keys]]` with validated base64
      SPKI DER and matching `key_id`, `[[revoked]]`, D33); old configs load unchanged with
      `local_only`.
- [x] Implement policy evaluation with structured reasons (unsigned, unknown key, revoked key,
      signature mismatch, content mismatch, malformed descriptor, quarantine) and fail-closed
      defaults.
- [x] Enforce verification before use at: seed start, completed swarm download publication, runner
      pull install, untrusted import/update, and public serving; implement `local_only` vs
      `lan_trusted`/`strict` public visibility (`404`/hidden in stricter modes; quarantined/revoked
      blocked in all modes; admin retains visibility, D34).
- [x] Implement quarantine as same-volume atomic rename `<target>.trust-bad-<stamp>` plus append-only
      audit record; on read-only/full volume record audit and block without moving/deleting (D27);
      test collisions, restored files, no silent re-baseline, no accidental serving.
- [x] Keep local unsigned reading/verification compatible; do not mark unsigned items verified.
- [x] Add launch-gate enforcement in config validation and runtime start paths (D37): block
      wide/untrusted discovery for untrusted peers while the gate is closed; preserve explicit
      static/private LAN pilot path.
- [x] Tests for each mode (allow/block/deny), old archive compatibility, quarantine recovery,
      structured errors and public/admin access boundaries.
- [x] Update docs/progress/plan/prompt/note.

**Exit:** trust policy decides allow/deny consistently at every listed boundary; failed verification
is quarantined and audited; default mode keeps existing local behavior and blocks untrusted peers.
**Non-goals:** no key rotation/revocation workflow beyond policy records, no rate-limit/proxy work,
no DHT announce, no UI redesign.

---

## Session 004 — Key lifecycle, rotation, revocation and tamper matrix

**Status:** Done — 2026-12-24.

**Goal:** make publisher key changes operationally safe and prove the tamper/replay matrix.

- [x] Implement key rotation with overlapping trusted keys and explicit retirement; verification
      accepts both during the overlap and fails after retirement per policy.
- [x] Implement revocation records with effective metadata; revoked signatures fail closed for new
      verification and are surfaced in status; document re-signing flow.
- [x] Add explicit recovery procedures (lost key, compromised key, quarantine inspection/restore) as
      CLI/admin actions and documented runbook.
- [x] Ensure key files, backups and `.arcalink` never leak private material; test redaction and
      permission checks (Unix mode; Windows guidance).
- [x] Build the tamper matrix: modified file, reordered file list, truncated lock/descriptor,
      wrong key, revoked key, replay of an older signed lock, malicious path, missing signature,
      unknown mode, malformed JSON; include optional `max_signature_age`/current-revision freshness
      cases (D35) and target-relocation cases (D6).
- [x] Add bounded verification/checkpoint behavior for large items and tests for streaming memory
      bounds.
- [x] Update docs/progress/plan/prompt/note.

**Notes:** Added optional strict RFC3339 `not_after` on `[[keys]]` for planned retirement
(`retired_key`) while keeping `[[revoked]] effective` for revocation (`revoked_key`). No persisted
cross-process checkpoint format was implemented; bounded 64 KiB streaming and item-level
restartable verification are documented/tested as the recorded decision.

**Exit:** rotation and revocation work end to end with tests; the full tamper matrix passes; recovery
is documented and tested offline.
**Non-goals:** no OS keyring/HSM/passphrase vault, no `.arcalink` registry service, no external audit.

---

## Session 005 — Launch gate, dependency advisory triage and exposure controls

**Status:** Done — 2026-12-24.

**Goal:** close the operational security gaps that do not require trust artifacts to be deployed,
while keeping untrusted-peer exposure closed.

- [x] Confirm and enforce the launch gate in config validation and start paths (D37): default
      sharing off, wide/public discovery blocked for untrusted peers until trust gates pass;
      explicit errors and docs.
- [x] Run `cargo audit`/RustSec (or document the tool cannot run offline), triage every finding into
      fix or accepted risk with owner/rationale/evidence/expiry; update `deny.toml`/release notes
      and close `security/dependency-audit` where evidence supports it.
- [x] Implement the exposure/rate-limit posture (D38): add bounded in-process global
      connection/rate limits for the sharing listener and document/test the mandatory
      reverse-proxy/firewall contract for any non-loopback/wide exposure; keep existing per-session
      limits.
- [x] Expose counts-only discovery observability on the admin plane: seed/DHT/PEX counts, failures,
      timeouts, fallbacks, caps; fixed labels/series cap; no addresses/ids/hashes/secrets in metrics;
      tests for shape/redaction/cardinality.
- [x] Add negative tests proving startup remains inert and banned modes/peers cannot start while the
      gate is closed.
- [x] Update docs (`SHARING.md`, `DISCOVERY.md`, `CONFIGURATION.md`, `SECURITY.md`, release notes)
      and progress/plan/prompt/note.

**Notes:** Real `cargo-audit 0.23.0` scan (network available; tools installed under `/tmp/arca-tools`)
fixed RUSTSEC-2023-0071 by upgrading `rsa` 0.9.10 -> 0.10.0; RUSTSEC-2026-0293 (ringbuf 0.4.8 via
librqbit-utp 0.7.0) and RUSTSEC-2026-0543 (chrono unmaintained warning) are time-boxed accepted risks
in `deny.toml` (owner/evidence/expiry 2027-03-24); `cargo deny --locked check` passes and
`security/dependency-audit` is closed. Global bounds use additive
`global_max_connections=128` and `global_connection_rate_per_sec=64`; discovery stats are wired
through one manager-owned handle and exposed in status JSON plus 26 total OpenMetrics signals.

**Exit:** launch gate is enforced and tested; dependency findings are triaged/fixed or accepted with
expiry; exposure posture is explicit; discovery counters are observable without leaking data.
**Non-goals:** no DHT announce wiring, no seed server, no trust policy rewrite.

---

## Session 006 — Bootstrap exposure: DHT announce and seed readiness

**Status:** Done — 2026-12-24.

**Goal:** prepare wide/bootstrap exposure so it cannot run ahead of trust and verification, without
implementing a production seed server.

- [x] Replace `AnnounceInput::lookup()` in the live provider with session-aware announce input:
      shared + verified (trust) + mode-permitted + effective listener port.
- [x] Announce only from seed sessions for trusted/verified items; download-only lookups and startup
      never announce; bound frequency and avoid announce-on-every-refresh hot loops.
- [x] Add tests for each gate branch (shared/unshared, verified/unverified, lan/wide, port zero,
      trust denied) and for counts/log privacy.
- [x] Document the seed operator readiness contract per `peer-discovery` D20: authoritative DNS,
      A/AAAA/TXT `v1`, TTL/refresh rotation, liveness removal, no swarm key/credentials/extra
      leakage, private LAN seed pilot and failure fallback.
- [x] Confirm production seed server/crawler remains a separate future spec; no implementation here.
- [x] Update operator docs and progress/plan/prompt/note.

**Notes:** Added additive `sharing.discovery.dht.announce_interval_secs` (default 900, clamped
60..=86400) with a per-session cooldown consumed before the network result; effective listener port
comes from the bound TCP/uTP sockets; mode permission requires explicit `wide` + `strict`; verified
reuses the existing seeding `PolicyOutcome`. Announce decisions reuse counts-only
`announce_allowed`/`announce_refused` and static-label debug logs. Seed readiness is documented in
`docs/DISCOVERY.md`/`docs/SHARING.md`; no seed server/crawler added.

**Exit:** DHT announce is gated by trust/verified/mode with tests; seed readiness contract is
documented; bootstrap cannot expose untrusted/unverified items; no seed server added.
**Non-goals:** no production seed server/crawler, no tracker, no relay/hole punching, no v2.

---

## Session 007 — Trust UX, admin status, docs and release gate

**Status:** Done — 2026-12-24.

**Goal:** make trust state visible and usable for operators, close the evidence trail and open the
launch gates only when justified.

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

**Notes:** Added `src/trust/status.rs` with unified `ItemTrustState`/`ItemTrustStatus` and
`ItemTrustCounts`; `checked_at` is a live evaluation timestamp (`checked_at_source: "live"`, not
persisted) while `signed_at`/`blocked_at` are persisted. Surfaced via `GET /api/items/{id}`,
`GET /api/admin/trust` (all items/counts), `trust verify`/`inspect`, `verify --hash`, `arcad info`,
item detail and admin UI with EN/IT strings. Added audited admin `POST /api/admin/trust/verify`
(full disk check) and `/trust/sign` (verifies files/content root, writes only sidecar, never
lock/manifest, never returns private key). Release-gate evidence and accepted risks are in
`release-gate.md`; D39 decision: `lan_trusted` opened for explicit trusted static/private LAN
pilot, `strict`/wide release support kept closed pending named external/operational gates
(`seed/production-seed-and-operator-service`, `release/external-audit`,
`release/windows-ci-observation`, `release/git-hardening-review`,
`security/key-store-hardening`, `security/dependency-exceptions`). `RELEASE.md` updated to
RSA-4096 RSA-PSS/SHA-256 (D5/D25) and honest Phase 2/3 status. Defaults unchanged
(`sharing.enabled=false`, `trust.mode=local_only`).

**Exit:** operators can see and act on trust state, docs accurately describe what is signed, all
trust/hardening gates have evidence, and any gate opening is explicit and recorded.
**Non-goals:** no external security audit, no public governance/moderation, no seed server, no new
protocol features.

---

## Cross-session rules

- Do not claim a check passed without running it and recording the command/outcome.
- Keep manifest/lock schema 1 readable; do not silently re-baseline a lock or manifest.
- Never write private keys into the archive, logs, metrics, config backups, git or `.arcalink`.
- Do not run network/interop tests in the default offline unit loop; keep them gated/reproducible.
- Do not enable untrusted-peer/wide sharing by default; the launch gate is closed until Session 007
  records the evidence.
- Do not add trackers, relays, hole punching, v2/hybrid, anonymity or a production seed server.
- Do not commit unless the user asks.
- Do not write to production, restart production or interrupt an active download without explicit
  authorization.

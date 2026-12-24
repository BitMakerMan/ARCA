# Trust layer and untrusted-peer launch gates

**Status:** Complete — Sessions 001–007 done (2026-12-24); staged gate decision recorded in
[`release-gate.md`](release-gate.md)
**Created:** 2026-12-24
**Scope:** Arca Phase 2 Trust for peer-shared content — canonical content root, RSA-4096-signed
locks, portable `.arcalink` descriptors, trust policy, verification before use, quarantine, key
lifecycle, the launch gate that keeps untrusted-peer sharing closed until trust passes, dependency
and exposure hardening, discovery observability, and bootstrap exposure readiness (DHT announce
gating and the seed operator contract)
**Out of scope:** inference, training, a forge, a public distribution service, a production seed
server or crawler (separate future spec, following `../peer-discovery/` D20), trackers, relays,
hole punching, BitTorrent v2, anonymity transports, breaking manifest/lock changes, UI redesign

## Outcome

Before Arca can safely exchange content with untrusted peers, it can prove **who published what**:

- a deterministic, versioned **content root** over an item's canonical file list;
- **RSA-4096-signed locks** (RSA-PSS/SHA-256) and portable **`.arcalink`** descriptors bound to that
  root;
- a **trust policy** naming trusted publishers, modes and revoked keys, fail-closed;
- **verification before use** for seeding, swarm download completion, runner pull, import/update of
  untrusted content, and serving;
- **quarantine** with an audit record for failed verification; no silent re-baseline;
- key generation, rotation, revocation and recovery guidance.

Until those gates pass, the runtime enforces a **launch gate**: sharing stays experimental and off by
default, wide mode and public discovery stay blocked for untrusted peers, and only explicitly trusted
static/private LAN peers are supported. The same program closes the operational security gaps found
during the sharing review: a dependency advisory scan with triage, a documented rate-limit/exposure
posture with bounded in-process global limits, and counts-only discovery observability. After trust
is in place, and only then, the program adds the bootstrap exposure controls needed for wide sharing:
gated DHT announce wiring and the seed operator readiness contract (no production seed server
implementation).

**Deviation note:** `RELEASE.md` Phase 2 originally named "Ed25519-signed locks". The operator
decision for this program is **RSA-4096 (RSA-PSS/SHA-256)** (D5/D25). Session 007 updated
`RELEASE.md` Phase 2 wording and recorded the rationale/decision reference.

## Why this exists

The sharing stack is functionally delivered and hardened: transport, metainfo, metadata exchange,
runtime, NAT traversal, fuzzing, pinned interop, soak and crash/restart tests all exist
(`../sharing-hardening/release-gate.md`). SHA-256 file hashes and SHA-1 piece roots prove that bytes
match a requested swarm key. They do **not** prove that a trustworthy publisher produced them, and
the Trust layer is still a release gate (`../../RELEASE.md` Phase 2, `../../../SECURITY.md`).

The main risks with untrusted peers are therefore provenance rather than corruption:

- a peer can seed arbitrary content under any info hash; a user who follows a malicious magnet gets
  internally consistent but untrusted files;
- dangerous formats such as pickle checkpoints can execute code when loaded; Arca only warns;
- malformed metadata, wire messages, PEX and gateway responses attack parsers and resources;
- connection and request floods can exhaust slots, disk or bandwidth; there is no global rate limiter;
- peers learn IP addresses and swarm interest through discovery; seed/DHT/PEX can be poisoned;
- seeding to unknown peers creates redistribution and exposure risk; the licence policy is a
  guardrail, not legal verification;
- the existing `security/dependency-audit` accepted risk is not a vulnerability scan, and the
  bootstrap path has no announce wiring or operated seed.

Trust must precede exposure. This spec makes that ordering explicit and gives each piece a session,
exit criteria and evidence trail.

## Fixed decisions

| ID | Decision |
|---|---|
| D1 | The Trust layer is Phase 2 "Arca Trust" and is a hard prerequisite for sharing with untrusted peers. Until its gates pass, sharing stays off by default and limited to explicitly trusted static/private LAN peers. |
| D2 | SHA-256 and piece roots are **integrity**, not **trust**. Publisher provenance is established only by a valid signature under a trusted key. |
| D3 | Compatibility first: manifest schema 1 and lock schema 1 stay readable and unchanged. Trust artifacts are additive sidecars under `00_meta/trust/` and optional descriptor fields; old unsigned items remain usable locally but are untrusted for peer ingress/egress. |
| D4 | A content root is a deterministic, versioned, domain-separated SHA-256 over the canonical file list (normalized path, size, SHA-256), excluding mtimes, permissions and serialization whitespace. |
| D5 | Publisher identity is an **RSA-4096** key using **RSA-PSS/SHA-256**. The key id is derived from the SPKI public key; signatures use explicit domain separation (`arca.lock.v1`, `arca.arcalink.v1`). |
| D6 | A signed lock signs a canonical payload containing the content root, item id, source/revision, file list and hashes, and the lock timestamp. The **target path is excluded**, so moving/restoring an item does not invalidate its signature. Any mismatch or missing field invalidates the signature. |
| D7 | `.arcalink` is a portable, self-contained JSON descriptor carrying provenance (content root, publisher key id, signature, source, revision, size, licence metadata). It never grants redistribution permission. |
| D8 | Trust policy is additive configuration (`[trust]`) plus a separate versioned keys file (`config/trust-keys.toml`), validated at load, fail-closed. The default mode is `local_only`: local archives work, untrusted-peer sharing is blocked. |
| D9 | Verification happens **before use**: before seeding, before publishing a completed swarm download, before runner install, and before importing/updating untrusted content or serving it. |
| D10 | Failed verification goes to quarantine with an audit record; it never deletes the only source, never silently re-baselines a lock/manifest, and never marks an item verified. If a same-volume rename is impossible (read-only/full volume), fail closed: audit in state, block use, leave files in place, require operator action. |
| D11 | Key lifecycle is explicit: generation, backup/export guidance, overlapping rotation, revocation with effective policy, and recovery. Private keys never enter the archive, logs, metrics, config backups or git. |
| D12 | Verification is bounded and streaming; large multi-GB items do not need to be loaded into memory and can be verified in a resumable/checkpointed pass. |
| D13 | The launch gate is enforced in configuration validation and runtime start paths: wide mode, public DHT/seed discovery and untrusted peers remain unavailable until trust gates pass and the operator explicitly opts in. |
| D14 | Dependency advisories are scanned (`cargo audit`/RustSec), triaged to fix or a written accepted risk with owner, rationale, evidence and expiry; the existing `security/dependency-audit` accepted risk is closed. |
| D15 | Exposure posture stays trusted-LAN and plain-HTTP by default. Bounded in-process global connection/rate limits are added for the sharing listener, and a reverse-proxy/firewall contract is documented and tested for any non-loopback exposure; per-session bounds remain. |
| D16 | Discovery observability exposes counts-only metrics/labels (lookups, seed/DHT/PEX counts, failures, timeouts, fallbacks, caps) through the admin plane. Metrics never include peer addresses, item ids or swarm keys. |
| D17 | DHT announce is wired only for shared, verified, mode-permitted items; download-only lookups and startup never announce. A production seed server/crawler stays a separate future spec; this spec defines the operator readiness contract. |
| D18 | No new protocol features: no trackers, relays/TURN, hole punching, v2/hybrid, anonymity transport or writable public routes. |
| D19 | Trust state is visible per item (unsigned, trusted, verified, revoked, tampered, quarantined) with publisher key id and last verification time. Arca must not display "verified" when only hash integrity holds. |
| D20 | Regression coverage is required: content-root golden vectors, signature round-trip/failure, tamper matrix, rotation/revocation/replay, quarantine recovery, old-archive compatibility, launch-gate negative tests, discovery metric shape/cardinality. Offline by default. |
| D21 | Rollout is staged: trusted static LAN -> private seed -> wide announce/seed only after trust and exposure controls. Release gates are hard; waivers are written accepted risks with expiry. |
| D22 | Docs state what is signed, what is not, how to verify, rotate and revoke, and that trust/licence acknowledgements are not legal permission. No external-audit claim is made. |
| D23 | Content-root canonicalization uses domain-separated SHA-256 over sorted `(path, size, sha256)` entries; no mtime, permissions or JSON formatting; golden vectors required. |
| D24 | Signatures live in sidecar `00_meta/trust/items/<id>.json` and are mirrored in `.arcalink`; lock schema 1 is unchanged. |
| D25 | Crypto: RustCrypto `rsa` crate, RSA-4096, RSA-PSS/SHA-256 with fixed **32-byte salt** (SHA-256 digest length); private key PKCS#8 PEM (0600) outside the archive at a configurable path; public key SPKI DER; `key_id = "rsa4096:" + hex(SHA-256(SPKI DER))`; signature is base64 text. No passphrase/OS keyring in the first cut. |
| D26 | The default policy mode is `local_only`; `lan_trusted` and `strict` are explicit opt-ins. |
| D27 | Quarantine is an atomic same-volume rename to `<target>.trust-bad-<stamp>` plus a state audit record; fallback on read-only/full volume records audit and blocks use without moving/deleting; recovery is explicit operator action only. |
| D28 | Rotation uses overlapping key-id trust; revoked keys fail closed for new verification; the operator re-signs. |
| D29 | Trust is enforced at seed start, completed swarm download, runner install, untrusted import/update, and public serving of quarantined/revoked items. |
| D30 | Trust gates come first; then static/private seed; then DHT announce wiring and wide mode; a production seed server remains a separate spec. |
| D31 | Signed payloads use **canonical JSON**: UTF-8, compact (no insignificant whitespace), object keys sorted, deterministic escaping, only strings/integers/booleans/arrays/objects (no floats, no null, no duplicate keys), prefixed by the domain string plus newline. It is implemented with a small custom deterministic writer for the typed trust envelope (no new canonicalization crate), with golden byte vectors freezing the format. |
| D32 | Empty git file lists use a documented header-only empty-list content root; repo/commit/revision are bound by the signature. |
| D33 | Trust policy stores trusted/revoked keys in a separate versioned `config/trust-keys.toml` (`schema = 1`, `[[keys]]` with `key_id`/`public_key` (base64 SPKI DER)/`name`/`scopes`, `[[revoked]]` with `key_id`/`effective`/`reason`; `key_id` must match SHA-256 of the 4096-bit SPKI DER); `[trust]` in `arca.toml` holds mode/flags/`keys_file`. |
| D34 | In `local_only`, legacy unsigned items remain readable/servable locally; in `lan_trusted`/`strict`, unsigned/untrusted items are removed from the public catalog and return `404` on public routes (admin still sees them); quarantined/revoked items are blocked in every mode. |
| D35 | Replay/freshness: signed id, content root, source/revision and timestamp are bound; `[trust]` supports optional `max_signature_age` and current-revision checks; there is no default age cutoff so archived releases remain verifiable. |
| D36 | `.arcalink` ingestion is manual local file/CLI/JSON only in the first cut; no implicit network fetch and no new public fetch route. |
| D37 | Launch gate enforcement is both config validation and runtime start-path guard, with structured errors; opening the gate requires explicit config/state opt-in. |
| D38 | Exposure hardening adds bounded in-process global connection/rate limits for the sharing listener and documents/tests the mandatory reverse-proxy/firewall contract for any non-loopback exposure. |
| D39 | Gate opening is staged: `lan_trusted` opens after S004 trust/tamper evidence and S005 dependency/exposure checks; `strict`/wide opens only after S006 announce/seed readiness plus S007 release-gate evidence; any waiver is a written accepted risk with expiry. |

## Resolved decisions

Q1–Q18 were resolved on 2026-12-24 and are recorded as D23–D39 (with D6 for target exclusion,
D5/D25 for crypto and D31 for canonical JSON). Session 001 confirms them against the code; it does
not re-open them unless a fact contradicts the decision.

| ID | Question | Resolution |
|---|---|---|
| Q1 | Content-root canonicalization | D23 — domain-separated SHA-256 over sorted `(path, size, sha256)` entries; golden vectors. |
| Q2 | Signature placement | D24 — sidecar `00_meta/trust/items/<id>.json` mirrored in `.arcalink`; lock schema 1 unchanged. |
| Q3 | Signing payload serialization | D31 — canonical JSON (sorted keys, compact UTF-8, deterministic escaping, strings/ints/booleans/arrays/objects only) with domain prefix. |
| Q4 | Publisher crypto and key format | D5/D25 — RSA-4096 RSA-PSS/SHA-256 via RustCrypto `rsa`; PKCS#8 PEM private key (0600), SPKI DER public key, `rsa4096:<sha256-spki-hex>` key id, base64 signature. |
| Q5 | Trust policy storage schema | D33 — `[trust]` in `arca.toml` plus versioned `config/trust-keys.toml` with `[[keys]]` and `[[revoked]]`. |
| Q6 | Default policy mode | D26 — `local_only` default; `lan_trusted`/`strict` explicit opt-ins. |
| Q7 | Untrusted/unsigned public serving | D34 — `local_only` keeps local serving; `lan_trusted`/`strict` hide untrusted/unsigned from public catalog/routes (`404`); quarantined/revoked always blocked; admin retains visibility. |
| Q8 | Quarantine behavior and fallback | D27 — same-volume atomic rename + audit; on read-only/full volume record audit and block without moving/deleting; explicit recovery. |
| Q9 | Empty git content root | D32 — header-only empty-list root; repo/commit/revision signed separately. |
| Q10 | Target in signed payload | D6 — exclude target; moving/restoring item does not invalidate signature. |
| Q11 | Replay/freshness policy | D35 — bind id/root/source/revision/timestamp; optional `max_signature_age` and current-revision checks; no default cutoff. |
| Q12 | `.arcalink` transport | D36 — manual local file/CLI/JSON only; no network fetch/route in first cut. |
| Q13 | Launch gate enforcement | D37 — config validation plus runtime start-path guard; explicit opt-in to open. |
| Q14 | Rate-limit/exposure posture | D38 — bounded in-process global limits plus documented/tested reverse-proxy/firewall for non-loopback. |
| Q15 | Gate opening criteria | D39 — `lan_trusted` after S004+S005 evidence; `strict`/wide after S006+S007 evidence; written accepted risks with expiry. |
| Q16 | Bootstrap order | D30 — trust first, then static/private seed, then DHT announce/wide; production seed server remains a separate spec. |
| Q17 | RSA-PSS salt length | D25 — fixed 32 bytes (SHA-256 digest length), explicit on sign and verify. |
| Q18 | Canonical JSON implementation | D31 — small custom deterministic writer for the typed envelope, no new canonicalization crate, golden byte vectors. |

## Documents

- [`context.md`](context.md) — baseline, vocabulary, existing verification surfaces, gaps and boundary.
- [`target-architecture.md`](target-architecture.md) — content root, signed locks, `.arcalink`, policy,
  verification flows, quarantine, key lifecycle, launch gate, exposure/observability and bootstrap.
- [`plan.md`](plan.md) — eight PR-sized sessions, tasks, exit criteria, non-goals and acceptance criteria.
- [`progress.md`](progress.md) — status table, baseline observations, session log, questions, blockers,
  verification log.
- [`release-gate.md`](release-gate.md) — per-session evidence, accepted risks with owner/expiry,
  finding triage and staged D39 gate decision (`lan_trusted` pilot open; strict/wide release support
  closed pending named gates).
- [`risks.md`](risks.md) — risks with impact/mitigation/session, and open questions.
- [`NEXT-SESSION-PROMPT.md`](NEXT-SESSION-PROMPT.md) — program-complete handoff and residual external
  gates.
- [`sessions/`](sessions/) — per-session notes and note-writing instructions.

## How to resume across sessions

1. Read `progress.md` first.
2. Paste `NEXT-SESSION-PROMPT.md` into the next session.
3. Read the current session section in `plan.md`, then the relevant parts of `context.md` and
   `target-architecture.md` before changing anything.
4. Write the session note in `sessions/SESSION-NNN.md` using `sessions/README.md` and
   `sessions/TEMPLATE.md`.
5. Update `progress.md`, tick the boxes in `plan.md`, and refresh `NEXT-SESSION-PROMPT.md` before
   finishing.
6. Do not commit unless the user asks.

## Non-goals

- No inference or model execution; Arca still never runs model weights.
- No public distribution governance, moderation or takedown service.
- No production seed server or crawler implementation; the seed contract and readiness only.
- No tracker, relay/TURN, hole punching, v2/hybrid or anonymity transport.
- No change to manifest schema 1 or lock schema 1 in a breaking way.
- No writable public-plane route; administration stays on the admin plane.
- No claim that checksums or signatures equal legal redistribution permission.
- No external security audit claim; internal gates, fuzzing and documented accepted risks only.

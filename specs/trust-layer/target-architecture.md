# Target architecture

This document describes the target shape of Arca's Trust layer and the launch gates around it. It
names responsibilities, artifacts, flows and contracts, not structs or methods. Problem framing and
vocabulary are in [`context.md`](context.md). The execution breakdown is in [`plan.md`](plan.md).

---

## 1. Layered architecture

Trust sits beside the existing integrity pipeline. It does not replace piece/metainfo verification or
the sharing runtime; it decides whether a verified item may be used, published, seeded or installed.

```mermaid
flowchart TD
    subgraph Archive["Local archive"]
        LOCK["Lock (schema 1)"]
        FILES["Item files"]
        META["Manifest item"]
    end
    subgraph Trust["Trust layer"]
        ROOT["Content root"]
        SIG["Signed lock / .arcalink"]
        POLICY["Trust policy"]
        VERIFY["Verification before use"]
        QUAR["Quarantine"]
        KEYS["Key lifecycle"]
    end
    subgraph Consumers["Consumers"]
        SHARE["Sharing runtime (seed/download)"]
        RUNNER["Runner pull"]
        IMPORT["Import / update"]
        SERVE["Public serving"]
    end
    LOCK --> ROOT
    FILES --> ROOT
    META --> SIG
    ROOT --> SIG
    SIG --> VERIFY
    POLICY --> VERIFY
    KEYS --> POLICY
    VERIFY -->|pass| SHARE
    VERIFY -->|pass| RUNNER
    VERIFY -->|pass| IMPORT
    VERIFY -->|pass| SERVE
    VERIFY -->|fail| QUAR
```

Rules visible in the diagram:

- Integrity (piece roots/file hashes) still runs first or alongside; trust adds publisher identity.
- Policy is consulted before any use; unknown or revoked keys fail closed.
- Failure isolates content; it never writes a valid lock, never seeds, never installs, never serves.
- Key material is never derived from archive data and never stored in the archive.

---

## 2. Trust artifacts

All trust artifacts are additive under `00_meta/trust/` on the item's volume; the lock schema stays 1.
Writes are atomic (temp file + rename) and only on writable volumes. Read-only volumes can be verified
but not signed/backfilled without an explicit writable path.

### 2.1 Content root

```
content_root = SHA-256(
    "arca.content-root.v1\n" ||
    for each file in canonical order:
        "<normalized-path>\0<size-decimal>\0<sha256-lowercase-hex>\n"
)
```

- Canonical order is the existing `src/metainfo/canonical.rs::canonical_layout` order, so the file
  list is stable and platform-independent.
- `normalized-path` is the validated safe relative path; absolute, `..`, empty, duplicate and
  case-colliding paths are rejected before hashing.
- Size is decimal bytes; SHA-256 is lowercase hex. No mtime, permissions, owner, UTF-8 BOM or JSON
  whitespace participates.
- The domain prefix and algorithm version are part of the hashed input; bumping the scheme requires a
  new prefix (`v2`) and golden-vector tests.
- Empty file lists: git items may have an empty file list; they use a fixed documented header-only
  empty-list content root, and repo/commit/revision are bound by the signature (D32).
- Hashing is streaming over file bytes with bounded buffers; a checkpoint/resume record is optional
  for very large items but no full-file memory load is allowed.

### 2.2 Signed lock sidecar

Path: `00_meta/trust/items/<safe-item-id>.json` (atomic, writable volumes only).

```json
{
  "schema": 1,
  "item_id": "demo",
  "content_root": "sha256:<hex>",
  "publisher": {
    "key_id": "rsa4096:<sha256-spki-hex>",
    "name": "optional label"
  },
  "payload": {
    "id": "demo",
    "repo": "demo/tiny",
    "commit": "abc123",
    "revision_requested": "main",
    "total_bytes": 3,
    "content_root": "sha256:<hex>",
    "signed_at": "2026-12-24T00:00:00Z",
    "files": [ { "path": "a.txt", "size": 3, "sha256": "<hex>" } ]
  },
  "algorithm": "rsa-pss-sha256",
  "signature": "<base64>"
}
```

Canonical signing rule (D31):

- The signed bytes are the domain prefix `arca.lock.v1\n` followed by the **canonical JSON** of the
  unsigned envelope: `schema`, `item_id`, `content_root`, `publisher.key_id`, and `payload`.
  `signature`, `algorithm` and the informational `publisher.name` are not signed.
- Canonical JSON means UTF-8, no insignificant whitespace, object keys sorted lexicographically by
  UTF-8 bytes, arrays in given order, strings escaped deterministically (minimal escapes plus
  `\u00XX` for other control characters), no floats (integers only), booleans allowed for fields
  such as `.arcalink` `gated`, no null, no duplicate keys and no NaN.
  It is produced by a small custom deterministic writer for the typed trust envelope (no new
  canonicalization crate), with golden byte vectors freezing the format (D31).
- The signature is **RSA-PSS/SHA-256 with a fixed 32-byte salt** over those bytes using a 4096-bit
  key (D5/D25); `signature` is standard padded base64 text.
- The signed payload excludes `target` (D6); moving/restoring an item to another path or volume does
  not invalidate the signature. Identity, source/revision, content root, file list and timestamp are
  bound. A signature whose canonical bytes do not match the current lock/files/root is invalid, and
  the lock is never re-baselined to match a bad signature.
- The sidecar is optional for old archives; absence means `unsigned`, not verified.

### 2.3 `.arcalink` descriptor

Portable, self-contained JSON that can travel out-of-band (download page, message, USB):

```json
{
  "schema": 1,
  "kind": "arcalink",
  "item_id": "demo",
  "content_root": "sha256:<hex>",
  "publisher": {
    "key_id": "rsa4096:<sha256-spki-hex>",
    "name": "optional label"
  },
  "source": { "repo": "demo/tiny", "revision": "abc123", "url": "..." },
  "license": "apache-2.0",
  "gated": false,
  "redistributable": "unknown",
  "files": [ { "path": "a.txt", "size": 3, "sha256": "<hex>" } ],
  "signed_at": "2026-12-24T00:00:00Z",
  "algorithm": "rsa-pss-sha256",
  "signature": "<base64>"
}
```

- `.arcalink` is a pointer to a published item; it does not contain the content bytes and does not
  grant redistribution permission.
- Signed bytes use the domain prefix `arca.arcalink.v1\n` plus canonical JSON of the unsigned
  envelope (`schema`, `kind`, `item_id`, `content_root`, `publisher.key_id`, `source`, `license`,
  `gated`, `redistributable`, `files`, `signed_at`); `signature`, `algorithm` and informational
  `publisher.name` are excluded.
- Importing an `.arcalink` validates the RSA-PSS/SHA-256 signature over its canonical envelope, then
  verifies the local item matches the content root and file list before marking trusted.
- First-cut ingestion is manual local file/CLI/JSON only (D36); there is no implicit network fetch
  and no new public fetch route.
- Unknown fields are ignored; a malformed or mismatched descriptor fails closed.

---

## 3. Trust policy and modes

Additive configuration section, validated at load with the existing `Config::load` pattern:

```toml
[trust]
mode = "local_only"            # local_only | lan_trusted | strict
keys_file = "config/trust-keys.toml"   # trusted/revoked publisher records
quarantine = true
require_for_sharing = true
require_for_runner = true
# max_signature_age_secs = 0   # 0/absent = no default cutoff (D35)
# require_current_revision = false
```

Separate versioned keys file (`config/trust-keys.toml`, D33):

```toml
schema = 1

[[keys]]
key_id = "rsa4096:<sha256-spki-hex>"
public_key = "<base64 SPKI DER public key>"
name = "publisher label"
scopes = ["seeding", "runner", "import"]

[[revoked]]
key_id = "rsa4096:<sha256-spki-hex>"
effective = "2026-12-24T00:00:00Z"
reason = "compromised"
```

Each `[[keys]]` entry carries the public key as base64 SPKI DER; the loader parses it, requires
RSA-4096 and rejects the file unless `key_id` equals `rsa4096:` + hex(SHA-256(SPKI DER)). Revocation
entries need only `key_id`/`effective`/`reason`. An invalid keys entry or matching key-id mismatch
fails policy loading closed.

Semantics:

| Mode | Local unsigned items | Static/private trusted LAN peers | Untrusted/wide peers |
|---|---|---|---|
| `local_only` (default) | Allowed locally/served locally | Explicit operator trust only; unsigned seed blocked unless acknowledged | Blocked |
| `lan_trusted` | Allowed locally in admin; unsigned/untrusted hidden from public catalog and routes (`404`) | Trusted keys allowlisted; unsigned/untrusted hidden from public; revoked/tampered blocked | Blocked |
| `strict` | Trusted only for serving/runner; unsigned/untrusted hidden from public catalog/routes (`404`), admin still sees them | Trusted keys only | Allowed only with trusted policy and explicit wide opt-in |

Policy records:

- trusted publisher keys with label and scope/purpose (`seeding`, `runner`, `import`);
- revoked keys with effective metadata and reason;
- optional allowed licence/redistribution rules that compose with (not replace) the existing sharing
  policy;
- optional replay/freshness rules (`max_signature_age_secs`, `require_current_revision`); no default
  age cutoff (D35);
- no secrets (private keys never go into the policy file or config backups).

Enforcement is fail-closed: missing file, unknown mode, unknown key, revoked key, malformed
signature, content-root mismatch or missing signature for a required path all mean deny/quarantine.
Quarantined/revoked items are blocked in every mode; admin still retains visibility for recovery.

---

## 4. Verification flows

### 4.1 Local verify / sign

- `arcad verify --hash` keeps its integrity meaning; trust verification is an additive step/status.
- Signing takes a complete verified item, computes content root, writes the sidecar atomically,
  records audit, and never changes item files or the lock.
- Signing requires a writable volume and an explicit key; read-only volumes refuse.

### 4.2 Swarm download

1. Metadata is fetched and verified against the info hash (existing behavior).
2. Pieces are downloaded and verified (existing behavior).
3. Files are verified; final lock is written last (existing behavior).
4. Trust verification runs before exposing the item as trusted/servable/seeding:
   - a matching `.arcalink`/sidecar and trusted key → `trusted`/`verified`;
   - missing/unknown/revoked/tampered → item is marked untrusted/quarantined per policy, never
     silently presented as verified;
   - quarantine moves the target on the same volume and records state (or records audit and blocks if
     the volume is read-only/full per §5); no early lock is left valid.
5. Wide/untrusted ingress is rejected entirely while the launch gate is closed.

### 4.3 Seeding

- `share enable --mode seed` / `share start` re-evaluates sharing policy and trust policy.
- In `local_only`, seeding to untrusted peers is blocked; explicit trusted static/private peers or
  acknowledgement may be allowed.
- In `lan_trusted`/`strict`, item must be trusted/verified; tampered/revoked/quarantined items refuse
  to start.
- Quarantined items cannot seed; start errors are structured and show the reason/key state.

### 4.4 Runner pull

- `arcad runner pull` verifies every blob as today; additionally, when policy requires it, verifies
  the signed lock/`.arcalink` and content root before writing the Ollama store.
- A missing/invalid signature refuses install with a clear error; `--allow-unsigned` (explicit,
  documented, warning) only where policy allows; never silent.
- Runner records the publisher key id/trust decision in its report (JSON) without leaking secrets.

### 4.5 Import / update / serving

- Import of local/trusted items remains compatible; importing untrusted content verifies if a
  signature is provided and policy requires it, otherwise marks untrusted.
- Update re-verifies the new content root/signature; a changed file list without a new valid
  signature fails closed.
- Public serving: in `local_only`, legacy unsigned items remain readable/servable locally; in
  `lan_trusted`/`strict`, unsigned/untrusted items are removed from the public catalog and return
  `404` on public routes, while admin still sees them; quarantined/revoked items are blocked in every
  mode. Public routes stay read-only and existing route contracts are unchanged (D34).

---

## 5. Quarantine and recovery

- Quarantine is a same-volume atomic rename to `<target>.trust-bad-<timestamp>` (avoid collisions
  with suffix counter), plus `state/trust-audit.jsonl` (or equivalent append-only audit) recording
  item id, reason, key id, content root, timestamp and destination.
- If the target volume is read-only or too full for the rename (D27): fail closed by recording the
  audit event in state and blocking serving/seeding/install, leaving files in place; never delete the
  source or re-baseline the lock; require operator action.
- The original source is never deleted; the operator can inspect the quarantined directory and
  restore/re-sign/remove explicitly.
- Existing import `.bad-*` behavior stays; trust quarantine layers state/audit and policy semantics.
- A quarantined item cannot be served, seeded, seeded as verified, or installed by a runner.
- Recovery requires an explicit admin/CLI action; there is no automatic re-baseline or "trust again"
  on restart.

---

## 6. Key lifecycle

- **Crypto (D5/D25):** RustCrypto `rsa` crate; RSA-4096; RSA-PSS/SHA-256 with fixed 32-byte salt;
  private key PKCS#8 PEM (0600 on Unix; Windows ACL guidance); public key SPKI DER;
  `key_id = "rsa4096:" + hex(SHA-256(SPKI DER))`; signature is standard padded base64 text.
- **Generation:** `arcad trust key generate` creates an RSA-4096 key pair; private key file is
  written with restrictive permissions outside the archive at the configured path; public key id is
  derived deterministically and printed.
- **Storage:** private key never appears in archive, logs, metrics, `.arcalink`, status JSON or
  config backups; backups are operator responsibility with explicit warnings. No passphrase/OS
  keyring/HSM in the first cut.
- **Backup/export:** documented copy/restore procedure for private keys; optional public-key export
  for `.arcalink`/keys file.
- **Rotation:** add new key to trusted policy, sign/re-sign items, then retire old key after an
  overlap window; verification accepts both during overlap.
- **Revocation:** mark key revoked with effective timestamp/reason; new verification of signatures by
  that key fails closed; existing trusted decisions can be re-evaluated; operator re-signs with a
  valid key.
- **Recovery:** lost key procedure documents re-signing with a new key and the trust impact; no
  key-recovery backdoor is introduced.
- **Format confirmation:** exact domain strings (`arca.lock.v1`, `arca.arcalink.v1`), custom
  canonical JSON writer golden byte vectors, PKCS#8/SPKI parsing and RSA-PSS parameter encoding
  (fixed 32-byte salt) are confirmed in Session 001 and recorded as deviations if needed.

---

## 7. Launch gate, exposure and rate limits

### 7.1 Launch gate

Enforcement is both config validation and runtime start-path guard (D37). While Trust gates are
open/not passed:

- `sharing.enabled` remains `false` by default; UI/CLI must not imply untrusted sharing is supported.
- `mode = wide`, public DHT bootstrap, public DNS seed for untrusted peers and untrusted inbound
  peers are blocked in validation/start paths unless a written accepted-risk gate is recorded.
- Static/private LAN peers remain the only supported pilot path; docs state the limitation.
- Opening the gate requires explicit config/state opt-in and staged evidence (D39): `lan_trusted`
  after S004 trust/tamper evidence and S005 dependency/exposure checks; `strict`/wide only after
  S006 announce/seed readiness plus S007 release-gate evidence.

### 7.2 Exposure and rate limits

- Default bind stays loopback for the HTTP admin/public plane; sharing listener defaults stay
  documented and firewall-gated.
- Add bounded in-process global connection/rate limits for the sharing listener and document/test the
  mandatory reverse-proxy/firewall contract for any non-loopback exposure (D38); per-session bounds
  remain (64 connections, 8 upload slots, etc.).
- Document that Arca speaks plain HTTP and is trusted-LAN by default; no hidden unbounded service.
- Dependency advisory process: `cargo audit`/RustSec scan, triage table, fix or accepted risk with
  owner/rationale/evidence/expiry; update `deny.toml`/release notes; close
  `security/dependency-audit` accepted risk in the release gate.

---

## 8. Discovery observability and bootstrap exposure

### 8.1 Counts-only discovery observability

Expose existing `DiscoveryStats` counters through the admin plane (status JSON and/or a bounded
metrics extension):

- lookups, seed/DHT/PEX endpoints, seed/DHT failures, dht fallbacks, stage timeouts, caps hit,
  pex accepted/dropped, announce allowed/refused, total duration;
- fixed label sets/whitelists, hard series cap, no peer addresses, item ids, info hashes or secrets
  in metrics; status JSON remains operator-only;
- wire it so bootstrap failures (seed disabled/dead, DHT timeout, no PEX peers) are visible without
  exposing peer data.

### 8.2 DHT announce wiring (after trust)

- Replace the hard-coded `AnnounceInput::lookup()` in the live provider with a session-aware input:
  shared + verified + mode-permitted + effective listener port.
- Announce only from seed sessions for trusted/verified items; download-only sessions and startup
  never announce.
- Bound announce frequency; do not announce from every 60 s discovery refresh blindly; record
  counts/refusals and tests for each gate branch.
- Ensure privacy: announce only with explicit wide opt-in; `mode = lan` does not announce.

### 8.3 Seed operator readiness

- Follow `../peer-discovery` D20: production seed server/crawler remains a separate spec.
- This program documents the operator readiness contract: authoritative DNS with `A`/`AAAA`/TXT
  `v1`, low TTL rotation, liveness removal, no swarm key/credentials, no extra leakage; private
  seed on a LAN/closed community is the pilot path.
- A seed is a bootstrap hint only; content discovery still requires a peer with the swarm (static,
  DHT announce or PEX after first connection).

---

## 9. Security model and threat map

| Threat | Impact | Control |
|---|---|---|
| Malicious content under valid hash | User installs/serves unsafe content | Signed locks/`.arcalink`, trust policy, quarantine; pickle warnings remain |
| Tampered file after signing | Silent corruption | Content root + file hashes re-verified before use; signature mismatch fails closed |
| Unknown/revoked key | Malicious publisher accepted | Fail-closed policy, revocation effective policy, re-sign path |
| Replay of old signed lock | Downgrade to older content | Bind id/source/revision/timestamp/content root; policy can require freshness/current revision |
| Path traversal/metadata abuse | Files outside item root | Existing strict normalization + validation; trust verification only after safe layout |
| Parser/wire exploit | Crash/DoS/compromise | Existing fuzz/bounds; dependency audit; no new unsafe parsing |
| Connection/request flood | Resource exhaustion | Per-session bounds + global rate-limit/proxy contract; backoff/bans |
| Discovery poisoning/eclipse | Dead/adversarial peers, privacy leak | Validation/caps/backoff; no metrics addresses; wide opt-in; trust still required |
| Seed/DHT announcement privacy | IP/swarm interest leaked | Announce gated by trust+verified+wide; LAN default; counts-only logs |
| Redistribution/licence violation | Legal/ethical exposure | Existing sharing policy + trust policy; quarantine; docs; not legal advice |
| Key compromise | Forged signatures | Revocation, rotation, overlap, audit, recovery docs; no key in archive |
| Quarantine data loss | Operator loses content | Same-volume rename, audit, explicit recovery, never delete source; fail-closed block when rename impossible |
| Backward incompatibility | Old archives break | Sidecars, schema 1 unchanged, golden/old-fixture tests |

---

## 10. Compatibility and migration

- Manifest schema 1 and lock schema 1 unchanged; old archives load and serve locally in
  `local_only`.
- Trust sidecars are optional; absence = unsigned, never verified. Signed payload excludes target,
  so relocating/restoring an item does not invalidate provenance.
- Additive config only: `[trust]` with defaults and optional `config/trust-keys.toml`; old
  `arca.toml` files load unchanged.
- Additive CLI/admin/status fields; existing command semantics and public routes unchanged in
  `local_only`; stricter modes intentionally hide untrusted/unsigned items from public routes.
- Migration is explicit and previewed: sign complete items, verify, record audit; read-only volumes
  are never written during backfill.
- Backups include `00_meta/trust/` and key-policy config; losing state loses trust decisions, not
  archive content; document recovery.

---

## 11. Observability and release evidence

- Trust counters/status: items verified/unsigned/tampered/revoked/quarantined, verification
  duration/failure reason codes, key count (not private keys), quarantine count; bounded labels, no
  content/secret/address leakage in metrics.
- Evidence required per gate: deterministic content-root vectors, signature/tamper matrix,
  rotation/revocation/replay tests, quarantine recovery, old-archive compatibility, launch-gate
  negative tests, dependency advisory output/triage, rate-limit/proxy validation, discovery metric
  cardinality/redaction tests.
- Release notes/docs state what is and is not signed, how to verify/rotate/revoke, residual risks and
  that no external audit claim is made.

---

## 12. Rollout order

1. Ship content root + RSA-4096 signing artifacts with default `local_only`; sharing remains
   off/untrusted blocked.
2. Enforce policy in start/download/runner/import/serving paths with quarantine and audit.
3. Close key lifecycle and tamper evidence; pass release gates.
4. Close dependency audit and exposure/rate-limit contract; expose discovery counters; pilot trusted
   static LAN peers with signed items.
5. Open `lan_trusted` only after S004 trust/tamper evidence and S005 dependency/exposure checks
   (D39).
6. Wire DHT announce and private-seed/wide pilot per D30; open `strict`/wide only after S006
   announce/seed readiness plus S007 release-gate evidence (D39).
7. Production seed server remains a separate spec once trust and exposure gates have evidence.

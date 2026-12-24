# Risks and open questions

## Risks

| ID | Risk | Impact | Mitigation | Session |
|---|---|---|---|---|
| R1 | SHA-256/content root is mistaken for trust. | Malicious content accepted as "verified". | Separate integrity and trust states; no "verified" label without a valid trusted signature; docs explicitly say checksums are not provenance. | 001–003, 007 |
| R2 | Canonicalization ambiguity makes content roots differ across platforms/versions. | False tamper alerts or signature mismatches; archived roots become unusable. | Versioned domain prefix, fixed path/size/hash rules, golden vectors, tests on Windows/Linux path cases. | 001 |
| R3 | Old archives with unsigned locks stop working or get silently trusted. | Compatibility break or unsafe regression. | Sidecars only, schema 1 unchanged, absence = unsigned not verified, old-fixture tests. | 002, 003 |
| R4 | Private signing key leaks through archive, logs, metrics, backups or git. | Attacker can forge trusted content. | Keep keys outside archive/state backups; restrictive permissions; redaction tests; docs and explicit backup warning. | 001, 002, 004 |
| R5 | Key compromise or revocation is not effective. | Revoked publisher can still sign accepted content. | Fail-closed revocation records, overlapping rotation window, effective policy, re-sign flow, tamper tests. | 004 |
| R6 | Replay of an older signed lock downgrades content. | User gets outdated/vulnerable release. | Bind id/root/source/revision/timestamp in signed payload (target excluded); optional freshness/current-revision policy; replay tests. | 004 |
| R7 | Verification happens after files are served/sown/seeded. | Untrusted content exposed before rejection. | Enforce verification before use at every boundary; quarantine before publish/serve; negative tests; hide untrusted in stricter modes. | 003 |
| R8 | Quarantine deletes or loses content or leaves an early valid lock. | Data loss or false completion. | Same-volume atomic rename, audit record, never delete source, explicit recovery, lock-last invariant tests; on read-only/full volume record audit and block without moving/deleting. | 003 |
| R9 | Policy is confusing or defaults too permissive. | Untrusted peers enabled accidentally. | `local_only` default, launch gate in config/start paths, structured errors, explicit opt-in docs and UI warnings. | 003, 007 |
| R10 | Verification of multi-GB models is too slow or uses too much memory. | Poor UX, OOM, operators skip verification. | Streaming bounded hashing, optional checkpoint/resume, measure with large fixtures. | 001, 004 |
| R11 | `.arcalink` import becomes an SSRF or path attack. | Host compromise or unintended downloads. | First cut is manual local file/CLI only (no network fetch); validate signature/content root and safe paths; fuzz/abuse tests. | 002, 003 |
| R12 | Dependency advisory scan cannot run offline or ignores findings. | Known vulnerability ships. | Try `cargo audit`/RustSec (including the new `rsa` crate); triage every finding to fix or accepted risk with owner/rationale/evidence/expiry; update `deny.toml`/release notes. | 005 |
| R13 | Global rate limiting is skipped for wider exposure. | DoS/resource exhaustion. | Add bounded in-process global connection/rate limits for the sharing listener and document/test the mandatory reverse-proxy/firewall contract for non-loopback exposure; keep session limits. | 005 |
| R14 | Discovery metrics leak addresses, ids, hashes or cardinality explodes. | Privacy leak or monitoring DoS. | Counts-only fixed labels/whitelists, hard series cap, no addresses/ids/hashes/secrets, redaction/cardinality tests. | 005 |
| R15 | DHT announce runs for download-only/unverified/LAN items. | Privacy leak and unintended exposure. | Session-aware announce input gated by shared+verified+mode+port; tests for every branch; no startup announce. | 006 |
| R16 | Announce wiring reintroduces a bootstrap gap or hot loop. | Discovery fails or spams DHT. | Bound announce frequency, verify bootstrap with static/private seed fallback, counters and logs. | 006 |
| R17 | Seed operator contract is treated as an implementation. | Users expect a seed server that does not exist. | Explicitly state production seed server/crawler is a separate future spec; this program documents readiness only. | 006 |
| R18 | Trust policy is mistaken for legal redistribution permission. | Legal/ethical harm. | Keep existing licence policy and warnings; docs state trust signature does not grant redistribution; quarantine/block remain. | 003, 007 |
| R19 | Pickle-based models execute code after a trusted download. | Host compromise on user machine. | Integrity/trust does not make content safe to load; keep pickle warnings, recommend safetensors/trusted sources, document residual risk. | 003, 007 |
| R20 | Launch gate blocks legitimate local workflows. | Operator friction or bypass attempts. | `local_only` preserves local reading/verify; explicit static/private LAN pilot path; clear structured errors and docs. | 003, 005 |
| R21 | Scope creep turns this into a seed server, tracker or public registry. | Unshippable program and new attack surface. | Non-goals and session boundaries; DHT announce gating/readiness only; separate spec for seed server. | all |
| R22 | Tests rely on network/external services and become flaky. | CI instability. | Offline default; deterministic fixtures/golden vectors; network/interop tests gated and reproducible. | all |
| R23 | New schemas break future evolution. | Migration pain. | `schema` fields with versioning, unknown-field tolerance, additive config, explicit versioned prefixes. | 001–004 |
| R24 | Windows/Linux permission/ACL differences leave key files readable. | Key exposure. | Enforce Unix mode (`0600`); document Windows ACL guidance and test/check where possible; accepted risk if unobserved. | 001, 004, 007 |
| R25 | Gate opening is decided without evidence. | Untrusted sharing enabled prematurely. | Staged hard gates (D39); written accepted risks with owner/rationale/evidence/expiry; Session 007 assembles evidence before opening. | 005–007 |
| R26 | RSA-4096 signing/verification is slower and produces large signatures/keys. | Verification adds latency; larger sidecars/`.arcalink`. | Sign only on explicit action; verify streaming/cached status; bound sidecar size; measure with large item counts; RSA-PSS/SHA-256 only. | 001, 004 |
| R27 | RSA-4096 deviates from `RELEASE.md` Ed25519 wording. | Docs and release notes contradict implementation. | Record deviation in README/context; Session 007 updates `RELEASE.md` wording and release notes. | 007 |
| R28 | Canonical JSON implementation differs from the frozen rules. | Signatures verify on one build but fail on another. | Freeze exact escaping/key-order/type rules, reject floats/duplicate keys, golden vectors from raw bytes, round-trip tests across platforms. | 001, 002 |

## Resolved questions (2026-12-24)

All prior open questions were resolved and recorded as D1–D39 in [`README.md`](README.md):

1. **Crypto/key format:** RSA-4096 RSA-PSS/SHA-256 via RustCrypto `rsa`; PKCS#8 PEM private key
   (0600), SPKI DER public key, `rsa4096:sha256` key id, base64 signature (D5/D25). Confirms
   deviation from `RELEASE.md` Ed25519 wording (R27).
2. **Empty git file list:** header-only empty-list content root; repo/commit/revision signed
   separately (D32).
3. **Untrusted public serving:** `local_only` keeps local unsigned serving; `lan_trusted`/`strict`
   hide unsigned/untrusted items from public catalog/routes (`404`), admin retains visibility;
   quarantined/revoked blocked in every mode (D34).
4. **Rate limiting vs reverse proxy:** both bounded in-process global limits for the sharing listener
   and documented/tested reverse-proxy/firewall contract for non-loopback exposure (D38).
5. **Replay/freshness:** bind id/root/source/revision/timestamp; optional `max_signature_age` and
   current-revision checks; no default cutoff (D35).
6. **Quarantine on read-only/full volume:** fail closed; record audit in state and block use without
   moving/deleting; operator action required (D27).
7. **`.arcalink` transport:** manual local file/CLI/JSON only in first cut; no network fetch/public
   route (D36).
8. **Gate opening:** staged evidence gates; `lan_trusted` after S004+S005, `strict`/wide after
   S006+S007, waivers as written accepted risks with expiry (D39).
9. **Signing serialization / payload:** canonical JSON (D31); target excluded from signed payload
   (D6); content-root canonicalization D23; policy schema D33; default mode D26; launch-gate
   enforcement D37; bootstrap order D30.

Resolved in the second decision round: RSA-PSS salt length is fixed at **32 bytes** (D25), and
canonical JSON is produced by a **small custom deterministic writer** for the typed envelope with no
new canonicalization crate (D31). Residual confirmations for Session 001: crate availability/build in
the offline environment; exact PKCS#8/SPKI parsing and RSA-PSS parameter wiring in the chosen crate;
Windows ACL guidance for key files.

## Accepted risks for the first slice

> Session 007 records the final accepted-risk register with owner role, rationale, evidence and
> expiry, the finding triage and the staged D39 gate decision in
> [`release-gate.md`](release-gate.md). In short: `lan_trusted` is open for the explicit trusted
> static/private LAN pilot; `strict`/wide public untrusted-peer release support remains closed
> pending named external/operational gates (production seed/operator service, external audit,
> Windows CI observation, git hardening review, key-store hardening, dependency exceptions).

- No passphrase-protected key store, OS keyring or HSM; key file permissions and operator backup are
  the security boundary. RSA-4096 keys/signatures are larger and slower than Ed25519.
- No external security audit; internal review, fuzzing and documented accepted risks only.
- No production seed server/crawler; private/static bootstrap only until a separate spec.
- No tracker, relay, hole punching, v2/hybrid or anonymity transport.
- First-cut `.arcalink` ingestion is manual only (no URL fetch/route).
- No change to existing public route semantics in `local_only`; stricter modes intentionally hide
  untrusted/unsigned items from public routes.
- Old unsigned archives remain locally usable in `local_only` but are not trusted for untrusted
  peers.

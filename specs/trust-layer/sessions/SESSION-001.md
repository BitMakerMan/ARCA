# SESSION-001 — Trust contract, canonical content root and signing primitives

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md` §2.2–2.3/§6
  and `../plan.md` Session 002 before changing anything.
- Build Session 002 on `src/trust/`: `content_root::{from_entries, ContentRoot}`,
  `verify::{hash_file_streaming, verify_item_content_root, verify_item_files}`,
  `canonical_json::{JsonValue, to_canonical_bytes}`, and
  `crypto::{SigningKey, PublicKey, SigningDomain, signing_input}`. Use `SigningDomain::Lock` for the
  lock sidecar and `SigningDomain::ArcLink` for `.arcalink`.
- Implement sidecar write/read under `00_meta/trust/items/<safe-id>.json` atomically on writable
  volumes only (read-only volumes refuse); sign the exact payload from
  `target-architecture.md` §2.2 excluding `target` (D6); keep manifest/lock schema 1 unchanged.
- The `.arcalink` `gated` question is resolved: D31 was amended to allow booleans (no floats/null)
  and `JsonValue::Bool`/`JsonValue::boolean` is implemented with tests; lock sidecar payloads contain
  no booleans.
- Keep `arcad verify --hash` semantics unchanged; add additive trust CLI/status only per Session
  002; do not add policy modes, quarantine rename/audit, runner/UI changes, sharing start enforcement,
  DHT announce or rate-limit work.
- Re-run `cargo fmt --all`, `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`
  and `cargo test --all-targets`; update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and write
  `sessions/SESSION-002.md` from `sessions/TEMPLATE.md`.

## Objective

Execute plan Session 001: confirm the trust contract against the current code and implement
deterministic content-root, canonical-JSON and RSA-4096 signature primitives behind offline tests,
without changing existing sharing behavior or manifest/lock schema 1.

## Plan tasks attempted

- [x] Confirm D1–D39 against the current code; record any deviation.
- [x] Add canonical content-root derivation and golden vectors (single, multi, unicode, empty, git header-only root).
- [x] Add RustCrypto `rsa` RSA-4096 RSA-PSS/SHA-256 (fixed 32-byte salt), key-id/key-file rules, custom canonical JSON writer and sign/verify primitives with tests.
- [x] Add streaming bounded-memory verification helper and old-lock compatibility fixtures.
- [x] Confirm launch-gate enforcement points, mode names, trust-keys schema and serving semantics.
- [x] Update `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and this note.

## Changes

- `Cargo.toml` — added `rsa = { version = "0.9", features = ["pem", "sha2"] }` (resolved
  `0.9.10`), `rand_core = { version = "0.6", features = ["getrandom"] }`, `base64 = "0.22"`; added
  dev-profile `opt-level = 3` overrides for `rsa` and `num-bigint-dig` so RSA-4096 key generation in
  tests is quick (release profile unchanged).
- `Cargo.lock` — dependency resolution for `rsa` 0.9.10, `rand_core` 0.6.4, `base64` 0.22 and
  transitive crates.
- `src/lib.rs` — exposed `pub mod trust;`.
- `src/trust/mod.rs` — module re-exports and `TrustError` with safe Display/Error messages (no
  secret material).
- `src/trust/canonical_json.rs` — deterministic canonical JSON writer for typed trust envelopes
  (D31): UTF-8, compact, sorted object keys by UTF-8 bytes, deterministic minimal string escaping
  plus lowercase `\u00xx` controls, arrays in order, strings/integers(`i128`)/booleans/arrays/objects
  (no floats/null), duplicate-key rejection, `serde_json` conversion rejecting floats/null; golden
  byte vectors and escaping/sorting/nesting/boolean tests.
- `src/trust/content_root.rs` — domain-separated (`arca.content-root.v1\n`) SHA-256 over
  canonical-layout-sorted `<normalized-path>\0<size-decimal>\0<sha256-lowercase-hex>\n` entries
  using `canonical_layout`/`normalize_path` plus safe-relative validation; uppercase hashes are
  normalized to lowercase; header-only empty-list root (`5486843c...`); golden vectors for single,
  multi, unicode, empty file and empty git list; strict parser.
- `src/trust/crypto.rs` — RSA-4096 RSA-PSS/SHA-256 with explicit fixed 32-byte salt via RustCrypto
  `rsa`; PKCS#8 PEM LF private key encode/decode and file helper with 0600 on Unix; SPKI DER public
  key encode/decode; `key_id = "rsa4096:" + hex(SHA-256(SPKI DER))`; standard padded base64
  signatures; `SigningDomain::{Lock, ArcLink}` prefixes `arca.lock.v1\n`/`arca.arcalink.v1\n`;
  in-memory sign/verify helpers; redacted Debug and safe errors; tests for round-trip, key-file
  permissions, wrong key, tampered bytes, wrong domain, invalid base64/key material, golden public
  key/key-id vector, domain signing-input golden vector.
- `src/trust/verify.rs` — bounded 64 KiB streaming file hashing/verification helper, item-root
  resolution, content-root derivation from item root + lock/entries, tamper/size/missing/unsafe
  tests, empty git item test, and an old lock compatibility fixture test.
- `specs/trust-layer/README.md` — status updated; Q4 resolution wording corrected from
  `rsa4096:sha256` to `rsa4096:<sha256-spki-hex>` (matching D25).
- `specs/trust-layer/progress.md` — status/table/log/blockers/verification and Q4 wording updated.
- `specs/trust-layer/plan.md` — Session 001 status Done and tasks checked.
- `specs/trust-layer/NEXT-SESSION-PROMPT.md` — refreshed for Session 002.
- `specs/trust-layer/sessions/SESSION-001.md` — this note.

## Verification

- `cargo fetch` → resolved and downloaded `rsa` v0.9.10 and dependencies successfully.
- `cargo fmt --all` → success, exit 0.
- `cargo fmt --all -- --check` → success, exit 0.
- `cargo clippy --all-targets -- -D warnings` → success, exit 0, no warnings emitted (the
  pre-existing `package.homepage` manifest warning did not appear with cargo 1.100.1).
- `cargo test --all-targets` → success, exit 0:
  - lib unittests: 695 passed, 0 failed, 0 ignored, 0 filtered out (after the
    boolean canonical-JSON follow-up test).
  - main unittests: 667 passed, 0 failed, 0 ignored, 0 filtered out.
  - Full test run completed in 1.60 s (lib) / 0.65 s (main).
- `cargo test --lib trust::` during development initially failed on two golden-value typos in the new
  tests (unicode fixture hash/size mismatch and old-lock path expectation); both expectations were
  corrected against the documented formula and the full suite passed.

## Decisions and deviations

- **D1–D39 confirmed against the code; no code fact contradicts a decision.** Key confirmations:
  - `src/archive.rs` keeps manifest schema 1 and lock schema 1; locks have file SHA-256/piece fields
    but no signature/content root/publisher identity (D2/D3/D4/D24).
  - `src/metainfo/canonical.rs` provides `canonical_layout`/`normalize_path`; `persist.rs::verify_item`
    is streaming integrity verification only (D4/D12/D23).
  - `src/import.rs`/`src/hf.rs` quarantine conflicting/mismatched files as `.bad-*` without trust
    audit/state; lock writes last (D10/D27).
  - `src/config.rs::Config::load` validates additive sections; sharing defaults disabled with
    `sharing.mode = lan|wide` and public DHT/seed defaults; trust policy is additive and not yet
    implemented (D1/D8/D26/D37).
  - `src/sharing/manager.rs` owns opt-in/start/seed/download policy; `runtime/provider.rs` always
    calls `AnnounceInput::lookup()`; no trust or announce gating exists yet (D9/D17/D29/D34).
  - `src/runner.rs::pull` verifies blob size/SHA-256 only; `src/server.rs` serves complete items on
    public read-only routes with admin on a separate router; no trust filter exists yet (D9/D34).
- **RSA-4096 deviation from `RELEASE.md` Ed25519 wording** remains recorded in `README.md` and
  `context.md`; Session 007 updates `RELEASE.md` wording and rationale (D5/D25). Confirmed for the
  Session 007 task.
- **Crypto implementation confirmation (D5/D25/D31):** `rsa` 0.9.10; RSA-PSS/SHA-256 with fixed
  32-byte salt passed explicitly to both `SigningKey::new_with_salt_len` and
  `VerifyingKey::new_with_salt_len`; PKCS#8 PEM (LF), SPKI DER, `rsa4096:` + lowercase hex
  SHA-256(SPKI DER), standard padded base64; keys must be 4096-bit or load is rejected. Private key
  Debug output is redacted and errors avoid key/PEM content. The `rsa` crate was not in the local
  Cargo cache before this session but downloaded successfully.
- **Canonical JSON (D31)** uses lowercase `\u00xx` for non-short control escapes (golden vectors
  freeze this). The typed value has no float/bool/null variants; `try_from_serde` rejects them.
- **Content root (D23/D32)** uses `canonical_layout`/`normalize_path`, additionally requires
  `safe_relative` (rejecting reserved/device/control paths), normalizes uppercase entry hashes to
  lowercase, and uses the documented header-only root for empty lists.
- **Build tuning deviation:** dev-profile `opt-level = 3` only for `rsa` and `num-bigint-dig` keeps
  the RSA-4096 keygen tests at ~1.6 s; this does not change release builds or runtime behavior.
- **Planned Session 003 enforcement points (recorded, not implemented):**
  - **Config validation (D37):** `src/config.rs::Config::load` (add a trust-validation step beside
    `validate_sharing`) validates additive `[trust]` and the separate `config/trust-keys.toml`;
    relative paths resolve from the config directory like volumes/cache/state.
    `src/sharing/settings.rs` patches reload through `Config::load`, so saved settings get the same
    validation. Launch-gate config checks start here: sharing off by default, block wide/public
    DHT/seed for untrusted peers while the gate is closed, require explicit opt-in; structured
    errors.
  - **Runtime start-path guard (D37):** `src/sharing/manager.rs` (`new`/`new_or_disabled`,
    `set_master`, `enable`, `start`/`start_one`, `endpoints`), `src/sharing/runtime/provider.rs`
    (`LiveEndpoints::from_config`), `src/sharing/runtime/driver.rs` session/discovery start path and
    `src/sharing/state.rs` master opt-in; preserve the explicit static/private LAN pilot path.
  - **Mode names (D26):** trust modes are `local_only` (default), `lan_trusted`, `strict`; these are
    separate from existing `sharing.mode` (`lan`/`wide`), which stays unchanged and is validated in
    combination by the launch gate.
  - **Trust-keys schema (D33):** versioned `config/trust-keys.toml` with `schema = 1`, `[[keys]]`
    (`key_id`, `name`, `scopes`) and `[[revoked]]` (`key_id`, `effective`, `reason`); `[trust]` in
    `arca.toml` holds `mode`, flags, `keys_file`, optional `max_signature_age_secs` (no default
    cutoff, D35) and `require_current_revision`; no private keys.
  - **Public serving (D34):** `src/server.rs` public routes `/api/catalog`, `/api/items/{id}`,
    `/api/docs/{id}`, `/files/{id}/{*path}`, `/zip/{id}`, `/v2`/OCI and HF resolve/fallback routes.
    In `lan_trusted`/`strict`, unsigned/untrusted items are filtered from the public catalog and
    return `404` on public routes; quarantined/revoked items are blocked in every mode; `local_only`
    keeps legacy local serving; admin (`src/admin.rs` separate router) retains visibility; existing
    route contracts stay unchanged. Other Session 003 boundaries: `runner.rs::pull`,
    `import.rs` apply/lock, `sharing/manager.rs::start_one`, and `metainfo::persist::verify_item`
    (integrity first).
- **`.arcalink` `gated` encoding (resolved in follow-up):** `gated` stays a JSON boolean; D31 was
  amended in `README.md`, `target-architecture.md`, `plan.md` and `progress.md` to allow booleans
  alongside strings/integers/arrays/objects (still no floats/null), and the writer gained
  `JsonValue::Bool`/`JsonValue::boolean` with tests. Lock sidecar payload has no booleans.

## Blockers / failures

- No blocker. `rsa` was not pre-cached in `~/.cargo`, but `cargo fetch` downloaded it and the build
  works from the local cache afterward. If a future environment is fully offline without a populated
  cache/vendor directory, `cargo` will need the crate cache provided first.
- Initial trust test run had two test-fixture expectation typos (not implementation failures); fixed
  and re-run green as recorded above.

## Open questions

- None; D1–D39 were confirmed as written and the `.arcalink` `gated` encoding was resolved by
  allowing booleans in D31 with implementation and tests.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs` untouched;
  `src/trust` is additive and the old-lock fixture loads/derives a root without touching the lock.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  no — primitives only; no protocol, discovery, transport or seed code changed.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no — config
  defaults and sharing manager/state/runtime untouched.
- Private key, secret, peer address, file content or unbounded identifier leaked into logs, metrics,
  status, `.arcalink` or artifacts: no — private keys are only written by an explicit helper with
  0600 on Unix; Debug redacts private key; errors avoid key/PEM contents; tests use a generated temp
  key plus a public SPKI fixture; no logs/metrics/status/descriptor outputs added.
- Verification happened after seeding/downloading/serving/installing instead of before use: no — no
  consumer flow changed; streaming helper reads and verifies files before returning a root; existing
  `verify_item` unchanged.
- A failed verification was silently re-baselined or deleted the only source: no — trust helpers are
  read-only and never write/re-baseline/quarantine; test asserts old lock is unchanged and no trust
  directory is created.
- A heavy or flaky test was added to the fast PR CI loop: no — RSA-4096 key generation happens once
  per test binary (~1.6 s with the dev-profile crypto crate optimization); full suite ran in 1.73 s
  (lib) / 0.65 s (main); golden tests are deterministic and offline.
- An interop or network claim was made without a recorded version/artifact/command: no — no interop
  or network test/claim made; `cargo fetch` result recorded above.
- A finding was left untriaged: no — no findings raised; fmt/clippy/tests are clean.
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: no — only
  `src/lib.rs` module exposure and Cargo dependencies/profile were added; existing code paths
  unchanged.

## Next task

Session 002, task 1: add sidecar write/read under `00_meta/trust/items/<safe-id>.json` atomically on
writable volumes only, with read-only volumes refusing writes.

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (working tree uncommitted)
- Date: 2026-12-24
- Session note created by: Session 001 implementation (opencode)

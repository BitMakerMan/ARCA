# SESSION-002 — Signed lock sidecars, `.arcalink` and trust CLI

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md` §3–5/§7.1/§10
  and `../plan.md` Session 003 before changing anything.
- Build Session 003 on `src/trust/`: sidecar/arcalink sign and verify APIs are implemented and
  tested; sidecars live at `00_meta/trust/items/<safe-id>.json`, are atomic and writable-only, and
  exclude target (D6). `.arcalink` is local file/CLI only (D36).
- Sidecars and descriptors store only `publisher.key_id`; verification currently takes an explicit
  `PublicKey`. Session 003 adds `[trust]` + `config/trust-keys.toml` and resolves trusted/revoked
  keys from policy.
- `TrustState` currently has `Unsigned`, `Signed` (payload/lock/files matched, no key check),
  `Verified`, `Mismatch`, `Invalid`. Add `trusted`/`revoked`/`quarantined` policy statuses where
  required; keep D19 (never label hash-only integrity as verified).
- `arcad verify --hash` now prints an additive `trust:` line (`unsigned`/`signed`/`verified`/
  `mismatch`/`invalid`) without changing integrity errors or exit status; optional
  `--trust-public-key` lets it reach `verified`. Existing commands and manifest/lock schema 1 are
  unchanged.
- Implement Session 003: additive `[trust]` config + versioned `trust-keys.toml`, structured policy
  evaluation, verification before use at all listed boundaries, D34 public serving visibility,
  D27 quarantine + audit fallback, D37 launch gate, tests and docs. Do not add DHT announce,
  rate limits/proxy work, runner/UI changes beyond enforcement, or key rotation workflow.
- Re-run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets`; update
  `progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` and write `sessions/SESSION-003.md`.

## Objective

Execute plan Session 002: sign a complete verified item into the additive lock sidecar, produce and
validate `.arcalink` descriptors, add additive trust CLI and verify status without touching manifest
schema 1, lock schema 1, existing command semantics or sharing policy.

## Plan tasks attempted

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

## Changes

- `src/trust/payload.rs` (new) — shared `TrustFile`, canonical file-list derivation/validation,
  canonical files JSON, RFC3339 `signed_at` validation/now helper, size total helper and atomic
  temp+rename write helper.
- `src/trust/sidecar.rs` (new) — strict lock sidecar/payload/publisher/file wire types
  (`#[serde(deny_unknown_fields)]`, required fields), `LockSidecar` canonical signing envelope
  (`schema`, `item_id`, `content_root`, `publisher.key_id`, `payload`; target and publisher name
  excluded), signing/verification against lock/files/content root, atomic sidecar write/read under
  `00_meta/trust/items/<safe-id>.json`, read-only refusal, target-relocation support,
  `TrustState`/`TrustStatus` and read-only status evaluation.
- `src/trust/arcalink.rs` (new) — `.arcalink` typed descriptor and `arca.arcalink.v1` canonical
  signing envelope (`schema`, `kind`, `item_id`, `content_root`, `publisher.key_id`, `source`,
  `license`, `gated` boolean, `redistributable`, `files`, `signed_at`; algorithm/signature and
  `publisher.name` excluded), sign/parse/write/read/verify, unknown-field tolerance, local item
  matching, source-path sanitization, manifest/licence/gated derivation and no-network local file
  ingestion.
- `src/trust/mod.rs` — added modules/re-exports, fail-closed error variants (`InvalidItemId`,
  `InvalidEnvelope`, `UnsupportedSchema`, `UnsupportedAlgorithm`, `KeyMismatch`, `ReadOnlyVolume`,
  `Mismatch`) with safe Display messages, and shared `OnceLock` test key/temp helper.
- `src/trust/crypto.rs` — tests reuse the shared RSA-4096 test key instead of generating a second
  one.
- `src/main.rs` — added `arcad trust` subcommand tree (`key generate`, `key export-public` with
  `export` alias, `sign`, `verify`, `inspect`/`status`, `arcalink create`/`produce`,
  `arcalink verify`, `arcalink inspect`), key/config loading patterns, writable-volume refusal,
  read-only trust status in `cmd_verify` with additive `trust:` lines when `--hash` is used and
  optional `--trust-public-key`; existing command semantics and exit behavior unchanged; CLI
  parse/export unit tests.
- `docs/CLI.md` — documented implemented `trust` commands, sidecar/descriptor behavior, key
  handling, redaction, read-only refusal, and additive `verify --hash` trust status.
- `docs/CONFIGURATION.md` — documented implemented trust artifacts, sidecar path, `.arcalink`
  metadata/locality and private/public key storage rules; explicitly notes policy modes/trusted
  keys/revocation/quarantine are not yet configured here.
- `specs/trust-layer/README.md` — status line updated to Session 002 complete and documents link
  refreshed for Session 003.
- `specs/trust-layer/progress.md` — status table, session log, Session 002 blockers note and
  verification log updated.
- `specs/trust-layer/plan.md` — Session 002 marked Done with all tasks checked.
- `specs/trust-layer/NEXT-SESSION-PROMPT.md` — refreshed for Session 003.
- `specs/trust-layer/sessions/SESSION-002.md` — this note.

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 713 passed, 0 failed, 0 ignored
  (7.16 s); main unittests 715 passed, 0 failed, 0 ignored (includes CLI parse/export tests,
  2.43 s); offline with one shared RSA-4096 test key.
- Focused development run: `cargo test --lib trust::` → 44 passed, 0 failed (trust module tests,
  including sidecar/arcalink matrices and golden envelopes).

## Decisions and deviations

- **Lock sidecar strictness:** lock sidecar envelope, payload, publisher and file objects reject
  unknown/extra fields and missing required fields (`deny_unknown_fields`), and validation rejects
  unsupported schema/algorithm, bad signature syntax, non-RFC3339 `signed_at`, mismatched
  item/root/payload ids and non-canonical file entries. This satisfies "unknown or missing fields
  fail closed" and ensures a sidecar `payload.target` is rejected.
- **`.arcalink` tolerance:** descriptor top-level/nested unknown fields are ignored per §2.3;
  required known fields remain mandatory and values (boolean `gated`, canonical file list, roots,
  algorithm) are validated. Signature bytes are computed from the typed known fields only, so
  changing `publisher.name` or adding unknown fields preserves verification.
- **Canonical file list:** sidecar/descriptor file lists are normalized via canonical layout order
  with normalized safe paths and lowercase SHA-256, matching the content-root formula. Sidecar
  verification compares the full canonical file list exactly against the lock; `.arcalink` local
  match compares the file set independent of descriptor order. Lock `total_bytes` is bound (using
  the file sum when an old lock has `total_bytes == 0`, and rejecting nonzero totals that disagree
  with the file list).
- **Signing audit:** Session 002 writes only the sidecar atomically and reports a summary; no
  separate trust audit file was added because trust quarantine/audit state is explicitly a
  Session 003 non-goal. Signing verifies all files/content root before writing and never modifies
  lock/manifest/files.
- **Key resolution:** per §2.2–2.3, sidecars/descriptors carry only `publisher.key_id`. Until
  Session 003 adds trusted-key policy, verification accepts an explicit public key
  (SPKI DER) via `--public-key`/`--trust-public-key`; `trust key export-public` derives SPKI DER
  from the private key. No private key material is printed or stored in artifacts.
- **Status vocabulary:** `TrustState` exposes `unsigned`, `signed`, `verified`, `mismatch`,
  `invalid`; `signed` means the sidecar payload matches the lock/files/content root but no public
  key was supplied for signature verification (so D19 is not violated), and `verified` requires
  cryptographic signature verification. Policy states (`trusted`, `revoked`, `quarantined`) are
  deferred to Session 003/004.
- **`verify --hash`:** integrity logic and exit behavior (`report.errors`) are unchanged; trust
  status lines are printed only when `--hash` is requested and never alter exit status. The
  optional `--trust-public-key` flag is additive.
- **Golden vectors:** canonical unsigned signing envelopes for lock sidecar and `.arcalink` are
  frozen as exact byte strings using the existing fixture key id; RSA-PSS signatures are
  randomized so round-trip/tamper tests cover signatures. Old lock bytes remain unchanged after
  signing (tested), and old unsigned locks report `unsigned`/content-root verification works.
- **Source sanitization:** `.arcalink` generation omits machine-local absolute/drive/`file:`/tilde
  paths from `source.repo`/`source.url` and derives a canonical web URL only when http(s); tests
  assert no target path, temp root path or private key appears in generated artifacts.
- **Public key export:** `trust key generate` writes the private key with the existing
  `write_private_key_file` helper (PKCS#8 PEM, 0600 on Unix) and also writes SPKI DER to
  `--public-output` or `<output>.spki`, printing key id and both paths; existing private key files
  are not overwritten without `--force`. `trust key` commands do not create a configuration/archive.

## Blockers / failures

- No blocker. During development clippy flagged `build_arcalink`'s argument count; it was refactored
  to use `ArcLinkDetails`, after which all checks passed. Initial compile errors from
  `CanonicalJsonError`/`anyhow` return types were fixed by explicit conversion and a local
  `io::Error` atomic writer.

## Open questions

- None blocking Session 003. Session 003 must decide how `TrustState::Signed`/`Verified` map to
  policy outcomes (`trusted`, `revoked`, etc.) and how `verify --hash` should consult configured
  trusted keys without changing default `local_only` integrity semantics.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs` untouched;
  sidecars are additive under `00_meta/trust/items/`; old locks load and old lock file bytes remain
  unchanged in tests.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  no — no protocol, discovery, transport or server code changed.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no — config
  defaults, sharing manager/state/runtime and launch behavior untouched.
- Private key, secret, peer address, file content or unbounded identifier leaked into logs, metrics,
  status, `.arcalink` or artifacts: no — private keys are only written via the existing 0600 helper
  and never printed; CLI prints key id/paths only; errors redact key/PEM contents; sidecars contain
  relative item paths only; `.arcalink` omits local paths and contains no private material; tests
  assert absence of target/root/private-key strings.
- Verification happened after seeding/downloading/serving/installing instead of before use: no — no
  consumer flow changed; signing verifies lock/files/content root before writing; verification
  paths are read-only and never write the archive.
- A failed verification was silently re-baselined or deleted the only source: no — verification
  never writes lock/manifest or deletes files; old lock unchanged test and read-only sidecar tests
  confirm; signing refuses read-only volumes.
- A heavy or flaky test was added to the fast PR CI loop: no — offline deterministic tests reuse
  one RSA-4096 test key via `OnceLock`; full suite completed in 7.16 s (lib) / 2.43 s (main).
- An interop or network claim was made without a recorded version/artifact/command: no — no network
  or interop test/claim made; `.arcalink` inspection/verification is local file only.
- A finding was left untriaged: no — fmt/clippy/tests clean.
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: no —
  only additive `trust` CLI, optional `verify --trust-public-key`/trust status lines, docs and
  `src/trust` modules; existing commands, public routes, schema and exit behavior unchanged.

## Next task

Session 003, task 1: add additive `[trust]` configuration (`local_only` default, `lan_trusted`,
`strict`, `keys_file`, enforcement flags, optional freshness flags per D35) and versioned
`config/trust-keys.toml` (`schema = 1`, `[[keys]]`, `[[revoked]]`, D33), preserving old configs.

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (working tree uncommitted)
- Date: 2026-12-24
- Session note created by: Session 002 implementation (opencode)

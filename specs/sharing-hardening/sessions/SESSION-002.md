# SESSION-002 — Fuzz harnesses and parser hardening

## Handoff for next session

- Start Session 003: build the pinned external-client interop matrix (qBittorrent + Transmission,
  digest-pinned, 8 cells per client / 16 total).
- Use `fuzz/` as the reference for a separate bounded harness crate/job; fuzz work is done.
- Reuse the existing Docker-NAT and metadata fixtures for the NAT and metadata spot checks.
- Keep the heavy interop matrix out of the fast unit job and timeout-guard every shard.
- Do not start Session 004 in the same session; do not commit unless asked.

## Objective

Execute plan Session 002: add cargo-fuzz targets for every untrusted parser, add deterministic seed
corpora, run bounded local fuzz jobs, triage findings, wire bounded PR and nightly CI jobs, and record
evidence. No interop, soak or crash harnesses.

## Plan tasks attempted

- [x] Add fuzz targets for the v1 wire, bencode/`ut_metadata`, UPnP XML/SOAP, NAT-PMP/PCP and path
      normalization.
- [x] Add deterministic seed corpora and bounded run configuration (D15).
- [x] Run the bounded fuzz jobs in PR CI as parallel, timeout-guarded jobs (~5 min per shard, D23),
      plus a longer nightly run (D15, D22).
- [x] Triage crashes/hangs: fixed both findings with regression tests.
- [x] Ensure fixes do not change protocol/archive semantics.
- [x] Tests/evidence: clean bounded runs, retained repros and regression tests for the fixes.
- [x] Record the session note and update `progress.md` and the plan.

## Changes

- `src/lib.rs` — new library target re-declaring the exact `src/main.rs` module list so cargo-fuzz can
  link the parsers; root `#![allow(dead_code)]` for unwired code. `src/main.rs` is unchanged.
- `src/discovery/bencode.rs` — additive bencode pre-validator that rejects numeric tokens that overflow
  the dependency parser; skips bytes inside strings so valid metadata is unaffected.
- `src/discovery/mod.rs` — declares the new `bencode` helper module.
- `src/discovery/pex.rs` — guard before bencode decode, defensive `catch_unwind`, and a regression test
  for overlong numeric tokens.
- `src/sharing/metadata/codec.rs` — guard before header decode, defensive `catch_unwind`, and a
  regression test.
- `src/sharing/metadata/provisional.rs` — guard before info-dict decode, defensive `catch_unwind`, and a
  regression test.
- `src/sharing/reachability/upnp.rs` — `pub` visibility only for `parse_ssdp_location`,
  `parse_http_response`, `parse_http_url`, `tag_text`, `find_service` and `HttpUrl` fields.
- `src/sharing/reachability/natpmp.rs` — `pub` visibility only for `parse_map_response` and
  `parse_external_response`.
- `src/sharing/reachability/pcp.rs` — `pub` visibility only for `parse_map_response` and
  `parse_delete_response`.
- `fuzz/Cargo.toml` — `arcad-fuzz` cargo-fuzz crate with five explicit targets and an empty
  `[workspace]`.
- `fuzz/.gitignore` — ignores the generated `target`, `artifacts` and `coverage` directories while
  keeping the seed corpus tracked.
- `fuzz/fuzz_targets/wire.rs` — handshake, frame and PEX/extension entry points.
- `fuzz/fuzz_targets/metadata.rs` — `ut_metadata` decode, assembler, info dict and path normalization.
- `fuzz/fuzz_targets/upnp.rs` — SSDP, HTTP response, gateway URL and device-XML/SOAP helpers.
- `fuzz/fuzz_targets/natpmp_pcp.rs` — NAT-PMP map/external and PCP map/delete parsers.
- `fuzz/fuzz_targets/path.rs` — path normalization over lossy UTF-8.
- `fuzz/corpus/{wire,metadata,upnp,natpmp_pcp,path}/` — 5–6 small seed files per target derived from
  valid encodings (documentation-range addresses only).
- `.github/workflows/ci.yml` — separate parallel `fuzz` job, 8-minute timeout, five-target matrix,
  nightly toolchain, rust-cache, `cargo install cargo-fuzz --locked`, bounded 300-second run per shard.
- `.github/workflows/fuzz-nightly.yml` — scheduled/manual nightly fuzz, 45-minute timeout, 1800-second
  run per target.
- `specs/sharing-hardening/sessions/SESSION-002.md` — this note.
- `specs/sharing-hardening/progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` — status, ticks and next
  prompt.
- `specs/sharing-hardening/README.md` — status line and next-prompt bullet corrected because the package
  index was factually stale after Session 002.

## Verification

- `cargo fmt --all -- --check` → pass.
- `cargo fmt --manifest-path fuzz/Cargo.toml -- --check` → pass.
- `cargo clippy --all-targets -- -D warnings` → pass (only Cargo's pre-existing redundant-homepage
  manifest warning).
- `cargo test --all-targets` → `471 passed; 0 failed` for `src/lib.rs` and `471 passed; 0 failed` for
  `src/main.rs`.
- `cargo +nightly fuzz build` → pass for all five targets.
- Reproduced the two original crash inputs with `cargo +nightly fuzz run <target> <artifact>`; after the
  fix both execute without a crash.
- `cargo +nightly fuzz run wire -- -max_total_time=30 -timeout=10 -rss_limit_mb=2048` → `Done 1580215
  runs in 31 second(s)`, no crash.
- `cargo +nightly fuzz run metadata -- -max_total_time=30 -timeout=10 -rss_limit_mb=2048` → `Done
  1820000 runs in 31 second(s)`, no crash.
- `cargo +nightly fuzz run upnp -- -max_total_time=30 -timeout=10 -rss_limit_mb=2048` → `Done 1100737
  runs in 31 second(s)`, no crash.
- `cargo +nightly fuzz run natpmp_pcp -- -max_total_time=30 -timeout=10 -rss_limit_mb=2048` → `Done
  8841783 runs in 31 second(s)`, no crash, RSS about 477 MiB.
- `cargo +nightly fuzz run path -- -max_total_time=30 -timeout=10 -rss_limit_mb=2048` → `Done 2826847
  runs in 31 second(s)`, no crash.
- Earlier 2000-run bounded runs for all five targets also completed without a crash.

## Decisions and deviations

- Findings: both crashes were the same `atoi` multiply-overflow panic in `librqbit-bencode` 9.1.0 when
  an integer or string-length token has too many digits. The crate is already the latest published
  version, so the fix stays additive at our boundary.
- Fix: `guard_bencode` validates the first bencode value without panicking, enforces an `i64` range for
  integers and checked `usize` parsing for string lengths, and skips string contents so valid piece
  data and hashes are not rejected. It is wired into the three untrusted bencode decode paths.
- `catch_unwind` is retained as defense-in-depth in normal builds. It cannot catch in the fuzz binary
  because libFuzzer installs an aborting panic hook; the structural guard is the primary fix.
- The helper lives in `src/discovery/bencode.rs` and is declared from `src/discovery/mod.rs`, avoiding a
  new top-level module and keeping `src/main.rs` unchanged.
- Fuzz-generated corpus additions were pruned back to the committed seed set after the runs; the crash
  repros remain under `fuzz/artifacts/` as evidence.
- No protocol, archive, manifest or public-plane semantics were changed.

## Blockers / failures

- Two fuzz findings were found and fixed. No open blocker.
- `cargo-fuzz` writes into `fuzz/target/`; it stays a build artifact and is not part of the source
  change set.

## Open questions

- Session 003 needs the concrete qBittorrent and Transmission image digests and the harness packaging
  (container layout and artifact location). No question affects Session 002.

## Compatibility check

- Protocol, archive or manifest/public-plane semantics changed: no
- A new protocol feature or packaging work was added: no
- A heavy or flaky test was added to the fast PR CI loop: no (separate parallel fuzz job)
- A fuzz target lacks a bounded run or retained repro: no
- An interop cell was claimed without a recorded client version and artifact: no
- Addresses, metadata, file contents or secrets leaked into logs/metrics/artifacts: no (documentation
  ranges only in seeds and tests)
- A finding was left untriaged: no (both fixed with regression tests)
- A fix changed protocol/archive behaviour instead of being additive: no

## Next task

Start Session 003 — Interop harness and matrix.

## Session metadata

- Branch: `feat/sharing-hardening`
- Commit: none
- Date: 2026-12-17
- Session note created by: orchestration pass
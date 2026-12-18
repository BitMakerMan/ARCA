# Progress

**Status:** Session 005 done (2026-12-18) — six-point crash/restart matrix 6/6 pass; Session 006 next
**Branch:** `feat/sharing-hardening`
**Created:** 2026-12-16

## Status table

| Session | Scope | Status | Notes |
|---|---|---|---|
| 000 | Spec scaffolding | Done | Created this package; docs only, no code changed |
| 000b | Decision pass Q1–Q8 | Done | All eight resolved; recorded as D15–D22 |
| 001 | Hardening contract and scope | Done | Clearance decisions recorded as D15–D28; Session 002 is next |
| 002 | Fuzz harnesses and parser hardening | Done | Five cargo-fuzz targets; two `atoi` overflow findings fixed with a bencode guard |
| 003 | Interop harness and matrix | Done | Digest-pinned qBittorrent + Transmission harness; all 16 required cells pass |
| 004 | Soak/scale and resource verification | Done | Full 30-min run: 128 connections/16 sessions, RSS 57.8 MiB, FDs 153, CPU 5.4%, bounded growth |
| 005 | Crash/restart and persistence recovery | Done | Six kill points 6/6 pass; multi-piece download and shutdown-cleanup defects fixed; crash workflow added |
| 006 | Observability, release readiness and acceptance | Not started | Metrics/admin, docs, gates, final evidence |

## Baseline observations

- The full sharing stack is delivered: discovery, metainfo, transport/runtime, metadata exchange and
  NAT traversal, as a stacked set of PRs.
- Verification today: unit/inline tests, loopback fixtures, qBittorrent transport and metadata
  interop, and a Docker-NAT + qBittorrent reachability gate.
- Before Session 002, no fuzz targets existed for the v1 wire, bencode, `ut_metadata`, UPnP XML/SOAP,
  NAT-PMP/PCP or path normalization; Session 002 now covers all five parser groups.
- External interop is proven for one client and a narrow path; there is no pinned matrix.
- A bounded soak/scale harness now exists (`tools/soak/`) with a recorded full 30-minute run at the
  D18 target; the ceilings held and growth stayed bounded.
- No crash/restart harness proves mapping cleanup, bitmap/partial recovery or lock-last invariants.
- Metrics are library-only; there is no operator export or admin dashboard wiring for hardening.
- Normal CI runs `fmt`, `clippy -D warnings` and `cargo test` on Linux and Windows.

## Session log

- **Session 000 — Spec scaffolding (2026-12-16).** Created the standalone package
  `specs/sharing-hardening/` with README, context, target architecture, plan, progress, risks,
  next-session prompt and session-note scaffolding. Scope: fuzzing untrusted parsers, pinned
  interop matrix, soak/scale and resource ceilings, crash/restart recovery, security review,
  observability and release gates. No production code, tests or configuration changed.
- **Session 000b — Decision pass Q1–Q8 (2026-12-16).** Resolved: cargo-fuzz bounded PR + nightly
  (D15), qBittorrent + Transmission (D16), core transport/encryption cells plus feature spot checks
  (D17), aggressive soak ~128 peers/16 sessions/30 min (D18), six canonical crash points (D19),
  admin-plane OpenMetrics + JSON (D20), hard gates with accepted risks (D21), and all layers in PR CI
  with a longer nightly fuzz run (D22). Updated README, context, target architecture, plan, progress,
  risks, next-session prompt and Session 001 note. Docs only.
- **Session 001 — Clearance pass (2026-12-16).** Resolved the operational residuals: parallel PR jobs
  with strict timeouts (D23), digest-pinned client images (D24), 16 required interop cells (D25),
  aggressive soak with JSON/timeseries artifacts (D26), accepted risks inline in the PR description
  (D27), and a 12-signal/100-series metrics cap (D28). Session 001 is cleared; Session 002 is next.
  No production code changed.
- **Session 002 — Fuzz harnesses and parser hardening (2026-12-17).** Added the library target, five
  cargo-fuzz targets (wire, metadata, UPnP, NAT-PMP/PCP, path), deterministic seed corpora, a bounded PR
  fuzz job and a nightly fuzz workflow. Two `atoi` overflow crashes in `librqbit-bencode` were
  reproduced and fixed with an additive bencode guard plus regression tests; bounded 30-second runs for
  all five targets are clean. See `sessions/SESSION-002.md`.
- **Session 003 — Interop harness and matrix (2026-12-18).** Added `interop/matrix.toml` pinning
  qBittorrent (`v5.3.1`), Transmission (`4.1.5`) and the Arca NAT base image by digest, plus
  `interop/run_matrix.py` and a tracker fixture. The driver runs all 16 required cells with per-cell
  timeouts, Web API/RPC adapters, bounded sanitized evidence and a JSON report. The recorded run
  `interop/results/matrix-20261218T003151Z.json` is 16/16 pass. Added the separate scheduled/manual
  `interop.yml` workflow (30-minute timeout); the fast unit job is unchanged. See
  `sessions/SESSION-003.md`.
- **Session 004 — Soak/scale and resource verification (2026-12-18).** Added `tools/soak/` (fixture
  generator, synthetic plain-TCP peer driver, bounded `/proc` soak driver) and a separate
  timeout-guarded `soak.yml` workflow with a PR smoke job and a scheduled/manual full job. The full D18
  run (`--duration 1800 --peers 128 --sessions 16`, 2026-12-18T00:46:49Z to 01:17:21Z) passed: 16/16
  sessions, 128 established connections, peak RSS 57.78 MiB, 153 FDs, 5.4% CPU, upload ~1.05 MB/s,
  188 KiB RSS growth, 0 FD growth. Artifacts under `tools/soak/results/`. One accepted risk records
  that the foreground CLI does not export target-side request-queue depth. See
  `sessions/SESSION-004.md`.
- **Session 005 — Crash/restart and persistence recovery (2026-12-18).** Added `tools/crash/` (fixture
  generator, bounded kill-point driver) and the separate scheduled/manual `crash.yml` workflow. The six
  D19 kill points ran against the real `arcad` and are 6/6 pass: before mapping, after mapping,
  mid-download, after pieces, during lock write and during shutdown. The run
  `tools/crash/results/crash-20261218T034951Z.json` (2026-12-18T03:49:51Z to 03:51:15Z) verified mapping
  cleanup, lock-last, bitmap resume, file and piece-root verification, path safety and a healthy
  restart. Two recovery defects were fixed without protocol/archive changes: stale scheduler/peer
  requests after piece verification (multi-piece downloads failed after the first piece), and foreground
  shutdown that did not wait for reachability cleanup (SIGTERM/`share stop` could leave a mapping). The
  fixes have regression tests and the crash workflow is timeout-guarded at 15 minutes. See
  `sessions/SESSION-005.md`.

## Questions and resolutions

| ID | Question | Recorded in | Status |
|---|---|---|---|
| Q1 | Fuzzing engine, targets and cadence | D15, `target-architecture.md` §2 | Resolved — cargo-fuzz, bounded PR + nightly |
| Q2 | Interop clients and versions | D16, `target-architecture.md` §3 | Resolved — qBittorrent + Transmission |
| Q3 | Interop matrix axes | D17, `target-architecture.md` §3 | Resolved — core cells + feature spot checks |
| Q4 | Soak/scale targets and ceilings | D18, `plan.md` S004 | Resolved — ~128 peers, 16 sessions, 30 min |
| Q5 | Crash/restart kill points | D19, `plan.md` S005 | Resolved — six canonical points |
| Q6 | Observability format | D20, `target-architecture.md` §6 | Resolved — admin OpenMetrics + JSON |
| Q7 | Release gate criteria | D21, `target-architecture.md` §8 | Resolved — hard gates + accepted risks |
| Q8 | Execution environment and retention | D22, `plan.md` S001/S006 | Resolved — all layers in PR CI, parallel/bounded; fuzz nightly |

### Session 001 clearance details

| ID | Detail | Decision |
|---|---|---|
| D23 | PR job layout | Parallel jobs with strict timeouts; fuzz ~5 min/shard, interop ~10, soak ~12, crash ~10; target wall ~20 min |
| D24 | Client pinning | Images pinned by digest in a versioned manifest |
| D25 | Required interop cells | 8 per client, 16 total (transfer tcp/utp × 3 modes + metadata/NAT on tcp+prefer) |
| D26 | Soak artifact | JSON summary + timeseries; RSS ≤ 1 GiB, FDs ≤ 4096, no unbounded growth |
| D27 | Accepted risks | Inline in the PR description with owner/rationale/evidence/expiry (≤90 days) |
| D28 | Metrics | Fixed 12 signals, bounded enum labels, ~100-series cap |

## Blockers

- None. Session 005 completed on `feat/sharing-hardening`; the six-point crash matrix is 6/6 pass and
  all Rust gates are green.
- D22/D23 keep PR CI heavier; fuzz, interop and the soak smoke/full jobs run as separate bounded,
  timeout-guarded jobs (R10/R14).
- Session 004 accepted risk `soak/request-queue-depth` (owner: release engineering, expiry
  2026-03-18): the foreground CLI does not export live per-session request-queue depth; request pressure
  is bounded at the synthetic peer and the runtime stayed bounded. See `sessions/SESSION-004.md`.
- No accepted risks are open from Sessions 002, 003 or 005. The exploratory qBittorrent client-forced
  encryption stall is recorded in `sessions/SESSION-003.md` as outside the 16 required cells, not as an
  accepted risk for a required cell. Session 005 has no blocked or flaky kill point; the Session 004
  request-queue-depth accepted risk remains the only open hardening risk.

## Verification log

- Sessions 000/000b/001 were docs-only; no build, test or lint command was run for those.
- Session 002 (2026-12-17):
  - `cargo fmt --all -- --check` and `cargo fmt --manifest-path fuzz/Cargo.toml -- --check` → pass.
  - `cargo clippy --all-targets -- -D warnings` → pass.
  - `cargo test --all-targets` → 471 passed (lib) and 471 passed (bin).
  - `cargo +nightly fuzz build` → pass.
  - Bounded 30-second runs: wire 1,580,215; metadata 1,820,000; upnp 1,100,737; natpmp_pcp 8,841,783;
    path 2,826,847 runs. No crashes.
  - Two pre-fix crashes (`atoi` overflow in `librqbit-bencode`) were reproduced, fixed by the bencode
    guard, and covered by regression tests. Retained repros are under `fuzz/artifacts/`.
- Session 003 (2026-12-18):
  - `cargo build` → pass (pre-existing `package.homepage` manifest warning only).
  - `cargo fmt --all` and `cargo fmt --all -- --check` → pass.
  - `cargo clippy --all-targets -- -D warnings` → pass.
  - `cargo test --all-targets` → `471 passed; 0 failed`.
  - `python3 -m py_compile` for the four interop Python files, `bash -n` for both interop shell
    scripts → pass.
  - `python3 interop/run_matrix.py` → `pass 16, fail 0, blocked 0`; report
    `interop/results/matrix-20261218T003151Z.json` (2026-12-18T00:31:51Z to 00:34:07Z).
  - Images/versions: qBittorrent `v5.3.1` (digest `sha256:e1f616...d8bf`), Transmission
    `4.1.5 (004527f8d1)` (digest `sha256:1e4550...6a2a`), Arca `arcad 0.2.5`, Docker `29.10.1`.
- Session 004 (2026-12-18):
  - `cargo build` → pass (pre-existing `package.homepage` manifest warning only).
  - `cargo fmt --all` and `cargo fmt --all -- --check` → pass.
  - `cargo clippy --all-targets -- -D warnings` → pass.
  - `cargo test --all-targets` → `471 passed; 0 failed` (library) and `471 passed; 0 failed` (binary).
  - `python3 -m py_compile tools/soak/gen_soak_fixture.py tools/soak/peer_driver.py
    tools/soak/run_soak.py` → pass; `.github/workflows/soak.yml` parsed with PyYAML → pass.
  - Smoke: `python3 tools/soak/run_soak.py --duration 60 --peers 16 --sessions 4 ...` → pass; peak RSS
    32.2 MiB, FDs 29, CPU 1.4%, 4/4 sessions, 16 connections.
  - Full shape smoke: `--duration 90 --peers 128 --sessions 16` → pass; peak RSS 56.0 MiB, FDs 153,
    CPU 5.0%, 16/16 sessions, 128 connections.
  - Full D18 soak: `python3 tools/soak/run_soak.py --duration 1800 --peers 128 --sessions 16 --out
    tools/soak/results` → pass (2026-12-18T00:46:49Z to 01:17:21Z); 16/16 sessions, 128 established
    connections, peak RSS 57.78 MiB, 153 FDs, 5.4% CPU, upload 1,050,328.5 B/s, disk 2,000,731 bytes,
    RSS growth 188,416 bytes over the run, FD growth 0. Report
    `tools/soak/results/soak-20261218T004649Z.json`.
  - Final-code full-shape smoke: `--duration 75 --peers 128 --sessions 16 --out /tmp/soak-final-smoke`
    → pass; peak RSS 52.5 MiB, FDs 153, CPU 5.4%, 16/16 sessions, 128 connections.
- Session 005 (2026-12-18):
  - `cargo build` → pass (pre-existing `package.homepage` manifest warning only).
  - `cargo fmt --all` and `cargo fmt --all -- --check` → pass.
  - `cargo clippy --all-targets -- -D warnings` → pass.
  - `cargo test --all-targets` → `473 passed; 0 failed` (library) and `473 passed; 0 failed` (binary).
  - `python3 -m py_compile tools/crash/gen_crash_fixture.py tools/crash/run_crash.py
    interop/natpmp_gateway.py` → pass; `.github/workflows/crash.yml` parsed with PyYAML → pass.
  - Crash matrix: `python3 tools/crash/run_crash.py --out tools/crash/results` → `6 pass, 0 fail,
    0 blocked`; report `tools/crash/results/crash-20261218T034951Z.json` (2026-12-18T03:49:51Z to
    03:51:15Z), `arcad 0.2.5`. Durations: before-mapping 4.37 s, after-mapping 3.42 s,
    mid-download 5.12 s, after-pieces 20.87 s, during-lock-write 46.35 s, during-shutdown 3.68 s.
  - New regression tests: `clear_piece_releases_its_tracked_requests`,
    `late_blocks_for_a_verified_piece_are_unsolicited`; the reachability stop test now uses
    `stop_and_wait` and verifies the mapping delete.
- Future sessions must record exact commands and outcomes in `sessions/SESSION-NNN.md` and in the
  session log above.

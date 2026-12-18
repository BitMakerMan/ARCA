# Next session prompt

You are continuing the **Sharing hardening, interoperability and release readiness** work in the
repository `ARCA`.

## Repo and branch context

- Repository root: `ARCA` (Rust; `arcad` binary plus the library target; axum server, embedded UI,
  native download engine, job queue). Build with `cargo build`, test with `cargo test` after
  `source ~/.cargo/env`.
- Current branch: `feat/sharing-hardening`. Do not commit unless asked.
- Discovery, metainfo, transport/runtime, metadata exchange and NAT traversal are delivered. Session 002
  added the fuzz targets and parser hardening. Session 003 added the pinned interop matrix. Session 004
  added the bounded soak/scale harness and recorded a full 30-minute run within every ceiling.

## Status

Session 004 is **done** (2026-12-18): `tools/soak/run_soak.py` ran the D18 target for 30 minutes
(16 sessions, 128 peer connections) and recorded `pass`: peak RSS 57.78 MiB, 153 FDs, 5.4% CPU, upload
~1.05 MB/s, 188 KiB RSS growth and zero FD growth. The report is
`tools/soak/results/soak-20261218T004649Z.json`; the timeseries, config snapshot and log are alongside
it. One accepted risk records that the foreground CLI does not export target-side request-queue depth.
Sessions 005–006 are not started. `progress.md` has the status table and verification log.

## Read first

1. `specs/sharing-hardening/progress.md`.
2. `specs/sharing-hardening/README.md` (D1–D28, resolved Q1–Q14, non-goals), especially D19 and D21/D27.
3. `specs/sharing-hardening/sessions/SESSION-004.md` (soak harness architecture, evidence, accepted risk).
4. `specs/sharing-hardening/sessions/SESSION-003.md` and `SESSION-002.md` (bounded-harness and CI
   patterns).
5. `specs/sharing-hardening/context.md` (stack, vocabulary, pipeline, boundaries, environments).
6. `specs/sharing-hardening/target-architecture.md` §5/§7/§8 (crash/restart, CI, gates).
7. `specs/sharing-hardening/plan.md` Session 005.
8. `specs/sharing-hardening/risks.md` (R4, R5, R10, R12, R13).
9. In the tree: `src/sharing/{runtime,session,piece,reachability,state,manager}.rs`, the `share` CLI and
   config in `src/main.rs`/`src/config.rs`, `docs/SHARING.md`, the soak harness under `tools/soak/`,
   and the interop harness under `interop/`.

## Task

Execute **Session 005 — Crash/restart and persistence recovery**. Prove recovery at every canonical
kill point without orphaned mappings, locks or partial state. Do not start Session 006.

D19 kill points: **before mapping, after mapping, mid-download, after pieces, during lock write and
during shutdown**.

Concrete steps:

1. Build a bounded crash/restart harness (prefer Python under `tools/crash/`) that launches the real
   `arcad` binary, drives real sessions, kills at each of the six canonical points, restarts, and
   records one machine-readable row per kill point plus sanitized artifacts.
2. Assert after every kill/restart: no permanent port mapping remains, no valid lock exists before
   completion, partial markers/bitmaps allow a safe resume, and no temp/quarantined file escapes its
   target (path safety).
3. Also cover mapping cleanup, session resume from the bitmap, partial markers, quarantine behaviour
   and the lock-last invariant. Reuse the existing loopback, fixture, NAT-gateway and interop fixtures
   where they fit; do not build a new protocol implementation.
4. Fix any recovery defect minimally with a regression test. Do not change protocol/archive semantics.
5. Emit bounded, sanitized evidence: kill point, command, timings, pre/post state (mapping present,
   lock present, bitmap/partial state, files in target), outcome and restart result. No addresses,
   content or secrets.
6. Keep the fast unit job offline. Add a separate timeout-guarded crash workflow (scheduled/manual,
   optional bounded PR trigger) and note the D23 budget (~10 minutes) honestly.
7. Keep a hard overall timeout; every phase must fail closed rather than hang.
8. No code comments. Keep `#![allow(dead_code)]` where unwired.
9. CI gates: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test --all-targets`, plus the crash job. Do NOT commit.
10. Update `specs/sharing-hardening/sessions/SESSION-005.md` (from TEMPLATE), `progress.md`,
    `plan.md` Session 005 ticks, and `NEXT-SESSION-PROMPT.md` for Session 006. Do not touch other spec
    files unless a fact forces a correction; record any deviation.

## File plan

- A bounded crash driver plus fixtures/manifest under `tools/crash/`.
- A separate timeout-guarded crash workflow; the fast unit, fuzz, interop and soak jobs stay unchanged.
- No new runtime dependency unless the harness genuinely needs it; keep harness-only dependencies out
  of the main crate where possible.

## Reference harness pattern

`tools/soak/run_soak.py` and `interop/run_matrix.py` are the current models: one driver, a versioned
configuration, per-stage bounded timeouts, a machine-readable report, sanitized/pruned evidence, a
distinct blocked status when the environment is unavailable, and a separate scheduled/manual workflow.
Reuse that structure rather than adding an unbounded test to the unit suite.

## Explicit instruction

- Do not implement fuzz, interop or soak harnesses in Session 005.
- Do not start Session 006 in the same session.
- Do not add a new protocol feature, packaging or UI.
- Do not change the manifest schema or public-plane routes.
- Do not put an unbounded or flaky crash test in the fast unit job.
- Do not claim a kill point recovered without the recorded pre/post state and artifact.
- Do not commit unless the user asks.

## Working rules

- Read `sessions/README.md` before writing the session note; use `sessions/TEMPLATE.md`.
- Write facts and evidence; do not claim a run or invariant held without running it.
- Update `progress.md` (status table, session log, blockers, verification log) and tick `plan.md`
  before finishing.
- Refresh this prompt for the next session if the plan changes.
- No people names; use neutral roles.
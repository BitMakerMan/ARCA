# Next session prompt

You are continuing the **Sharing hardening, interoperability and release readiness** work in the
repository `ARCA`.

## Repo and branch context

- Repository root: `ARCA` (Rust; `arcad` binary plus the library target; axum server, embedded UI,
  native download engine, job queue). Build with `cargo build`, test with `cargo test` after
  `source ~/.cargo/env`.
- Current branch: `feat/sharing-hardening`. Do not commit unless asked.
- Discovery, metainfo, transport/runtime, metadata exchange and NAT traversal are delivered. Session 002
  added the fuzz targets and parser hardening. Session 003 added the pinned interop matrix and found it
  green.

## Status

Session 003 is **done** (2026-12-18): the digest-pinned qBittorrent/Transmission matrix runs all 16
required cells and records `pass 16, fail 0, blocked 0` in
`interop/results/matrix-20261218T003151Z.json`. Sessions 004–006 are not started. `progress.md` has the
status table and verification log.

## Read first

1. `specs/sharing-hardening/progress.md`.
2. `specs/sharing-hardening/README.md` (D1–D28, resolved Q1–Q14, non-goals), especially D18 and D26.
3. `specs/sharing-hardening/sessions/SESSION-003.md` (interop harness, evidence and findings).
4. `specs/sharing-hardening/sessions/SESSION-002.md` (bounded-harness and CI pattern).
5. `specs/sharing-hardening/context.md` (stack, vocabulary, pipeline, boundaries, environments).
6. `specs/sharing-hardening/target-architecture.md` §4/§7/§8 (soak layers, CI, gates).
7. `specs/sharing-hardening/plan.md` Session 004.
8. `specs/sharing-hardening/risks.md` (R3, R10, R12, R14).
9. In the tree: `src/sharing/runtime/`, `src/sharing/session/`, `src/sharing/manager.rs`, the sharing
   CLI/config, `docs/SHARING.md`, and the Session 003 harness under `interop/`.

## Task

Execute **Session 004 — Soak/scale and resource verification**. Prove the runtime stays bounded under
many peers/seeds/sessions and rate/quota pressure, with a reproducible artifact. Do not start Session
005.

Concrete steps:

1. Build a bounded soak/scale harness for the D18/D26 targets: ~128 peers, 16 simultaneous seeding
   sessions, 30 minutes, under rate/quota pressure.
2. Assert the ceilings: RSS ≤ 1 GiB, file descriptors ≤ 4096, bounded CPU, no unbounded
   connection/request/queue growth, and mapping count within policy.
3. Cover many simultaneous seeds, the shared accept path and rate/quota pressure; fail on leaks,
   unbounded growth or hangs.
4. Emit the D26 artifact: a JSON summary plus a timeseries snapshot and the exact run configuration.
5. Tune only where a ceiling is exceeded; do not change protocol/archive semantics.
6. Keep the fast unit job offline. Run the soak layer as a separate bounded, timeout-guarded job
   (scheduled/manual is acceptable; follow D22/D23 and keep the PR wall target).
7. Keep artifacts bounded, sanitized and free of secrets, content or real peer addresses.
8. No code comments. Keep `#![allow(dead_code)]` where unwired.
9. CI gates: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test --all-targets`, plus the soak job. Do NOT commit.
10. Update `specs/sharing-hardening/sessions/SESSION-004.md` (from TEMPLATE), `progress.md`,
    `plan.md` Session 004 ticks, and `NEXT-SESSION-PROMPT.md` for Session 005. Do not touch other spec
    files unless a fact forces a correction; record any deviation.

## File plan

- A bounded soak harness (scripts/fixtures) with a versioned run configuration and JSON/timeseries
  artifact.
- A separate timeout-guarded soak job; the fast unit job and the interop job stay unchanged.
- No new runtime dependency unless the harness genuinely needs it; keep harness-only dependencies out
  of the main crate where possible.

## Reference harness pattern

`interop/run_matrix.py` is the current model: one driver, a versioned manifest, per-cell bounded
timeouts, a machine-readable report, sanitized/pruned evidence, a distinct blocked status when the
environment is unavailable, and a separate scheduled/manual workflow. Reuse that structure for the
soak driver instead of adding an unbounded test to the unit suite.

## Explicit instruction

- Do not implement fuzz, interop or crash/restart harnesses in Session 004.
- Do not start Session 005 in the same session.
- Do not add a new protocol feature, packaging or UI.
- Do not change the manifest schema or public-plane routes.
- Do not put an unbounded or flaky soak in the fast unit job.
- Do not claim a ceiling was held without the recorded configuration and artifact.
- Do not commit unless the user asks.

## Working rules

- Read `sessions/README.md` before writing the session note; use `sessions/TEMPLATE.md`.
- Write facts and evidence; do not claim a run or ceiling passed without running it.
- Update `progress.md` (status table, session log, blockers, verification log) and tick `plan.md`
  before finishing.
- Refresh this prompt for the next session if the plan changes.
- No people names; use neutral roles.
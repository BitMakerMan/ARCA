# Next session prompt

You are continuing the **Sharing hardening, interoperability and release readiness** work in the
repository `ARCA`.

## Repo and branch context

- Repository root: `ARCA` (Rust; `arcad` binary plus the new library target; axum server, embedded UI,
  native download engine, job queue). Build with `cargo build`, test with `cargo test` after
  `source ~/.cargo/env`.
- Current branch: `feat/sharing-hardening`. Do not commit unless asked.
- Discovery, metainfo, transport/runtime, metadata exchange and NAT traversal are delivered. Session 002
  added the cargo-fuzz targets and parser hardening.

## Status

Session 002 is **done** (2026-12-17): five fuzz targets, seed corpora, bounded PR/nightly CI jobs, and
two fixed bencode `atoi` overflow findings with regression tests. Sessions 003–006 are not started.
`progress.md` has the status table.

## Read first

1. `specs/sharing-hardening/progress.md`.
2. `specs/sharing-hardening/README.md` (D1–D28, resolved Q1–Q14, non-goals).
3. `specs/sharing-hardening/sessions/SESSION-002.md` (fuzz findings, fix and evidence).
4. `specs/sharing-hardening/sessions/SESSION-001.md` (clearance decisions and handoff).
5. `specs/sharing-hardening/context.md` (stack, vocabulary, pipeline, boundaries, environments).
6. `specs/sharing-hardening/target-architecture.md` §3/§7/§8 (interop matrix, CI, gates).
7. `specs/sharing-hardening/plan.md` Session 003.
8. `specs/sharing-hardening/risks.md`.
9. In the tree: the existing Docker-NAT and metadata fixtures, `src/sharing/transport/`,
   `src/sharing/runtime/`, `src/sharing/metadata/` and the delivered sharing CLI/config.

## Task

Execute **Session 003 — Interop harness and matrix**. Make the pinned external-client matrix
reproducible and fix compatibility findings. Do not start Session 004.

Concrete steps:

1. Build a containerized/scripted interop harness for the pinned clients and axes (D16/D17/D24):
   qBittorrent and Transmission images pinned by digest in a versioned manifest.
2. Required cells per client: transfer over `tcp` and `utp` with `disable`/`prefer`/`require`, plus
   metadata and NAT/reachability spot checks on `tcp+prefer` — **8 per client, 16 total** (D25).
3. Record client version/digest, Arca version, transport/encryption and outcome for every cell.
4. Fix required-cell failures minimally; record accepted risks for optional cells only, inline with
   owner/rationale/evidence/expiry (D27).
5. Keep the fast unit job offline; run the heavy matrix as a separate bounded, timeout-guarded job
   (scheduled/manual per the plan), preserving D22/D23.
6. Keep artifacts bounded, sanitized and free of secrets, content or real peer addresses.
7. No code comments. Keep `#![allow(dead_code)]` where unwired.
8. CI gates: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test --all-targets`, plus the interop job. Do NOT commit.
9. Update `specs/sharing-hardening/sessions/SESSION-003.md` (from TEMPLATE), `progress.md`,
   `plan.md` Session 003 ticks, and `NEXT-SESSION-PROMPT.md` for Session 004. Do not touch other spec
   files.

## File plan

- A bounded interop harness (scripts/containers/fixtures) with a versioned manifest pinning
  qBittorrent and Transmission images by digest.
- A matrix report and sanitized artifacts with one row per required/optional cell.
- `.github/workflows/` — a separate timeout-guarded interop job; the fast unit job stays unchanged.
- No new runtime dependency unless the harness genuinely needs it; keep harness-only dependencies out
  of the main crate where possible.

## Explicit instruction

- Do not implement fuzz, soak or crash/restart harnesses in Session 003; fuzz is complete.
- Do not start Session 004 in the same session.
- Do not add a new protocol feature, packaging or UI.
- Do not change the manifest schema or public-plane routes.
- Do not put an unbounded or flaky matrix in the fast unit job.
- Do not claim a cell passed without a recorded client version/digest and artifact.
- Do not commit unless the user asks.

## Working rules

- Read `sessions/README.md` before writing the session note; use `sessions/TEMPLATE.md`.
- Write facts and evidence; do not claim a cell or test passed without running it.
- Update `progress.md` (status table, session log, blockers, verification log) and tick `plan.md`
  before finishing.
- Refresh this prompt for the next session if the plan changes.
- No people names; use neutral roles.
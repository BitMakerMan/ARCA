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
  added the bounded soak/scale harness and recorded a full 30-minute run within every ceiling. Session
  005 added the six-point crash/restart matrix and fixed two recovery defects.

## Status

Session 005 is **done** (2026-12-18): `tools/crash/run_crash.py` ran all six D19 kill points against the
real `arcad` and recorded `6 pass, 0 fail, 0 blocked` in
`tools/crash/results/crash-20261218T030941Z.json` (2026-12-18T03:09:41Z to 03:11:07Z, `arcad 0.2.5`).
Each point verified mapping cleanup, lock-last, bitmap resume, file and piece-root verification, path
safety, and a healthy restart. Two additive fixes were made: stale scheduler/peer requests after piece
verification (multi-piece downloads failed after the first piece), and foreground shutdown not waiting
for reachability cleanup. The reachability stop test now uses `stop_and_wait`; two scheduler/session
regression tests were added. `.github/workflows/crash.yml` is a separate 15-minute scheduled/manual
workflow. Session 006 is next. `progress.md` has the status table and verification log.

## Read first

1. `specs/sharing-hardening/progress.md`.
2. `specs/sharing-hardening/README.md` (D1–D28, resolved Q1–Q14, non-goals), especially D20, D21, D22,
   D27 and D28.
3. `specs/sharing-hardening/sessions/SESSION-005.md` (crash harness, per-point evidence, fixes).
4. `specs/sharing-hardening/sessions/SESSION-004.md` and `SESSION-003.md` (bounded-harness, artifact and
   CI patterns).
5. `specs/sharing-hardening/context.md` (stack, vocabulary, pipeline, boundaries, environments).
6. `specs/sharing-hardening/target-architecture.md` §6/§7/§8 (observability, CI, release gates).
7. `specs/sharing-hardening/plan.md` Session 006.
8. `specs/sharing-hardening/risks.md` (R6, R7, R8, R9, R10, R13, R14).
9. In the tree: `src/control.rs`, `src/server.rs`, `src/admin.rs`, `src/main.rs`, the sharing status
   structures in `src/sharing/manager.rs`, `src/sharing/runtime/stats.rs`,
   `src/sharing/reachability/*`, `docs/SHARING.md`, `CHANGELOG.md`, `README.md`, the CI workflows, and
   the harnesses under `tools/soak/`, `tools/crash/` and `interop/`.

## Task

Execute **Session 006 — Observability, release readiness and acceptance**. Finish operator visibility,
docs, CI acceptance and the release gate report. Do not add protocol features, packaging or UI redesign.

Concrete steps:

1. Add the admin-plane **Prometheus/OpenMetrics** text export and an **admin status JSON** (D20/D28):
   a fixed 12-signal set, bounded enum labels, a ~100-series cap, counts-only data, and no peer
   addresses, IDs or file contents. Wire it additively next to the existing admin status surface; do not
   change public-plane routes or existing command semantics.
2. Test the metrics surface: signal names/labels, cardinality cap, redaction of addresses/content,
   scrape/status availability, and a stable status snapshot for release evidence. Keep the wire format
   documented in `docs/SHARING.md` or the existing operator docs.
3. Record any accepted risks inline in the PR description with gate, owner role, rationale, evidence and
   expiry (≤90 days, D27). There are currently no open Session 005 risks; the Session 004
   `soak/request-queue-depth` risk remains the only open hardening risk.
4. Update docs, changelog and release notes with the shipped behaviour, commands, artifact locations and
   known limitations. Include reproduction commands for fuzz, interop, soak and crash evidence.
5. Confirm the Linux and Windows unit matrix is green and that all heavy layers run as bounded, parallel
   PR jobs with the D23 timeouts, plus the longer nightly fuzz run (D22). Do not weaken the fast unit job.
6. Assemble the release gate report: parsers, interop, soak, crash/restart, security, observability and
   docs/release, each with evidence or an accepted risk.
7. Triage remaining findings into fixes or accepted risks with owners. Confirm no manifest schema,
   public-plane route or existing command semantics changed; confirm no new protocol feature or packaging.
8. Record final evidence in `sessions/SESSION-006.md`, `progress.md`, `plan.md` and the `README.md`
   status. Do not commit unless asked.

## File plan

- Additive admin metrics/status code and tests in the existing admin/server modules; no new runtime
  dependency unless genuinely required.
- Doc/changelog/release-note updates for the shipped operator surface and the gate evidence.
- Reuse the bounded harnesses and recorded artifacts; do not reimplement fuzz, interop, soak or crash
  work in Session 006.

## Verification gates (must run)

```console
source ~/.cargo/env
cd /home/quirino/git/ARCA
cargo build
cargo fmt --all
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Also syntax-check any changed Python/shell and validate changed workflow YAML. Record exact commands and
outcomes in the session note and `progress.md`. Do not commit.

## Reference pattern

`tools/crash/run_crash.py`, `tools/soak/run_soak.py` and `interop/run_matrix.py` are the current models:
one driver, generated configuration, per-phase bounded timeouts, a machine-readable report, sanitized
artifacts, an explicit blocked status when the environment is unavailable, and a separate
scheduled/manual workflow. Reuse that structure rather than adding an unbounded test to the unit suite.

## Explicit instruction

- Do not redo fuzz, interop, soak or crash work; Sessions 002–005 are complete and recorded.
- Do not add a new protocol feature, packaging, manifest-schema change or public-plane route.
- Do not put an unbounded or flaky test in the fast unit job.
- Do not claim a gate passed without the recorded evidence or a written accepted risk.
- Do not commit unless the user asks.

## Working rules

- Read `sessions/README.md` before writing the session note; use `sessions/TEMPLATE.md`.
- Write facts and evidence; do not claim a run or invariant held without running it.
- Update `progress.md` (status table, session log, blockers, verification log), tick `plan.md`, and
  refresh this prompt before finishing.
- No people names; use neutral roles.
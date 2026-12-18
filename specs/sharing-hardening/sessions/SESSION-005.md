# SESSION-005 — Crash/restart and persistence recovery

## Handoff for next session

- Start Session 006 (observability, release readiness and acceptance); read `plan.md` Session 006,
  D20/D21/D22/D27/D28 and `target-architecture.md` §6/§8.
- Reuse the bounded-harness pattern from `tools/crash/run_crash.py`, `tools/soak/` and `interop/`:
  one driver, generated configuration, per-phase timeouts, one machine-readable row per case,
  sanitized artifacts and a separate timeout-guarded workflow.
- Session 005 is complete: the recorded six-point crash matrix is 6/6 pass. Do not redo crash work;
  add the admin metrics/JSON surface, docs/release notes, the final Linux/Windows gate and the release
  gate report.
- Two real defects were fixed without protocol/archive changes: stale piece requests after piece
  verification, and foreground shutdown that did not wait for session/reachability cleanup. Keep the
  new regression tests in the normal unit suite.
- Do not commit unless asked; keep the fast unit job offline and unchanged.

## Objective

Execute plan Session 005: prove recovery at the six canonical D19 kill points without orphaned port
mappings, early locks or escaped partial state. Kill a real `arcad`, restart it, and record mapping,
lock, bitmap/partial and path-safety invariants with sanitized evidence.

## Plan tasks attempted

- [x] Implement the kill-point harness for the six canonical points (D19): before mapping, after
      mapping, mid-download, after pieces, during lock write and during shutdown.
- [x] Assert no permanent mapping, no early valid lock, safe bitmap/partial resume and no path escape.
- [x] Test mapping cleanup, session resume, partial markers, quarantine and lock-last invariants.
- [x] Fix any recovery defect minimally with a regression test.
- [x] Evidence: per-kill-point result matrix and artifacts.
- [x] Record the session note and update `progress.md` and the plan.

## Changes

- `tools/crash/gen_crash_fixture.py` — deterministic v1 seed item generator for the crash driver
  (configurable file count/size, piece size, lock, torrent and a bounded manifest). No content is
  copied into evidence.
- `tools/crash/run_crash.py` — bounded crash/restart driver. It launches the real `arcad`, seeds one
  item, downloads from metadata with a second `arcad`, kills at each D19 point, restarts, verifies the
  completion lock, file SHA-256 and piece roots, and writes one sanitized JSON row per kill point.
  Mapping points run Arca in the pinned base image on a Docker bridge with the fixture NAT-PMP gateway.
  A `SIGALRM` hard timeout bounds the whole run; every wait is bounded and fail-closed. During the
  lock-write point the harness widens the atomic-write window with a blocking FIFO at the lock temp
  path, then removes that harness-only sink before the restart.
- `tools/crash/results/crash-20261218T034951Z.json` and `crash-20261218T034951Z/` — the recorded
  6/6 passing matrix, per-scenario `result.json`, sanitized logs and config snapshots (about 140 KiB total).
- `interop/natpmp_gateway.py` — additive test-fixture options `--add-delay` and `--delete-delay`,
  counts-only mapped/removed log lines, and a shorter forward list cleanup wait. Defaults preserve the
  existing interop behaviour. These make the before-mapping and during-shutdown windows deterministic
  and prevent fixture retransmission churn when a stale mapping is replaced.
- `src/sharing/piece/scheduler.rs` — `clear_piece` now returns the assignments it releases, so the
  session can complete the matching peer requests instead of leaving them stale.
- `src/sharing/session/swarm.rs` — a verified piece clears both scheduler and peer in-flight requests;
  a block for an already-present piece is treated as unsolicited instead of a fatal store error.
  Added regression tests `clear_piece_releases_its_tracked_requests` and
  `late_blocks_for_a_verified_piece_are_unsolicited`.
- `src/sharing/manager.rs` — additive `stop_and_wait` that stops selected sessions and waits for their
  handles to finish so reachability cleanup runs before the foreground returns. The existing
  reachability stop test now exercises `stop_and_wait` and verifies the mapping delete.
- `src/main.rs` — foreground sharing and the HTTP server now treat SIGTERM like Ctrl+C on Unix; the
  foreground stop paths use `stop_and_wait` with a bounded 10-second wait.
- `.github/workflows/crash.yml` — separate scheduled/manual Linux workflow, 15-minute job timeout,
  builds Arca, syntax-checks the crash/fixture/gateway scripts, runs the matrix with `timeout 840`, and
  uploads `tools/crash/results/`. The fast unit job is unchanged.
- `specs/sharing-hardening/sessions/SESSION-005.md` — this note.
- `specs/sharing-hardening/progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` — status, ticks and the
  Session 006 prompt.
- `specs/sharing-hardening/README.md` — status line only, because it was factually stale after this
  session. This is the only spec outside the requested set.

## Verification

- `cargo build` → pass (only the pre-existing redundant `package.homepage` manifest warning).
- `cargo fmt --all` and `cargo fmt --all -- --check` → pass.
- `cargo clippy --all-targets -- -D warnings` → pass (same pre-existing manifest warning).
- `cargo test --all-targets` → `473 passed; 0 failed` for the library and `473 passed; 0 failed` for
  the binary.
- `python3 -m py_compile tools/crash/gen_crash_fixture.py tools/crash/run_crash.py
  interop/natpmp_gateway.py` → pass.
- `.github/workflows/crash.yml` parsed with PyYAML (`yaml.safe_load`) → pass.
- Final crash matrix: `python3 tools/crash/run_crash.py --out tools/crash/results` →
  `6 pass, 0 fail, 0 blocked`; report `tools/crash/results/crash-20261218T034951Z.json`
  (2026-12-18T03:49:51Z to 03:51:15Z), `arcad 0.2.5`.

### Per-kill-point results

| Kill point | Observed at kill | Recovery invariants | Outcome | Seconds |
|---|---|---|---|---|
| `before-mapping` | no mapping recorded; delayed add in flight; no lock change | mapping cleaned after restart and stop; lock/files/pieces verify; status healthy; no path escape | pass | 4.37 |
| `after-mapping` | active mapping for the listener port; SIGKILL before cleanup | restart maps again; stop removes the mapping and the port refuses; lock/files/pieces verify; status healthy | pass | 3.42 |
| `mid-download` | 262144 of 1048576 bytes; `.incomplete` present; resume bitmap 1/4; no lock | restart resumes from the bitmap, completes, writes the lock last; file/piece verification and status healthy | pass | 5.12 |
| `after-pieces` | all 4194304 bytes written; `.incomplete` present; resume bitmap 16/16; no lock or lock temp | restart completes the lock; all files and piece roots verify; no path escape; status healthy | pass | 20.87 |
| `during-lock-write` | all bytes written; `.incomplete` cleared; blocking sink at the atomic lock temp path; no valid lock | harness sink removed, restart writes the lock last; files/pieces verify; no early lock; status healthy | pass | 46.35 |
| `during-shutdown` | SIGTERM handled; delete in flight; process alive at SIGKILL; active mapping still present | restart maps again; normal stop removes the mapping and the port refuses; seed files/pieces verify; status healthy | pass | 3.68 |

Every row asserts no permanent mapping, no valid completion lock before completion, safe resume or a
verified complete item, no partial/temp file outside the item root, and a healthy `share status` after
restart.

## Decisions and deviations

- The mapping kill points use Docker on a bridge network with `interop/natpmp_gateway.py`, because the
  default-gateway NAT-PMP port cannot be bound on the host. This mirrors the Session 003 NAT fixture and
  records a `blocked` outcome when Docker or the pinned base image is unavailable.
- The before-mapping window uses the fixture `--add-delay`; the during-shutdown window uses
  `--delete-delay` and kills after the delete is in flight while the process is still alive. The
  lock-write window uses a harness-only FIFO at the atomic temp path; it is removed before restart.
  These are window-widening fixtures, not product changes.
- The download points use two real `arcad` processes (one seeder, one metadata/download leecher) rather
  than a second protocol implementation. No fabricated archive marker was added; the harness checks the
  real `.incomplete` marker and resume bitmap, and verifies that no partial or temp name appears outside
  the item root.
- The after-pieces and lock-write fixtures use 4096 small files (4 MiB total). The file count widens
  the post-piece verification window without relying on timing luck; the 4 MiB size keeps the run
  bounded. The sharing runtime has no separate quarantine directory; the path-safety invariant covers
  every partial/temp name in the archive tree and every lock file path.
- A real multi-piece download defect was found: `clear_piece` released scheduler assignments but not
  the matching peer in-flight requests, and a late block for an already-verified piece was treated as
  a fatal piece-store error. This made a real download fail after the first verified piece. The fix is
  additive at the scheduler/session boundary and has two regression tests.
- A real shutdown defect was found: the foreground stop path signalled sessions and returned without
  waiting for their reachability cleanup, so a SIGTERM/`share stop` could leave the mapping behind.
  `stop_and_wait` now waits for the session handles, and SIGTERM is handled like Ctrl+C on Unix. The
  existing reachability stop test now verifies the delete after `stop_and_wait`.
- The fixture gateway's forward-stop wait was shortened from 1 s to 50 ms. Without this, replacing a
  stale mapping made the fixture miss the adapter's first response window and retransmit adds, which
  is fixture behaviour rather than a product defect.
- `README.md` was changed only in the status line because it still said Session 005 was next; no other
  README section changed.

## Blockers / failures

- No open blocker. All six kill points pass in the recorded run.
- Earlier harness iterations failed on (a) the multi-piece download defect, (b) shutdown not waiting
  for cleanup, (c) a stale fixture mapping replacement retransmission, and (d) a status check that
  matched the substring `error` in `errors`. Each was diagnosed from the recorded state, fixed
  minimally, and re-run.
- Docker and the pinned Arca base image were available locally; no kill point was blocked.

## Open questions

- None blocking Session 006. Session 006 should expose the live admin metrics/status so release
  evidence can be captured from the same bounded run pattern.

## Accepted risks

None for Session 005. All six kill points passed in the recorded run; the mapping environment is
recorded as `blocked` rather than passed when Docker or the pinned base image is unavailable.

## Compatibility check

- Protocol, archive or manifest/public-plane semantics changed: no
- A new protocol feature or packaging work was added: no
- A heavy or flaky test was added to the fast PR CI loop: no (separate scheduled/manual crash workflow)
- A fuzz target lacks a bounded run or retained repro: no (Session 002 unchanged)
- An interop cell was claimed without a recorded client version and artifact: no (Session 003 unchanged)
- Addresses, metadata, file contents or secrets leaked into logs/metrics/artifacts: no (logs are
  IP-sanitized and truncated, content is not recorded, artifacts are 128 KiB)
- A finding was left untriaged: no (both recovery defects fixed with regression tests)
- A fix changed protocol/archive behaviour instead of being additive: no

## Next task

Start Session 006 — Observability, release readiness and acceptance.

## Session metadata

- Branch: `feat/sharing-hardening`
- Commit: none
- Date: 2026-12-18
- Session note created by: orchestration pass
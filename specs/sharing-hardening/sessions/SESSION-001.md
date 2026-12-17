# SESSION-001 — Hardening contract and scope

**Status:** Done — cleared 2026-12-16

## Handoff for next session

- Start Session 002: cargo-fuzz targets for the v1 wire, bencode/`ut_metadata`, UPnP XML/SOAP,
  NAT-PMP/PCP and path normalization.
- Add deterministic seed corpora and a bounded PR job (~5 min/shard, D23) plus a longer nightly run.
- Triage every crash/hang: additive fix + regression test, or an accepted risk inline in the PR
  description (D27).
- Keep the fast unit job separate; do not implement interop/soak/crash yet.

## Objective

Clear Session 001 so implementation can start. Q1–Q8 were already resolved as D15–D22; this pass
pinned the operational residuals Q9–Q14 as D23–D28 against the delivered stack and CI.

## Plan tasks attempted

- [x] Confirm Q1/D15 — cargo-fuzz, bounded PR + nightly, five parser target groups.
- [x] Confirm Q2/D16 — qBittorrent + Transmission, pinned.
- [x] Confirm Q3/D17 — tcp/utp × disable/prefer/require required; metadata/NAT spot checks.
- [x] Confirm Q4/D18 — ~128 peers, 16 sessions, 30 min, RSS ≤ 1 GiB, FDs ≤ 4096.
- [x] Confirm Q5/D19 — six canonical kill points.
- [x] Confirm Q6/D20 — admin-plane OpenMetrics + JSON, bounded cardinality.
- [x] Confirm Q7/D21 — hard gates + accepted risks (inline, D27).
- [x] Confirm Q8/D22 — all layers in PR CI, parallel/bounded; fuzz nightly.
- [x] Confirm Q9/D23 — parallel PR jobs with strict timeouts, ~20 min wall target.
- [x] Confirm Q10/D24 — client images pinned by digest.
- [x] Confirm Q11/D25 — 8 required cells per client, 16 total.
- [x] Confirm Q12/D26 — aggressive soak with JSON + timeseries artifact.
- [x] Confirm Q13/D27 — accepted risks inline in the PR description.
- [x] Confirm Q14/D28 — 12-signal metrics, ~100-series cap.
- [x] Confirm the delivered stack contracts and additive-only scope.
- [x] Update the session note, `progress.md` and the plan.

## Changes

- `specs/sharing-hardening/README.md` — D23–D28 and the clearance note.
- `specs/sharing-hardening/context.md` — CI layout, digest pinning, soak artifact, metrics cap.
- `specs/sharing-hardening/target-architecture.md` — job timeouts, 16 cells, soak artifact, metrics,
  inline accepted risks.
- `specs/sharing-hardening/plan.md` — Session 001 marked Done; later sessions tied to D23–D28.
- `specs/sharing-hardening/progress.md` — status, clearance log, resolved details.
- `specs/sharing-hardening/risks.md` — R8 updated; clearance details.
- `specs/sharing-hardening/NEXT-SESSION-PROMPT.md` — refreshed for Session 002.

## Verification

- Documentation-only session; no build, test or lint command was run.
- Decisions recorded from the 2026-12-16 decision passes.

## Decisions and deviations

- PR CI: parallel jobs with strict timeouts (D23).
- Interop images: pinned by digest (D24).
- Required cells: 8 per client / 16 total (D25).
- Soak: aggressive, JSON + timeseries artifact (D26).
- Accepted risks: inline in the PR description (D27).
- Metrics: 12 signals, ~100-series cap (D28).

## Blockers / failures

- None. D22/D23 make PR CI heavier (R10/R14); jobs must stay parallel, bounded and timeout-guarded.
  The implementation branch should be cut from `main` after the stacked PRs merge.

## Open questions

- None for Session 001. Residual details (exact image digests, per-job budgets, metric signal list)
  are confirmed in Sessions 002–006.

## Compatibility check

- Protocol, archive or manifest/public-plane semantics changed: no
- A new protocol feature or packaging work was added: no
- A heavy or flaky test was added to the fast PR CI loop: no (separate bounded job planned)
- A fuzz target lacks a bounded run or retained repro: no (by contract)
- An interop cell was claimed without a recorded client version and artifact: no
- Addresses, metadata, file contents or secrets leaked into logs/metrics/artifacts: no
- A finding was left untriaged: no
- A fix changed protocol/archive behaviour instead of being additive: no

## Next task

Start Session 002 — Fuzz harnesses and parser hardening.

## Session metadata

- Branch: `feat/nat-traversal` (drafting branch)
- Commit: none
- Date: 2026-12-16
- Session note created by: orchestration pass
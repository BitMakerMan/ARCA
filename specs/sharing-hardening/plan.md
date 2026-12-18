# Execution plan

Sessions are PR-sized and ordered. Each session must leave the tree buildable and existing behaviour
intact. Update the checkboxes here and record details in `progress.md` and
`sessions/SESSION-NNN.md`.

Session 001 is deliberately documentation and validation only. No production code is written until the
fuzz engine/targets, interop clients/axes, soak/crash scope, observability format, release gates and
execution environment are decided.

---

## Session 001 — Hardening contract and scope

**Status:** Done — cleared 2026-12-16.

The policy questions Q1–Q8 and the operational residuals Q9–Q14 were resolved in the 2026-12-16
decision passes (see `README.md` D15–D28 and `progress.md`). This session **confirms** them against the
code and delivered contracts; it does not re-open them unless a fact contradicts a decision.

- [x] Confirm **Q1/D15** — cargo-fuzz; bounded PR run + longer nightly; five parser target groups.
- [x] Confirm **Q2/D16** — qBittorrent + Transmission, pinned.
- [x] Confirm **Q3/D17** — tcp/utp × disable/prefer/require required; metadata/NAT spot checks.
- [x] Confirm **Q4/D18** — ~128 peers, 16 sessions, 30 min, RSS ≤ 1 GiB, FDs ≤ 4096.
- [x] Confirm **Q5/D19** — six canonical kill points.
- [x] Confirm **Q6/D20** — admin-plane OpenMetrics + JSON, bounded cardinality.
- [x] Confirm **Q7/D21** — hard gates + accepted risks (inline in the PR, D27).
- [x] Confirm **Q8/D22** — all layers in PR CI, parallel/bounded/timeout-guarded; fuzz also nightly.
- [x] Confirm **Q9/D23** — parallel PR jobs with strict timeouts, ~20 min wall target.
- [x] Confirm **Q10/D24** — client images pinned by digest.
- [x] Confirm **Q11/D25** — 8 required cells per client, 16 total.
- [x] Confirm **Q12/D26** — aggressive soak with JSON + timeseries artifact.
- [x] Confirm **Q13/D27** — accepted risks inline in the PR description.
- [x] Confirm **Q14/D28** — 12-signal metrics, ~100-series cap.
- [x] Confirm the delivered stack contracts and that hardening is additive only.
- [x] Capture the findings in `sessions/SESSION-001.md` and `progress.md`.

**Exit:** cleared; Session 002 is the next implementation session.
**Non-goals:** no production code, no dependencies, no schema, no tests, no commit unless asked.

---

## Session 002 — Fuzz harnesses and parser hardening

**Goal:** add fuzz targets for every untrusted parser and fix or document findings.
**Status:** Done — 2026-12-17.

- [x] Add fuzz targets for the v1 wire, bencode/`ut_metadata`, UPnP XML/SOAP, NAT-PMP/PCP and path
      normalization.
- [x] Add deterministic seed corpora and bounded run configuration (D15).
- [x] Run the bounded fuzz jobs in PR CI as parallel, timeout-guarded jobs (~5 min per shard, D23),
      plus a longer nightly run (D15, D22).
- [x] Triage crashes/hangs: fix with a regression test, or record an accepted risk with owner.
- [x] Ensure fixes do not change protocol/archive semantics.
- [x] Tests/evidence: clean run for the budget, retained repros, regression tests for every fix.
- [x] Record the session note and update `progress.md` and the plan.

**Exit:** every untrusted parser is fuzzed for the agreed budget with no open crash/hang, and fixes
are regression-covered.
**Non-goals:** no interop/soak/crash harness yet, no feature change.

---

## Session 003 — Interop harness and matrix

**Goal:** make the pinned external-client matrix reproducible and fix compatibility findings.
**Status:** Done — 2026-12-18.

- [x] Build a containerized/scripted interop harness for the pinned clients and axes (D16/D17/D24):
      qBittorrent + Transmission images pinned by digest; 8 required cells per client / 16 total
      (D25): transfer tcp/utp × disable/prefer/require plus metadata/NAT on tcp+prefer.
- [x] Cover transfer, metadata exchange and NAT/reachability where required.
- [x] Record client version/digest, Arca version, transport/encryption and outcome for every cell.
- [x] Fix required-cell failures minimally; record accepted risks for optional cells.
- [x] Keep normal CI offline; the heavy matrix runs scheduled/manual.
- [x] Evidence: matrix report and artifacts under the agreed retention.
- [x] Record the session note and update `progress.md` and the plan.

**Exit:** the required interop matrix passes reproducibly or is explicitly accepted, with evidence.
**Non-goals:** no new protocol feature, no packaging, no UI redesign.

---

## Session 004 — Soak/scale and resource verification

**Goal:** prove the runtime stays bounded under many peers/seeds/sessions and rate/quota pressure.
**Status:** Done — 2026-12-18.

- [x] Build a bounded soak harness for the D18 targets: ~128 peers, 16 sessions, 30 min, RSS ≤ 1 GiB,
      FDs ≤ 4096, under rate/quota pressure.
- [x] Assert memory, CPU, file-descriptor, connection, request, rate and disk/space ceilings (the
      target-side request-queue depth is not exported; recorded as an accepted risk).
- [x] Cover many simultaneous seeds, the shared accept path and rate/quota pressure.
- [x] Fail on leaks, unbounded growth or hangs; emit the JSON summary + timeseries artifact (D26).
- [x] Tune only where a ceiling is exceeded; do not change protocol semantics.
- [x] Evidence: run configuration, ceiling report and artifact.
- [x] Record the session note and update `progress.md` and the plan.

**Exit:** the bounded soak run holds its ceilings and is reproducible.
**Non-goals:** no interop/fuzz work, no feature change, no packaging.

---

## Session 005 — Crash/restart and persistence recovery

**Goal:** prove recovery at every kill point without orphaned mappings, locks or partial state.

- [x] Implement the kill-point harness for the six canonical points (D19): before mapping, after
      mapping, mid-download, after pieces, during lock write and during shutdown.
- [x] Assert no permanent mapping, no early valid lock, safe bitmap/partial resume and no path escape.
- [x] Test mapping cleanup, session resume, partial markers, quarantine and lock-last invariants.
- [x] Fix any recovery defect minimally with a regression test.
- [x] Evidence: per-kill-point result matrix and artifacts.
- [x] Record the session note and update `progress.md` and the plan.

**Exit:** every kill point either recovers safely or fails closed, with no orphaned state.
**Non-goals:** no new feature, no packaging.

---

## Session 006 — Observability, release readiness and acceptance

**Goal:** finish operator visibility, docs, CI matrix and the release gate report.
**Status:** Done — 2026-12-18 (Windows CI and the dependency audit are accepted observation risks).

- [x] Add admin-plane OpenMetrics export and status JSON (D20/D28): fixed 12 signals, bounded enum
      labels, ~100-series cap, no addresses/content in the metrics export. The status JSON retains ids
      and optional external endpoints as an accepted operator-plane limitation.
- [x] Record any accepted risks with owner/rationale/evidence/expiry (D27) in `release-gate.md`; no PR
      was created in this session, so the PR-description venue is represented by that report.
- [x] Update docs, changelog and release notes; record known limitations.
- [ ] Confirm Linux and Windows CI are green with all layers running as bounded, parallel PR jobs and
      the longer nightly fuzz job (D22). Linux local gates are green and the PR jobs are configured, but
      Windows CI was not observable here; tracked as accepted risk `release/windows-ci-observation`.
- [x] Assemble the release gate report: parsers, interop, soak, crash, security, observability, docs.
- [x] Triage remaining findings into fixes or accepted risks with owners.
- [x] Confirm no manifest/public-plane/command-semantics change.
- [x] Record final evidence in the session note, `progress.md`, `plan.md` and `README.md` status.
- [x] Run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`.

**Exit:** all acceptance criteria are demonstrated or explicitly accepted, and the release gate report
is complete.
**Non-goals:** no packaging, no new protocol feature, no UI redesign.

---

## Acceptance criteria

1. [x] Every untrusted parser has a fuzz target with a bounded, reproducible run and no open crash/hang.
2. [x] The pinned external-client matrix passes all 16 required cells, with digest/version and artifacts
   recorded.
3. [x] Metadata exchange and NAT/reachability interop are covered where the matrix requires them.
4. [x] A bounded soak run holds memory/CPU/FD/connection/request/rate/quota ceilings; request-queue depth
   is covered by the accepted risk `soak/request-queue-depth`.
5. [x] Crash/restart at every kill point leaves no permanent mapping, early lock, orphaned partial state
   or path escape, and resumes safely.
6. [x] Security review covers path safety, amplification, malformed input, exposure and MSE/PE semantics;
   the dependency advisory scan is an explicit accepted risk, not a claimed pass.
7. [ ] The 12-signal admin metrics and status JSON are available, capped at ~100 series, and free of
   addresses/content. The metrics export meets this; the status JSON retains ids and optional external
   endpoints as an accepted operator-plane limitation.
8. [x] Docs, changelog and release notes reflect the shipped behaviour and known limitations.
9. [ ] Linux and Windows CI are green; all layers run as bounded, parallel PR jobs with the D23 timeouts,
   with a longer nightly fuzz run (D22). Linux local gates are green and the PR jobs are configured;
   Windows CI is not observable here and is tracked as accepted risk `release/windows-ci-observation`.
10. [x] No manifest schema, public-plane route or existing command semantics changed.
11. [x] No new protocol feature or packaging work is included.
12. [x] Every finding is fixed with a regression test or recorded as an accepted risk with gate, owner,
    rationale, evidence and expiry (D27) in `release-gate.md`.

## Cross-session rules

- Do not add a new protocol feature or change archive/protocol semantics.
- Do not put heavy flaky tests in the fast PR CI loop.
- Do not fuzz an input without a deterministic, bounded driver and retained repro on failure.
- Do not claim an interop cell passed without a recorded client version and artifact.
- Do not leak addresses, metadata, file contents or secrets in metrics/logs/artifacts.
- Do not exceed the agreed soak/fuzz budgets.
- Do not leave a finding untriaged; fix it or record an accepted risk.
- Do not add packaging, Docker images or Windows service work here.
- Record every deviation in the session note and update the relevant spec before diverging.
- Do not commit unless the user asks.
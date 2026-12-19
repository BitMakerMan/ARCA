# Risks and open questions

## Risks

| ID | Risk | Impact | Mitigation | Session |
|---|---|---|---|---|
| R1 | Fuzzing gives false confidence or is too shallow for the time budget. | Undetected parser crashes/hangs ship. | cargo-fuzz targets with seed corpora, bounded PR run plus longer nightly (D15), retained repros and coverage tracking. | 001, 002 |
| R2 | Interop harness is flaky or drifts with client images. | Gate results are unreliable or unreproducible. | Pin qBittorrent/Transmission versions and digests (D16), bounded timeouts, caching, artifacts, and explicit flake triage in PR CI. | 003 |
| R3 | Soak environment hits host limits before the product does. | False failures or misleading ceilings. | D18 ceilings and Docker/isolated execution; record configuration and timeseries; fail closed on a real ceiling. | 004 |
| R4 | Crash/restart tests are nondeterministic. | Recovery defects are missed or flaky. | Deterministic kill points, bounded waits, explicit invariants, artifact per run. | 005 |
| R5 | Fixing findings changes protocol/archive semantics. | Regression or compatibility break. | Additive fixes only, regression test with the triggering input, no schema/behaviour change. | 002–005 |
| R6 | Metrics have unbounded cardinality or leak addresses/content. | Privacy exposure or memory growth. | Counts-only, bounded labels, no addresses/content; test cardinality. | 006 |
| R7 | Windows/Linux behaviour diverges. | One platform passes, the other fails in production. | Keep both CI legs, cross-platform tests, containerized clients where Linux-specific. | 002–006 |
| R8 | Accepted risks erode the release gate. | Known defects ship without ownership. | Inline accepted risk in the PR description with gate, owner, rationale, evidence and expiry (≤90 days, D27); link it from the release notes and review at release. | 001, 006 |
| R9 | Dependency/supply-chain vulnerabilities. | Known CVEs ship. | Dependency audit in the security review; record advisories and decisions. | 001, 006 |
| R10 | Heavy tests slow CI or become unmaintained. | Developer friction or stale harnesses. | D22 puts all layers in PR CI; keep jobs parallel, bounded and timeout-guarded, monitor duration/flakiness, and document ownership and commands. | 001, 006 |
| R11 | Scope creep into packaging or new features. | The hardening spec becomes a release project. | Keep packaging/features out of scope; separate specs. | all |
| R12 | Single-machine/container tests do not represent real networks. | Gate passes without real-world confidence. | Record the environment limitations, add the Docker-NAT gate, and treat real-network validation as separate. | 003, 006 |
| R13 | Artifacts retain addresses, content or secrets. | Privacy/security exposure in CI storage. | Sanitize artifacts, bounded retention, no content/addresses at info. | 003–006 |
| R14 | Running every layer in PR CI makes PR checks slow or expensive. | Developer friction, queue time, blocked merges. | Parallel jobs, aggressive caching, strict timeouts and run budgets, fail-fast on hang; revisit if duration becomes unacceptable. | 001, 006 |

## Resolved questions (2026-12-16)

All eight questions were decided in the decision pass; see `README.md` D15–D22.

1. **Q1 — Fuzzing (D15).** cargo-fuzz; bounded PR run + longer nightly; wire, bencode/metadata, UPnP,
   NAT-PMP/PCP and path targets.
2. **Q2 — Interop clients (D16).** qBittorrent + Transmission, pinned.
3. **Q3 — Matrix axes (D17).** tcp/utp × disable/prefer/require required; metadata/NAT spot checks.
4. **Q4 — Soak/scale (D18).** ~128 peers, 16 sessions, 30 min, RSS ≤ 1 GiB, FDs ≤ 4096.
5. **Q5 — Crash/restart (D19).** Six canonical kill points.
6. **Q6 — Observability (D20).** Admin-plane OpenMetrics + JSON, bounded cardinality.
7. **Q7 — Release gates (D21).** Hard gates with written accepted risks.
8. **Q8 — Execution (D22).** All layers in PR CI, parallel/bounded/timeout-guarded; fuzz also nightly.

## Session 001 clearance (resolved 2026-12-16)

- **PR CI layout (D23):** parallel jobs; fuzz ~5 min/shard, interop ~10 min, soak ~12 min, crash
  ~10 min; target wall ~20 min.
- **Client pinning (D24):** images pinned by digest in a versioned manifest.
- **Required cells (D25):** 8 per client, 16 total.
- **Soak artifact (D26):** JSON summary + timeseries; RSS ≤ 1 GiB, FDs ≤ 4096.
- **Accepted risks (D27):** inline in the PR description with owner/rationale/evidence/expiry.
- **Metrics (D28):** fixed 12 signals, bounded enum labels, ~100-series cap.
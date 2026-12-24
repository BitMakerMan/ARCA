# Release gate report — sharing hardening

**Date:** 2026-12-18
**Branch:** `feat/sharing-hardening`
**Crate version:** `0.2.5` (unchanged; the hardening work is additive and does
not require a semver bump)
**Gate model:** D21/D28 — a gate is **pass**, **fail**, or **accepted risk** with
owner role, rationale, evidence and expiry. This report records the status at
the end of Session 006. It does not replace the per-session notes.

## Gate summary

| Gate | Result | Evidence |
|---|---|---|
| Parsers | **Pass** | Session 002 fuzz targets, two fixes with regression tests, bounded and nightly CI |
| Interop | **Pass (required cells)** | Pinned 16/16 matrix; optional client-forced encryption observation is out-of-matrix |
| Soak/scale | **Pass with accepted risk** | Full 30-minute D18 run inside ceilings; request-queue depth is not exported |
| Crash/restart | **Pass** | Six D19 kill points 6/6; two recovery defects fixed |
| Security | **Pass with time-boxed advisories** | Path/amplification/malformed-input review, fuzz coverage and a real RustSec scan (trust-layer S005, 2026-12-24) with triaged findings |
| Observability | **Pass with accepted limitation** | Fixed 12-signal OpenMetrics renderer with cap/redaction tests; status JSON retains ids/endpoints |
| Docs/release | **Pass on Linux; Windows CI unobserved** | Docs, changelog, release notes, gate report, bounded workflow layout |

## 1. Parsers

**Result: pass.**

- Five cargo-fuzz/libFuzzer targets cover every untrusted parser group: v1 wire,
  bencode/`ut_metadata`, UPnP XML/SOAP, NAT-PMP/PCP and path normalization.
- Deterministic seed corpora are committed under `fuzz/corpus/`; the PR fuzz job
  runs five targets with a 300-second budget each and an 8-minute job timeout.
  The nightly job runs 1800 seconds per target with a 45-minute timeout.
- Two findings were reproduced and fixed: the same `atoi` multiply-overflow in
  `librqbit-bencode` 9.1.0 for overlong integer and string-length tokens. The
  additive `guard_bencode` validator rejects them without changing valid
  metadata; regression tests cover the retained repros.
- Bounded 30-second runs were clean for all five targets; retained repros are
  under `fuzz/artifacts/`.
- No open crash or hang remains.

Evidence: [SESSION-002](sessions/SESSION-002.md), `fuzz/`,
`.github/workflows/ci.yml` (fuzz job), `.github/workflows/fuzz-nightly.yml`.

## 2. Interop

**Result: pass for the 16 required cells.**

- qBittorrent `v5.3.1` and Transmission `4.1.5 (004527f8d1)` are pinned by
  digest in `interop/matrix.toml`; the Arca NAT base image is pinned too.
- Required cells: per client, transfer on tcp and uTP × `disable`/`prefer`/
  `require` (6), plus metadata and NAT spot checks on tcp+prefer (2) = 8 per
  client, 16 total.
- Recorded run: `pass 16, fail 0, blocked 0` in
  [matrix-20261218T003151Z.json](../../interop/results/matrix-20261218T003151Z.json)
  (2026-12-18T00:31:51Z to 00:34:07Z).
- No Arca defect was found in a required cell.

Out-of-matrix observation: qBittorrent with **client-forced** encryption
(`Session\Encryption=2`) connected but did not transfer against Arca `require`
in an exploratory run. It is not one of the D25 required cells, where Arca's
encryption mode is the required axis. It is recorded as an optional
out-of-matrix observation, not a waived required cell.

Evidence: [SESSION-003](sessions/SESSION-003.md), `interop/`,
`.github/workflows/interop.yml`.

## 3. Soak/scale

**Result: pass with the accepted risk `soak/request-queue-depth`.**

- Full D18 run: `--duration 1800 --peers 128 --sessions 16`
  (2026-12-18T00:46:49Z to 01:17:21Z).
- Peak RSS 57.78 MiB (ceiling 1 GiB), peak FDs 153 (ceiling 4096), peak CPU
  5.4% (harness ceiling 350%), 16/16 sessions, 128 established TCP connections,
  peak work-dir disk 2,000,731 bytes (ceiling 512 MiB).
- Growth: RSS delta 188,416 bytes over the run; FD delta 0; verdict bounded.
- The foreground CLI does not export live per-session request-queue depth.
  Request pressure is bounded at the synthetic peer (≤8 in flight) and observed
  through served requests, upload rate and bounded memory/CPU/FDs. This remains
  an open accepted risk.

Evidence: [SESSION-004](sessions/SESSION-004.md),
[soak summary](../../tools/soak/results/soak-20261218T004649Z.json),
[timeseries](../../tools/soak/results/soak-20261218T004649Z.timeseries.json),
`.github/workflows/soak.yml`.

## 4. Crash/restart

**Result: pass.**

- All six D19 kill points ran against the real `arcad`: before mapping, after
  mapping, mid-download, after pieces, during lock write and during shutdown.
- Recorded result: `6 pass, 0 fail, 0 blocked` in
  [crash-20261218T034951Z.json](../../tools/crash/results/crash-20261218T034951Z.json)
  (2026-12-18T03:49:51Z to 03:51:15Z), `arcad 0.2.5`.
- Each point verified mapping cleanup, no early valid lock, bitmap/partial
  resume, file and piece-root verification, path safety and a healthy restart.
- Two recovery defects were fixed additively with regression tests: stale
  scheduler/peer requests after piece verification, and foreground shutdown not
  waiting for reachability cleanup. The SIGTERM handling is additive shutdown
  cleanup; it does not change existing command semantics.

Evidence: [SESSION-005](sessions/SESSION-005.md), `tools/crash/`,
`.github/workflows/crash.yml`.

## 5. Security

**Result: pass with time-boxed dependency advisory exceptions.**

Reviewed within this hardening scope:

- **Path safety:** the path fuzz target and metadata info-dict checks reject
  absolute, parent-traversing, empty, duplicate and case-colliding paths; crash
  points assert no partial or temp file escapes the item root.
- **Amplification:** metadata size is capped at 16 MiB and 1024 pieces; at most
  eight pieces are in flight, at most three peers are tried, retries are
  bounded and the phase has a 60-second deadline. Runtime connection, request,
  buffer, rate and quota limits are exercised by the soak run.
- **Malformed input:** the five fuzz targets exercise the wire, bencode,
  metadata, UPnP/SOAP, NAT-PMP/PCP and path parsers; the bencode overflow
  findings were fixed.
- **Exposure:** sharing is opt-in and inert at startup; the new metrics route
  is on the admin plane behind the existing admin token/loopback middleware; no
  public-plane route was added.
- **MSE/PE semantics:** documented as obfuscation, not authentication or
  anonymity; `require` fails closed and never downgrades to plaintext.

Dependency advisory triage (closed 2026-12-24 in trust-layer Session 005):
`cargo-audit 0.23.0` scanned `Cargo.lock` against the RustSec advisory database
(1691 advisories loaded) and reported two vulnerabilities and one warning.
RUSTSEC-2023-0071 (rsa 0.9.10 Marvin Attack) was fixed by upgrading `rsa` to
0.10.0 and adapting `src/trust/crypto.rs`. `RUSTSEC-2026-0293` (ringbuf 0.4.8
via `librqbit-utp` 0.7.0, the latest release, with `u8` elements whose `Drop`
cannot panic) and `RUSTSEC-2026-0543` (chrono 0.4.46 unmaintained warning, no
fixed upgrade) remain time-boxed accepted risks in `deny.toml` with owner role,
evidence and expiry `2027-03-24`. Re-scan after the upgrade reports only
ringbuf (vulnerability) and chrono (warning); `/tmp/arca-tools/bin/cargo-deny
--locked check` passes advisories, bans, licences and sources.

Evidence: [SESSION-002](sessions/SESSION-002.md), [SESSION-005](sessions/SESSION-005.md),
`deny.toml`, `Cargo.lock`, trust-layer `sessions/SESSION-005.md`.

## 6. Observability

**Result: pass with the accepted limitation on the status JSON.**

- New admin endpoint `GET /api/admin/sharing/metrics` returns OpenMetrics text
  (`application/openmetrics-text; version=1.0.0; charset=utf-8`) with HELP/TYPE
  lines and a trailing `# EOF`.
- Fixed **12 signals**: `arca_sharing_enabled`, `arca_sharing_items_active`,
  `arca_sharing_sessions`, `arca_sharing_peers`, `arca_sharing_pieces_present`,
  `arca_sharing_pieces_verified_total`, `arca_sharing_pieces_failed_total`,
  `arca_sharing_bytes_downloaded_total`, `arca_sharing_bytes_uploaded_total`,
  `arca_sharing_metadata_fetches_total`,
  `arca_sharing_reachability_outcomes_total`,
  `arca_sharing_mapping_outcomes_total`.
- Labels are fixed whitelists; an unknown session state maps to `other` and is
  never echoed. The renderer enforces a hard 100-series cap.
- Unit tests assert exactly 12 families, bounded label values, a hard series
  cap, OpenMetrics shape, numeric values taken from the snapshots, and no
  ids/addresses/content in the output.
- Trust-layer Session 005 (2026-12-24) extended the same renderer to **26 fixed
  count-only signals** by adding discovery counters and global connection
  limits, keeping fixed label whitelists, the 100-series cap and redaction
  tests; see `specs/trust-layer/sessions/SESSION-005.md` and
  `docs/SHARING.md#admin-openmetrics-endpoint`.
- The existing `/api/admin/sharing/status` JSON is unchanged. It retains item
  and session ids plus optional external reachability endpoint addresses for
  operator display; it never includes file contents or secrets. That is the
  accepted limitation noted below.

Evidence: `src/admin.rs` (`render_sharing_metrics`, `metrics_tests`),
[docs/SHARING.md](../../docs/SHARING.md#admin-openmetrics-endpoint).

## 7. Docs/release

**Result: pass on Linux; Windows CI is unobserved.**

- `docs/SHARING.md` documents the metrics endpoint, the 12 signals, the series
  cap and the counts-only/no-addresses contract.
- `CHANGELOG.md` has an `Unreleased` hardening entry with known limitations.
- `docs/RELEASE-NOTES.md` records the shipped hardening, operator surface,
  reproduction commands, evidence locations and known limitations.
- CI layout after Session 006: the fast unit job stays on Linux + Windows;
  fuzz runs as a separate bounded PR job plus a longer nightly workflow; the
  soak smoke job runs on PR and the full soak on schedule/manual; interop and
  crash now have bounded 10-minute PR jobs plus longer scheduled/manual jobs.
  Every heavy job has its own timeout and retains sanitized artifacts.
- Local Linux verification: `cargo build`, `cargo fmt --all`,
  `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test --all-targets` all pass (see [SESSION-006](sessions/SESSION-006.md)).
- Honest limitation: GitHub Actions was not executed in this environment, and
  no Windows target/std was installed locally, so Windows CI is not claimed
  green here. The workflow matrix still contains both OS legs.

## Accepted risks (D27)

| Gate | Owner role | Rationale | Evidence | Expiry |
|---|---|---|---|---|
| soak/request-queue-depth | release engineering | The foreground CLI does not export live per-session request-queue depth. Request pressure is bounded at the synthetic peer (≤8 in flight) and the full run stayed bounded in memory/CPU/FDs. | [soak summary](../../tools/soak/results/soak-20261218T004649Z.json), [timeseries](../../tools/soak/results/soak-20261218T004649Z.timeseries.json) | 2026-03-18 |
| release/windows-ci-observation | release engineering | The Linux local gates pass, but Windows CI and a Windows target/std were not available to observe. The CI matrix still defines the Windows leg; no green result is claimed here. | `.github/workflows/ci.yml`, [SESSION-006](sessions/SESSION-006.md) | 2026-03-18 |
| interop (optional/out-of-matrix) | interop review | qBittorrent with client-forced encryption stalled against Arca `require` in an exploratory run. It is not one of the 16 required cells; Arca's encryption mode is the required axis. Review only, not a required-cell waiver. | [SESSION-003](sessions/SESSION-003.md) | 2026-03-18 |

The status JSON retaining ids and optional external endpoints is an accepted
operator-plane limitation, not a metrics gate failure; it is documented in
[docs/SHARING.md](../../docs/SHARING.md#admin-openmetrics-endpoint).

`security/dependency-audit` is **closed** (2026-12-24, trust-layer Session 005):
a real RustSec scan and `cargo deny --locked check` were executed and every
finding was fixed or recorded with owner/evidence/expiry in `deny.toml`.

## Finding triage

| Finding | Source | Status |
|---|---|---|
| Bencode `atoi` multiply-overflow for overlong integer token | Session 002 fuzz | **Fixed** — `guard_bencode` + regression test |
| Bencode `atoi` multiply-overflow for overlong string-length token | Session 002 fuzz | **Fixed** — same guard + regression test |
| Stale scheduler/peer requests after piece verification | Session 005 crash matrix | **Fixed** — `clear_piece` releases requests; regression tests |
| Foreground shutdown did not wait for reachability cleanup | Session 005 crash matrix | **Fixed** — `stop_and_wait` + SIGTERM handling; regression test |
| No live per-session request-queue depth export | Session 004 soak | **Accepted risk** — `soak/request-queue-depth` |
| qBittorrent client-forced encryption stall | Session 003 exploratory | **Out-of-matrix / optional** — not a required cell, review 2026-03-18 |
| Dependency advisory scan not executed | Session 006 security review | **Closed** — real scan in trust-layer S005 |
| rsa Marvin Attack | RustSec RUSTSEC-2023-0071 | **Fixed** — upgraded `rsa` 0.9.10 to 0.10.0 |
| ringbuf Drop-panic double free | RustSec RUSTSEC-2026-0293 | **Accepted risk** — unreachable `u8` path via `librqbit-utp` 0.7.0; `deny.toml`, expires 2027-03-24 |
| chrono unmaintained | RustSec RUSTSEC-2026-0543 | **Accepted warning** — no fixed release; `deny.toml`, expires 2027-03-24 |
| Windows CI not observed in this environment | Session 006 release check | **Accepted risk** — `release/windows-ci-observation` |
| Status JSON retains ids and optional external endpoints | Session 006 observability review | **Accepted operator-plane limitation** — metrics export is address-free |

No finding is left untriaged.

## Forbidden-change check

The session inspected the branch diff from `main` and the Session 006 working
tree. The sharing feature stack itself predates the hardening sessions on this
branch. The hardening sessions add admin routes/tests, harnesses, docs and CI
only. No manifest schema change, no public-plane route change, no existing
command-semantics change and no new protocol feature or packaging is included.
The Session 005 SIGTERM/`stop_and_wait` work is additive shutdown cleanup.
Details and exact commands are in [SESSION-006](sessions/SESSION-006.md).
# Sharing hardening, interoperability and release readiness

**Status:** Session 006 done (2026-12-18) — hardening program complete; release gate report assembled; see [`release-gate.md`](release-gate.md)
**Created:** 2026-12-16
**Scope:** hardening the completed sharing stack for release — fuzzing untrusted parsers, a pinned
external-client interoperability matrix, soak/scale and resource verification, crash/restart and
persistence recovery, security review, observability and release gates
**Out of scope:** new protocol features (hole punching, v2/hybrid, trackers, relays, seed servers),
packaging (Docker/Linux image, Windows service), manifest schema changes, public-plane routes, UI
redesign, discovery/metainfo/transport/NAT rewrites

## Outcome

The sharing stack can be shipped with evidence instead of a single happy-path gate. Every parser that
touches untrusted input has a fuzz target; the external-client matrix is pinned and reproducible;
soak and resource tests show the process stays bounded; crash/restart tests prove that mappings,
sessions, partial state and locks recover safely; and metrics/admin status plus release notes make the
behaviour operable.

The work is additive: no new protocol feature, no manifest or public-plane change, no packaging, and
no rewrite of the delivered layers.

## Why this exists

Discovery, metainfo, transport/runtime, metadata exchange and NAT traversal are delivered. The gates
so far prove correctness on controlled paths: one qBittorrent path, loopback and Docker-NAT fixtures,
unit tests and a small end-to-end fixture. That is not enough for release:

- the stack parses the v1 wire, bencode, `ut_metadata`, UPnP XML/SOAP and NAT-PMP/PCP from
  untrusted peers and routers;
- only a narrow external-client path is proven;
- long-running load, rate/space quotas and many simultaneous seeds are untested;
- crash/restart cleanup of port mappings, bitmaps, partial files and locks is unproven;
- metrics and operator visibility are library-only.

Hardening is the bridge between “the feature works” and “the feature is safe to ship”.

## Fixed decisions

| ID | Decision |
|---|---|
| D1 | Hardening is **additive**: no new protocol features, no manifest/public-plane/schema change, no rewrite. |
| D2 | Every parser of untrusted input has a **fuzz target** with a bounded, reproducible run. |
| D3 | External-client interoperability is a **pinned matrix** of named clients, versions, transports and encryption modes. |
| D4 | All test layers run in **PR CI with bounded budgets, parallel jobs and timeouts**; fuzz also has a longer nightly run. |
| D5 | Soak tests are **bounded** and assert resource ceilings, not just completion. |
| D6 | Crash/restart tests cover mapping cleanup, session/bitmap resume, partial markers and lock-last invariants. |
| D7 | Connection, request, buffer, rate and quota limits are **verified under load**, not only declared. |
| D8 | Security review covers path safety, amplification, malformed input, external exposure and MSE/PE semantics. |
| D9 | Observability exposes **metrics and admin status**; normal logs stay counts-only and address-free. |
| D10 | Release readiness includes docs, release notes, changelog and a green Linux/Windows CI matrix; packaging is out of scope. |
| D11 | Findings are **triaged** into fixes or explicit accepted risks with evidence. |
| D12 | Every heavy test is **reproducible and documented** with versions and commands. |
| D13 | External-client interoperability is a **release gate** for the pinned matrix, not best-effort. |
| D14 | The delivered discovery/metainfo/transport/metadata/NAT contracts are consumed as-is. |
| D15 | Fuzzing uses **cargo-fuzz/libFuzzer** with a bounded PR-CI run and a longer nightly run; targets cover wire, bencode/`ut_metadata`, UPnP XML/SOAP, NAT-PMP/PCP and path normalization. |
| D16 | The interop matrix pins **qBittorrent and Transmission** by version/digest. |
| D17 | Required cells: each client transfers over **tcp and utp** with `disable`/`prefer`/`require`; metadata and NAT/reachability get one required spot check per client. |
| D18 | Soak target is **~128 peers, 16 simultaneous sessions, 30 minutes**, with ceilings (RSS ≤ 1 GiB, FDs ≤ 4096, no unbounded growth) and rate/quota pressure. |
| D19 | Crash/restart covers **six canonical kill points**: before mapping, after mapping, mid-download, after pieces, during lock write, during shutdown. |
| D20 | Observability is **admin-plane Prometheus/OpenMetrics plus admin JSON**, bounded-cardinality and counts-only. |
| D21 | Release gates are **hard**; any waiver is a written accepted risk in the **PR description** with gate, owner role, rationale, evidence and expiry. |
| D22 | **All layers run in PR CI** with bounded budgets, parallel jobs and timeouts; fuzzing additionally has a longer nightly run; artifacts are retained. |
| D23 | PR CI uses parallel jobs with strict timeouts: fuzz ~5 min per shard, interop ~10 min, soak ~12 min, crash ~10 min, unit on Linux+Windows; heavy jobs on Linux containers; target wall ~20 min. |
| D24 | Interop client images are **pinned by digest** in a versioned manifest; the version is recorded in every artifact. |
| D25 | Required interop cells: per client, transfer on tcp and utp × `disable`/`prefer`/`require` (6), plus metadata and NAT spot checks on tcp+prefer (2) = **8 per client, 16 total**. |
| D26 | Soak gate: ~128 peers, 16 sessions, 30 min; RSS ≤ 1 GiB, FDs ≤ 4096, CPU bounded, no unbounded growth; artifact is a JSON summary + timeseries snapshot. |
| D27 | Accepted risks live **inline in the PR description** with gate, owner role, rationale, evidence and expiry (≤90 days); there is no separate register. |
| D28 | Admin metrics are a **fixed 12-signal set** with bounded enum labels, no IDs/addresses, and a **~100-series cap**. |

## Resolved decisions

All eight questions were resolved on 2026-12-16. Session 001 confirms them against the code and
delivered contracts; it does not re-open them unless a fact contradicts a decision.

| ID | Decision | Resolution |
|---|---|---|
| Q1 | Fuzzing | cargo-fuzz; bounded PR CI + longer nightly (D15) |
| Q2 | Interop clients | qBittorrent + Transmission (D16) |
| Q3 | Matrix axes | Core transport/encryption required + feature spot checks (D17) |
| Q4 | Soak/scale | ~128 peers, 16 sessions, 30 min, aggressive ceilings (D18) |
| Q5 | Crash/restart | Six canonical kill points (D19) |
| Q6 | Observability | Admin metrics + JSON (D20) |
| Q7 | Release gates | Hard gates + accepted risks (D21) |
| Q8 | Execution | Everything in PR CI, bounded; fuzz also nightly (D22) |

Session 001 clearance (2026-12-16): D23–D28 pin the operational details — parallel PR jobs with
timeouts, digest-pinned client images, 16 required interop cells, aggressive soak with JSON/timeseries
artifacts, accepted risks inline in the PR, and a 12-signal/100-series metrics cap.

> Note: D22 means PR CI becomes heavier. The hardening work must keep jobs parallel, bounded and
> timeout-guarded (D23); this is recorded as a risk (R10/R14) rather than a reason to weaken the
> chosen model. Inline accepted-risk records (D27) are less durable than a register; link them from the
> release notes and the PR index (R8).

## Documents

- [`context.md`](context.md) — current stack, vocabulary, hardening pipeline, boundary definition,
  integration contracts and constraints.
- [`target-architecture.md`](target-architecture.md) — test strategy layers, interop matrix, fuzz
  harnesses, soak/crash harnesses, observability and release gates.
- [`plan.md`](plan.md) — six PR-sized sessions, tasks, exit criteria, non-goals, acceptance criteria
  and cross-session rules.
- [`progress.md`](progress.md) — status table, baseline observations, session log, questions,
  blockers and verification log.
- [`release-gate.md`](release-gate.md) — assembled release gates, evidence links, accepted risks and
  finding triage.
- [`risks.md`](risks.md) — risks with impact/mitigation/session, and open questions.
- [`NEXT-SESSION-PROMPT.md`](NEXT-SESSION-PROMPT.md) — copy/paste prompt for the next session.
- [`sessions/`](sessions/) — per-session notes and note-writing instructions.

## How to resume across sessions

1. Read `progress.md` first.
2. Paste `NEXT-SESSION-PROMPT.md` into the next session.
3. Read the current session section in `plan.md`, then the relevant parts of `context.md` and
   `target-architecture.md` before changing anything.
4. Write the session note in `sessions/SESSION-NNN.md` using `sessions/README.md` and
   `sessions/TEMPLATE.md`.
5. Update `progress.md`, tick the boxes in `plan.md`, and refresh `NEXT-SESSION-PROMPT.md` before
   finishing.
6. Do not commit unless the user asks.

## Non-goals

- No hole punching, v2/hybrid torrents, trackers, relays or seed servers.
- No Docker/Linux image, Windows service or installer work.
- No manifest schema or public-plane route change.
- No UI redesign; only additive metrics/admin status.
- No rewrite of discovery, metainfo, transport, metadata exchange or NAT traversal.
- No unbounded or flaky tests added to the normal CI loop.
- No claim of external-client support beyond the pinned matrix.
# Target architecture

This document describes the target shape of the hardening program at the architectural level. It names
layers, harnesses, evidence and gates, not test code. The problem framing and vocabulary are in
[`context.md`](context.md).

---

## 1. Verification layers

```mermaid
flowchart TD
    STACK["Delivered sharing stack"] --> UNIT["Unit / property tests<br/>fast, offline"]
    STACK --> FUZZ["Fuzz harnesses<br/>untrusted parsers"]
    STACK --> INTEROP["Interop harness<br/>pinned clients"]
    STACK --> SOAK["Soak/scale harness<br/>ceilings"]
    STACK --> CRASH["Crash/restart harness<br/>recovery"]

    FUZZ --> FIND["Findings"]
    INTEROP --> FIND
    SOAK --> FIND
    CRASH --> FIND
    FIND --> TRIAGE{"Fix or accept?"}
    TRIAGE -->|fix| FIX["Minimal additive fix"]
    TRIAGE -->|accept| RISK["Accepted risk with owner/evidence"]
    FIX --> GATE["Release gates"]
    RISK --> GATE
    GATE --> REL["Release decision"]
```

- Normal CI stays fast and offline; heavy layers run on schedules/manual jobs.
- Every layer produces artifacts; findings are triaged explicitly.
- Fixes are additive and must not change protocol/archive semantics.

---

## 2. Fuzz harnesses

cargo-fuzz/libFuzzer drives every parser that consumes untrusted input, with a bounded PR-CI run and a
longer nightly run (D15):

| Target | Input |
|---|---|
| v1 wire | handshake, length-prefixed messages, extension messages |
| bencode / metadata | `ut_metadata` request/data/reject, info dict, assembly |
| UPnP-IGD | SSDP responses, device XML, SOAP responses |
| NAT-PMP / PCP | UDP responses, map/address payloads |
| Path normalization | metadata paths and lock target paths |

```mermaid
flowchart LR
    CORPUS["seed corpus"] --> DRIVER["fuzz driver"]
    DRIVER --> PARSER["parser under test"]
    PARSER --> ASSERT{"panic / hang /<br/>unbounded alloc?"}
    ASSERT -->|no| OK["continue"]
    ASSERT -->|yes| REPRO["retain repro"]
    REPRO --> TRIAGE["triage fix"]
```

- Drivers are deterministic, size-bounded and free of network effects.
- A run has a time budget; a crash/hang retains the repro and fails the gate.
- Fixes must be covered by a regression test and the original fuzz seed.

---

## 3. Interop matrix

Pinned combinations of client version, transport, encryption and optional feature.

Required clients are **qBittorrent (libtorrent) and Transmission (libtransmission)**, images pinned by
digest (D16/D24). Every client must pass transfer over `tcp` and `utp` with
`disable`/`prefer`/`require`; metadata and NAT/reachability get one required spot check per client on
`tcp+prefer` — **8 cells per client, 16 total** (D17/D25). Optional clients may be added as
best-effort.

| Client (pinned) | Transports | Encryption | Features |
|---|---|---|---|
| qBittorrent-nox | tcp, utp, tcp+utp | disable, prefer, require | transfer, metadata, NAT/reachability |
| Transmission | tcp, utp | disable, prefer, require | transfer, metadata, NAT spot check |
| rqbit | tcp, utp | prefer | transfer, metadata |

```mermaid
flowchart TD
    SCEN["scenario: item + fixture nodes"] --> CLIENT["pinned client container"]
    SCEN --> ARCA["Arca under test"]
    CLIENT <--> ARCA
    ARCA --> EVIDENCE["logs + hashes + lock/metainfo check"]
    CLIENT --> EVIDENCE
    EVIDENCE --> RESULT{"expected outcome?"}
    RESULT -->|yes| PASS["matrix cell pass"]
    RESULT -->|no| FIND["finding / accepted risk"]
```

- The matrix records client version/digest, Arca version, transport/encryption and outcome.
- Required cells block release; optional cells are recorded but may be accepted risks.
- NAT/metadata scenarios use the existing fixture gateway and container networking.

---

## 4. Soak and resource verification

```mermaid
flowchart LR
    DRIVER["soak driver"] --> PEERS["many peers/seeds"]
    DRIVER --> SESSIONS["many sessions"]
    DRIVER --> RATES["rate/quota pressure"]
    PEERS --> METRICS["metrics + ceilings"]
    SESSIONS --> METRICS
    RATES --> METRICS
    METRICS --> ASSERT{"within ceiling?"}
    ASSERT -->|yes| PASS["pass + artifact"]
    ASSERT -->|no| FIND["finding / tune"]
```

- Target (D18): ~128 peers, 16 simultaneous seeding sessions, 30 minutes, under rate/quota pressure.
- Ceilings: RSS ≤ 1 GiB, file descriptors ≤ 4096, no unbounded connection/request/queue growth, and
  mapping count within policy.
- The run is bounded in duration and fails on leak, unbounded growth or hang.
- The artifact is a JSON summary plus a timeseries snapshot and the exact configuration (D26).

---

## 5. Crash/restart and recovery

```mermaid
stateDiagram-v2
    [*] --> Running: session active
    Running --> Killed: crash/kill point
    Killed --> Restarting: process restarts
    Restarting --> Recovered: no orphan mapping/lock/partial
    Restarting --> Orphaned: stale mapping/lock/partial found
    Recovered --> Running: resume from bitmap
    Orphaned --> Fixed: cleanup or repair
    Fixed --> Running
    Recovered --> [*]: stop
    Running --> [*]: clean stop
```

Six canonical kill points (D19): before mapping, after mapping, mid-download, after pieces, during
lock write and during shutdown. The test asserts:

- no permanent port mapping remains;
- no valid lock exists before completion;
- partial markers/bitmaps allow a safe resume;
- no temp or quarantined file escapes its target.

---

## 6. Observability and operator surface

- The **admin plane** exposes Prometheus/OpenMetrics text plus a status JSON (D20).
- The set is fixed at **12 signals** with bounded enum labels and a **~100-series cap** (D28).
- Metrics are counts-only; no peer addresses, IDs or file contents.
- Admin status exposes sessions, peers by state, pieces, rates, reachability, mapping lease state and
  lock outcomes.
- Release artifacts include a snapshot of the operator view.

```mermaid
flowchart LR
    RUNTIME["runtime/session/reachability"] --> METRICS["bounded metrics"]
    RUNTIME --> ADMIN["admin status JSON"]
    METRICS --> SCRAPE["scrape / test"]
    ADMIN --> SCRAPE
    SCRAPE --> ART["release artifact"]
```

---

## 7. CI and scheduling

```mermaid
flowchart TD
    PR["PR CI: fmt + clippy + unit<br/>+ fuzz + interop + soak + crash<br/>Linux + Windows, parallel, bounded"] --> MERGE["merge gate"]
    NIGHT["Nightly: longer fuzz runs"] --> GATE["release gates"]
    METRICS["admin metrics/JSON checks"] --> GATE
    MERGE --> GATE
    GATE --> RELEASE["release decision"]
```

- All layers run in PR CI in **parallel, timeout-guarded jobs**: fuzz ~5 min/shard, interop ~10 min,
  soak ~12 min, crash ~10 min, target wall ~20 min (D22/D23); fuzz also runs longer nightly (D15).
- Every job uploads its bounded artifacts; a hang or over-budget run fails the job.
- A release requires all mandatory gates to pass or an accepted risk recorded inline in the PR
  description with owner/rationale/evidence/expiry (D21/D27).

---

## 8. Release gate model

| Gate | Evidence |
|---|---|
| Parsers | Fuzz targets clean for the run budget; no open crash/hang |
| Interop | Pinned matrix required cells pass; versions recorded |
| Soak/scale | Ceilings held for the bounded run |
| Crash/restart | Recovery invariants hold at every kill point |
| Security | Path/amplification/malformed-input review complete |
| Observability | Metrics/admin surface available and bounded |
| Docs/release | Changelog/notes and Linux/Windows CI green |

A gate result is one of **pass**, **fail**, or **accepted risk** with owner, rationale and expiry.
---

## 9. Rollout and compatibility

- Hardening is additive; no protocol/archive/public-plane change.
- All harnesses run in PR CI as bounded parallel jobs, with a longer nightly fuzz run (D22).
- Fixes are minimal and regression-tested with the triggering input.
- Packaging and new features remain separate specs.
- The delivered discovery/metainfo/transport/metadata/NAT contracts are consumed as-is.
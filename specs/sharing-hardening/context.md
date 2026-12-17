# Context and problem framing

This document records the completed sharing stack, the vocabulary of hardening, the verification
pipeline, and the boundaries and constraints the target architecture must respect. It does not
prescribe implementation. The target design is in [`target-architecture.md`](target-architecture.md).

---

## 1. Current state

The sharing stack is delivered in five layers and merged as a stacked set of PRs:

- **Discovery** (`../peer-discovery/`): DNS seed, DHT and PEX.
- **Metainfo** (`../swarm-identity/`): v1 key, piece roots, lock metainfo and verification.
- **Transport/runtime** (`../sharing-transport/`): TCP/uTP with MSE/PE, wire, piece store/scheduler,
  session/peer manager, opt-in runtime, CLI/admin surfaces, qBittorrent gate.
- **Metadata exchange** (`../metadata-exchange/`): `ut_metadata`, provisional items, lock-last
  completion.
- **NAT traversal** (`../nat-traversal/`): UPnP-IGD/NAT-PMP/PCP mapping, reachability state, IPv6,
  leases, Docker-NAT/qBittorrent gate.

Existing verification:

- unit and inline tests across modules, plus loopback peer/session fixtures;
- qBittorrent transport and metadata interop on loopback/host networking;
- a Docker-NAT + qBittorrent reachability gate;
- `cargo fmt`, `clippy -D warnings`, `cargo test` on Linux and Windows CI.

What is missing is release-grade evidence:

- no fuzz targets for the untrusted parsers;
- a single external client and a narrow matrix;
- no soak/scale test of many peers/seeds or resource ceilings;
- no crash/restart proof for mappings, sessions, bitmaps, partial files and locks;
- library-only statistics without an operator export;
- no pinned release gates or accepted-risk process.

Resolved on 2026-12-16: cargo-fuzz with a bounded PR run and a longer nightly run; qBittorrent +
Transmission interop; core transport/encryption cells required plus metadata/NAT spot checks;
aggressive soak (~128 peers, 16 sessions, 30 min, RSS ≤ 1 GiB, FDs ≤ 4096); six canonical crash
points; admin-plane OpenMetrics + JSON; hard gates with accepted risks; and **all layers run in PR
CI** with bounded, parallel, timeout-guarded jobs.

---

## 2. Vocabulary and model

| Term | Meaning |
|---|---|
| **Fuzz target** | An entry point that feeds structured/arbitrary bytes to one parser and asserts no panic/hang. |
| **Corpus** | Seed inputs and discovered inputs for a fuzz target; versioned or generated deterministically. |
| **Interop matrix** | Pinned combinations of client, version, transport, encryption mode and optional feature (metadata, NAT). |
| **Soak test** | A bounded long-running test asserting stability and resource ceilings. |
| **Crash/restart test** | A test that kills the process at defined points and asserts safe recovery. |
| **Resource ceiling** | A hard bound on memory, CPU, file descriptors, connections, requests or quota. |
| **Release gate** | A named result that blocks release until it passes or is accepted as a risk. |
| **Accepted risk** | A written decision to ship with a known limitation, with owner and evidence. |
| **Artifact** | Logs, metrics, interop results, fuzz repros or crash evidence retained for review. |
| **Cardinality** | The number of distinct metric label combinations; must stay bounded. |

Hardening turns the existing behaviour into **evidence**: fuzz coverage, interop results, soak
ceilings, crash recovery and release gates.

---

## 3. Verification pipeline

```text
baseline unit/property tests
        │
        ▼
fuzz untrusted parsers ──► triage crashes/hangs ──► fixes
        │
        ▼
interop matrix (clients × transports × encryption × features)
        │
        ▼
soak/scale (peers, seeds, sessions, rates, quotas)
        │
        ▼
crash/restart (mappings, sessions, bitmaps, partials, locks)
        │
        ▼
observability + docs + release gates
```

Rules that apply throughout:

- **Reproducible.** Every heavy test records versions, commands and artifacts.
- **Parallel and bounded.** Heavy layers run in PR CI as parallel, timeout-guarded jobs; fuzzing also
  has a longer nightly run (D22).
- **Bounded.** Soak and fuzz runs have time and resource budgets.
- **Additive.** No new protocol feature or schema change; findings become fixes or accepted risks.
- **Pinned.** Interop clients/versions are named and recorded.
- **Safe evidence.** Artifacts must not contain secrets, private content or unbounded addresses.

---

## 4. Boundary definition

In scope:

- fuzz targets and fixes for untrusted parsers;
- pinned external-client interop matrix and fixes;
- soak/scale and resource-ceiling verification;
- crash/restart and persistence/recovery tests;
- security review (path safety, amplification, malformed input, exposure, MSE/PE semantics);
- metrics/admin observability;
- docs, release notes, changelog and release gates;
- triage of findings into fixes or accepted risks.

Out of scope:

- hole punching, v2/hybrid, trackers, relays, seed servers;
- packaging (Docker/Linux image, Windows service, installer);
- manifest/public-plane/schema changes;
- UI redesign beyond additive metrics/admin status;
- rewriting delivered layers.

The hardening program **tests and tools** the delivered stack; it does not re-architect it.

---

## 5. Integration boundaries and contracts

| Boundary | Responsibility | Contract direction |
|---|---|---|
| Delivered stack | Behaviour under test; no semantic change. | Hardening -> modules |
| Fuzz harness | Feed arbitrary input to parsers; assert no panic/hang. | Harness -> parser |
| Interop harness | Run pinned clients against Arca scenarios. | Harness <-> client |
| Soak harness | Drive many peers/seeds/sessions under ceilings. | Harness -> runtime |
| Crash harness | Kill/restart at defined points; assert recovery. | Harness -> runtime/archive |
| Metrics/admin | Export bounded, counts-only signals. | Runtime -> operator |
| Release gates | Decide pass/fail/accepted risk. | Program -> release |

The critical contract is **evidence**: a gate result must name what ran, on which versions, and where
the artifact lives. The second is **no-regression**: hardening fixes must not change the delivered
protocol or archive semantics.

---

## 6. Architectural constraints

- **Additive.** No feature/schema changes; fixes only for demonstrated defects.
- **Bounded CI.** All layers run in PR CI with explicit time and resource budgets, parallel jobs and
  timeouts; fuzz additionally runs nightly (D22).
- **Bounded runs.** Fuzz/soak/crash tests have budgets and fail on hangs.
- **Deterministic seeds.** Reproducible fixtures and corpora.
- **Evidence retention.** Artifacts are stored with limitations documented.
- **No leakage.** Logs/metrics avoid secrets, content and unbounded addresses.
- **Cross-platform.** Linux and Windows CI; containerized interop for Linux-specific clients.
- **Release gate discipline.** A gate is pass, fail, or accepted risk with owner and rationale.

---

## 7. Environments (resolved)

- **PR CI (Linux + Windows):** fmt/clippy/unit plus bounded fuzz (~5 min/shard), interop (~10 min),
  soak (~12 min) and crash (~10 min) jobs, parallel with timeouts and artifact upload; target wall
  ~20 min (D22/D23).
- **Nightly:** longer cargo-fuzz runs for the parser targets (D15).
- **Interop:** digest-pinned qBittorrent and Transmission containers, plus the fixture gateway for NAT
  scenarios (D16/D24/D25).
- **Soak/crash:** aggressive ceilings and six kill points, with a JSON + timeseries artifact
  (D18/D19/D26).
- **Metrics/admin:** admin-plane OpenMetrics text (12 signals, ~100-series cap) and JSON status
  (D20/D28).

Residual details (exact per-job timeouts, container digests, ceiling values) are confirmed in
Session 001.

---

## 8. Forward reference

[`target-architecture.md`](target-architecture.md) turns these constraints into the test strategy
layers, interop matrix, fuzz/soak/crash harnesses, observability and release gates.
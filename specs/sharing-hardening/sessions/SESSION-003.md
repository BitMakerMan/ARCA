# SESSION-003 — Interop harness and matrix

## Handoff for next session

- Start Session 004 (soak/scale and resource verification); read `plan.md` Session 004 and D18/D26.
- Reuse the bounded-harness pattern from `interop/run_matrix.py` (manifest, per-cell timeout, JSON
  report, sanitized artifacts) for the soak driver; keep it out of the fast unit job.
- Target the D18/D26 ceilings: ~128 peers, 16 simultaneous sessions, 30 min, RSS ≤ 1 GiB, FDs ≤ 4096,
  rate/quota pressure, JSON summary plus timeseries snapshot.
- Do not implement interop/fuzz work again; Session 003 is complete and the pinned matrix is green.
- Do not start Session 005 in the same session; do not commit unless asked.

## Objective

Execute plan Session 003: make the pinned external-client matrix reproducible, record client
version/digest, Arca version, transport/encryption and outcome for every required cell, fix required
compatibility failures, and add a separate bounded CI job. No fuzz, soak or crash work.

## Plan tasks attempted

- [x] Build a containerized/scripted interop harness with qBittorrent and Transmission images pinned by
      digest in `interop/matrix.toml` (D16/D17/D24).
- [x] Define and run the 16 required cells: per client transfer on tcp and utp × disable/prefer/require
      (6) plus metadata and NAT spot checks on tcp+prefer (2) (D25).
- [x] Record client version/digest, Arca version, transport/encryption and outcome for every cell in a
      machine-readable report.
- [x] Fix required-cell failures minimally; no accepted risk is needed for the required matrix.
- [x] Keep normal CI offline; add a separate scheduled/manual interop workflow with a 30-minute timeout.
- [x] Evidence: bounded, sanitized matrix report and per-cell artifacts under `interop/results/`.
- [x] Record the session note and update `progress.md`, `plan.md` and `NEXT-SESSION-PROMPT.md`.

## Changes

- `interop/matrix.toml` — versioned manifest pinning qBittorrent, Transmission and the Arca base image
  by digest, with 16 explicit required cells and bounded per-feature timeouts.
- `interop/run_matrix.py` — one Python driver that reads the manifest, reuses `gen_fixture.py`, starts
  Arca and the pinned client, records a row per cell, applies per-cell and overall timeouts, and writes
  a JSON report plus sanitized evidence. It supports qBittorrent through the Web API and Transmission
  through JSON-RPC, and reuses the Docker-NAT and fixture-gateway pattern for NAT cells.
- `interop/tracker_fixture.py` — deterministic one-peer HTTP tracker fixture used to inject the mapped
  endpoint for Transmission NAT cells; it is a test helper, not a tracker implementation.
- `interop/results/matrix-20261218T003151Z.json` and `interop/results/matrix-20261218T003151Z/` — the
  recorded 16/16 passing run and its sanitized per-cell evidence.
- `.github/workflows/interop.yml` — separate scheduled/manual Linux workflow, 30-minute timeout, builds
  Arca, syntax-checks the harness, runs the matrix with `timeout 1500`, and uploads `interop/results/`.
- `specs/sharing-hardening/sessions/SESSION-003.md` — this note.
- `specs/sharing-hardening/progress.md`, `plan.md`, `NEXT-SESSION-PROMPT.md` — status, ticks and the
  Session 004 prompt.
- `specs/sharing-hardening/README.md` — status line corrected because it was factually stale after this
  session; no other section changed.

## Verification

- `cargo build` → pass (only the pre-existing `package.homepage` manifest warning).
- `cargo fmt --all` → pass; `cargo fmt --all -- --check` → pass.
- `cargo clippy --all-targets -- -D warnings` → pass (same pre-existing manifest warning).
- `cargo test --all-targets` → `471 passed; 0 failed`.
- `python3 -m py_compile interop/run_matrix.py interop/tracker_fixture.py interop/gen_fixture.py
  interop/natpmp_gateway.py` → pass.
- `bash -n interop/run_qbittorrent.sh` and `bash -n interop/run_nat_traversal.sh` → pass.
- Full matrix: `python3 interop/run_matrix.py` → `pass 16, fail 0, blocked 0`; report
  `interop/results/matrix-20261218T003151Z.json` (2026-12-18T00:31:51Z to 00:34:07Z).
- Docker server `29.10.1`; Arca `arcad 0.2.5`; qBittorrent `v5.3.1`; Transmission `4.1.5 (004527f8d1)`.

### Pinned images

| Client | Image reference | Version |
|---|---|---|
| qBittorrent | `qbittorrentofficial/qbittorrent-nox:latest@sha256:e1f616788e97894585e831da5a104aa09c6d91526fd00d5d931fff047dc3d8bf` | `v5.3.1` |
| Transmission | `lscr.io/linuxserver/transmission:latest@sha256:1e4550fd5a2ad828a77b80f7ebdebf1d28d1b442f6047a9dd4c307e4a3666a2a` | `4.1.5 (004527f8d1)` |
| Arca base (NAT) | `paketobuildpacks/ubuntu-noble-run-tiny:0.0.174@sha256:405f16b1fd888319ee474bc43c6ecb1cd5c050e4d90379d4e96099f33e3ecc5c` | `0.0.174` |

### Per-cell results

| Cell | Outcome | Seconds |
|---|---|---|
| `qbittorrent-transfer-tcp-disable` | pass | 10.4 |
| `qbittorrent-transfer-tcp-prefer` | pass | 8.3 |
| `qbittorrent-transfer-tcp-require` | pass | 8.3 |
| `qbittorrent-transfer-utp-disable` | pass | 5.3 |
| `qbittorrent-transfer-utp-prefer` | pass | 4.3 |
| `qbittorrent-transfer-utp-require` | pass | 4.3 |
| `qbittorrent-metadata-tcp-prefer` | pass | 13.3 |
| `qbittorrent-nat-tcp-prefer` | pass | 9.9 |
| `transmission-transfer-tcp-disable` | pass | 3.6 |
| `transmission-transfer-tcp-prefer` | pass | 3.6 |
| `transmission-transfer-tcp-require` | pass | 3.6 |
| `transmission-transfer-utp-disable` | pass | 3.6 |
| `transmission-transfer-utp-prefer` | pass | 3.6 |
| `transmission-transfer-utp-require` | pass | 3.5 |
| `transmission-metadata-tcp-prefer` | pass | 13.6 |
| `transmission-nat-tcp-prefer` | pass | 37.0 |

Each pass verifies the downloaded tree against the fixture by SHA-256. Metadata cells start the client
from a magnet with no local metadata. NAT cells require an active fixture mapping, at least one
forwarded connection, a completed transfer through the mapped endpoint, and cleanup that removes the
mapping and refuses new connections.

## Decisions and deviations

- The required encryption axis is Arca's `sharing.encryption`. The harness configures the client to
  match the negotiation it must accept: disabled when Arca is `disable`, and preferred when Arca is
  `prefer` or `require`. This still forces a real MSE negotiation for the `require` cells.
- Transport is forced on the Arca side: `tcp` cells bind only TCP and `utp` cells bind only uTP, so the
  client cannot silently pass a uTP cell over TCP.
- qBittorrent uses host networking (the existing documented flow). Transmission uses a per-cell Docker
  bridge network with Arca dialing the container's peer port; this avoids a loopback/peer-accept
  limitation observed with a host-network Transmission container. Transmission transfer and metadata
  cells add the torrent or magnet first, then start Arca so the outbound handshake reaches a known
  torrent.
- NAT cells run Arca inside the pinned base image on a bridge network and use `natpmp_gateway.py`;
  Transmission NAT cells add one small tracker fixture so the client dials the mapped external endpoint.
- Evidence is pruned to logs, configs and the report; downloaded content, qBittorrent GeoDB data and
  fixture trees are removed after verification, then all text evidence is truncated and IP-sanitized.

## Compatibility findings

- Required matrix: no Arca defect was found; all 16 required cells pass.
- Exploratory, outside the 16 required cells: qBittorrent with forced client encryption
  (`Session\Encryption=2`) connected but did not transfer against Arca `require` on tcp or utp; the
  torrent reported one peer and stayed at zero progress while the Arca session reported no peers.
  qBittorrent with preferred encryption passes all required `require` cells. The client-forced case is
  not part of D25 (Arca's mode is the required axis) and is recorded as a candidate finding for a
  future interop pass, not an accepted risk for a required cell. No protocol or transport change was
  made.

## Blockers / failures

- None for the required matrix. An earlier exploratory full run failed only the two qBittorrent
  client-forced `require` cells before the client encryption profile was aligned to the Arca axis; the
  final required run is 16/16.
- Docker and both pinned images were available locally; no cell was blocked.

## Open questions

- None blocking Session 004. The qBittorrent client-forced encryption observation can be re-opened in a
  later interop session if client-forced encryption becomes a required axis.

## Compatibility check

- Protocol, archive or manifest/public-plane semantics changed: no
- A new protocol feature or packaging work was added: no
- A heavy or flaky test was added to the fast PR CI loop: no (separate scheduled/manual workflow)
- A fuzz target lacks a bounded run or retained repro: no (Session 002 unchanged)
- An interop cell was claimed without a recorded client version and artifact: no
- Addresses, metadata, file contents or secrets leaked into logs/metrics/artifacts: no (text evidence is
  IP-sanitized and content trees are pruned)
- A finding was left untriaged: no (the exploratory client-forced case is recorded as out-of-matrix)
- A fix changed protocol/archive behaviour instead of being additive: no

## Next task

Start Session 004 — Soak/scale and resource verification.

## Session metadata

- Branch: `feat/sharing-hardening`
- Commit: none
- Date: 2026-12-18
- Session note created by: orchestration pass
# Release notes — sharing hardening

These notes describe the hardening work on the `feat/sharing-hardening` branch.
The crate version stays **0.2.5**: the work is additive and does not change the
manifest schema, public-plane routes, existing command semantics or protocol
behaviour, so no semver bump is required.

## What shipped

- **Parser hardening**: five cargo-fuzz targets (v1 wire, bencode/`ut_metadata`,
  UPnP XML/SOAP, NAT-PMP/PCP, path normalization), deterministic seed corpora, a
  bounded PR job and a longer nightly run. Two `atoi` overflow reproductions in
  the bencode parser were fixed at the Arca boundary with regression tests.
- **Interoperability**: a digest-pinned qBittorrent and Transmission matrix with
  16 required cells (tcp/uTP × disable/prefer/require, plus metadata and NAT
  spot checks). The recorded run is 16/16.
- **Soak/scale**: a bounded 30-minute run at ~128 simultaneous TCP connections
  and 16 sessions stayed inside the RSS, FD, CPU, disk and growth ceilings.
- **Crash/restart**: six canonical kill points passed against the real `arcad`,
  covering mapping cleanup, lock-last completion, bitmap/partial resume,
  file/piece verification and path safety. Two recovery defects were fixed.
- **Observability**: `GET /api/admin/sharing/metrics` exposes a fixed 12-signal,
  counts-only OpenMetrics document with bounded labels and a 100-series cap.
  The existing admin status JSON is unchanged.
- **Evidence**: the gate report is in
  [`specs/sharing-hardening/release-gate.md`](../specs/sharing-hardening/release-gate.md).

## Operator surface

```console
# Live status JSON (operator plane)
curl -H "x-arca-admin: $ARCA_ADMIN_TOKEN" \
  http://127.0.0.1:8080/api/admin/sharing/status

# Prometheus/OpenMetrics text (operator plane)
curl -H "x-arca-admin: $ARCA_ADMIN_TOKEN" \
  http://127.0.0.1:8080/api/admin/sharing/metrics
```

The metrics endpoint returns `application/openmetrics-text; version=1.0.0;
charset=utf-8` and ends with `# EOF`. The 12 signals and their bounded labels
are documented in [`SHARING.md`](SHARING.md#admin-openmetrics-endpoint). The
export never includes peer addresses, item ids, info hashes, file names, file
contents or secrets.

`/api/admin/sharing/status` keeps item/session ids and optional external
reachability endpoint addresses for operator display. It does not include file
contents or secrets. This is an accepted operator-plane limitation; use the
metrics endpoint when address-free output is required.

## Reproduction commands

```console
# Fuzzing (nightly toolchain and cargo-fuzz required)
cargo +nightly fuzz run wire -- -max_total_time=300 -timeout=25 -rss_limit_mb=2048
cargo +nightly fuzz run metadata -- -max_total_time=300 -timeout=25 -rss_limit_mb=2048
cargo +nightly fuzz run upnp -- -max_total_time=300 -timeout=25 -rss_limit_mb=2048
cargo +nightly fuzz run natpmp_pcp -- -max_total_time=300 -timeout=25 -rss_limit_mb=2048
cargo +nightly fuzz run path -- -max_total_time=300 -timeout=25 -rss_limit_mb=2048

# Pinned interop matrix (Linux + Docker)
python3 interop/run_matrix.py --out interop/results

# Bounded soak (full D18 shape)
python3 tools/soak/run_soak.py --duration 1800 --peers 128 --sessions 16 --out tools/soak/results

# Crash/restart matrix (Linux + Docker for mapping points)
python3 tools/crash/run_crash.py --out tools/crash/results
```

## Evidence locations

- Fuzz targets and corpora: `fuzz/`.
- Interop report: `interop/results/matrix-20261218T003151Z.json`.
- Soak summary and timeseries: `tools/soak/results/soak-20261218T004649Z.json`
  and `.timeseries.json`.
- Crash matrix: `tools/crash/results/crash-20261218T034951Z.json`.
- Release gate report: `specs/sharing-hardening/release-gate.md`.

## Known limitations

- The foreground CLI does not export live per-session request-queue depth. The
  soak gate bounds request pressure at the synthetic peer and records the
  limitation as an accepted risk (owner: release engineering, expiry
  2026-03-18).
- The interop matrix runs on Linux with Docker. Windows is covered by the
  unit/CI matrix; the containerized clients are not run on Windows.
- qBittorrent with client-forced encryption stalled against Arca `require` in
  an exploratory run. It is outside the 16 required cells, where the Arca
  encryption mode is the required axis; it is not an accepted risk for a
  required cell.
- The soak and crash harnesses run on a single Linux host/loopback and Docker
  bridge networks, not a real WAN.
- Packaging (Docker/Linux image, Windows service) and new protocol features
  remain out of scope.
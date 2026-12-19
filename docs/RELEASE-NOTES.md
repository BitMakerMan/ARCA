# Release notes — sharing hardening and platform packaging

These notes describe the hardening and Linux/Raspberry Pi packaging work on the
`release/linux-packaging` branch, open as pull request #12. The crate version
remains **0.2.5** in the tree; the release number is chosen at the gate in
[`RELEASE.md`](../RELEASE.md). The work keeps the manifest schema, public-plane
routes and protocol behaviour unchanged. The sharing opt-in path gains the
licence gate described below; download-only opt-in remains open.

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
- **Licence and redistribution guardrails**: `share enable` and the admin route
  evaluate the manifest `license`, `gated` and `redistributable` fields.
  `redistributable = false` is a hard block. Gated, conditional, unknown and
  undeclared items require a fingerprinted per-item acknowledgement on a LAN and
  are blocked in wide mode. The start path re-checks the policy before seeding;
  download-only opt-in is never refused. See
  [`SHARING.md`](SHARING.md#license-and-redistribution-policy).
- **Linux and Raspberry Pi packaging**: a systemd installer and uninstaller, a
  dedicated `arca` account, a hardened unit with a mount guard, an absolute-path
  configuration example, and `INSTALL-LINUX.md` covering ext4, `nofail`, LAN/TLS
  exposure, upgrades, backups and uninstall. The tag-driven release workflow
  builds Windows x86_64, Linux x86_64 and Linux aarch64, produces an installer
  bundle, per-asset SHA-256 files and `SHA256SUMS`, and creates a draft release
  for two-person review.
- **Evidence**: the gate report is in
  [`specs/sharing-hardening/release-gate.md`](../specs/sharing-hardening/release-gate.md);
  the final command-and-result record is in
  [`VALIDATION.md`](VALIDATION.md).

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

# Linux installer lifecycle (systemd and a disposable ext4 mount)
sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
systemctl is-active arcad
curl -fsS http://127.0.0.1:8080/health
sudo ./packaging/linux/uninstall.sh
```

## Evidence locations

- Fuzz targets and corpora: `fuzz/`.
- Interop report: `interop/results/matrix-20261218T003151Z.json`.
- Soak summary and timeseries: `tools/soak/results/soak-20261218T004649Z.json`
  and `.timeseries.json`.
- Crash matrix: `tools/crash/results/crash-20261218T034951Z.json`.
- Release gate report: `specs/sharing-hardening/release-gate.md`.
- Final Windows, Linux, aarch64 and sharing validation: `docs/VALIDATION.md`.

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
- A physical Raspberry Pi 4 with a 10 TB HDD, a power-loss test, a restore test
  and a 72-hour soak were not available. The systemd packaging is supported;
  Raspberry Pi hardware validation remains an open release gate.
- A Windows service installer, MSI/MSIX, Docker images, a second UI language and
  new protocol features remain out of scope for this release candidate.
- The security scope is the sharing stack and the supply chain, not a full
  external audit. Release assets are checksummed but not cryptographically
  signed.

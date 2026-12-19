# Validation record

This page records what was actually executed for the current release. It is
evidence, not a roadmap: commands, environment and results are kept together so
a claim can be checked. The release gates themselves are in
[RELEASE.md](../RELEASE.md).

- **Date:** 2026-12-19
- **Code:** `v0.2.6` release tree, validated on the pull-request head before merge
- **Version:** `0.2.6`
- **Branch:** `release/linux-packaging`, merged to `main` for the tag
- **CI:** [PR #12 checks](https://github.com/BitMakerMan/ARCA/pull/12/checks)
  on the pull-request head, all green
- **Documentation:** this record is part of the release tree; user-facing notes
  are in [RELEASE-NOTES.md](RELEASE-NOTES.md)

## Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 512 tests, `cargo deny`, web syntax, release build, live server smoke | Pass |
| Linux x86_64 (Ubuntu 24.04.1, WSL2, systemd 255) | Format, clippy, 512 tests, release build, shellcheck, live server smoke, installer/upgrade/uninstall, mount guard, systemd hardening | Pass |
| Linux aarch64 | CI cross build and native arm64 smoke on `ubuntu-24.04-arm` | Pass |
| Release assets | Local rehearsal of the zip, tar, installer bundle, per-asset `.sha256` and `SHA256SUMS` | Pass (layout and checksums) |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |
| Sharing stack | Fuzz in CI, pinned interop 16/16, soak smoke in CI, crash/restart 6/6 | Pass |
| Documentation | Relative-link resolution (36 tracked files, 137 links), CLI help review, platform-claims review | Pass |

The Raspberry Pi row is deliberately red: packaging is supported, hardware
validation is a release gate and is not claimed here.

## Windows

Environment: Windows 11 Home, Rust 1.100.1, x86_64-pc-windows-msvc.

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 512 passed |
| Supply chain | `cargo deny --locked check` | Pass (accepted advisories, see `deny.toml`) |
| Web syntax | `node --check src/web/app.js` | Pass |
| Release build | `cargo build --locked --release` | `arcad 0.2.6` |
| Live smoke | `arcad init`, then `arcad --config ... serve --bind 127.0.0.1:18082` | Pass |

The live smoke created an empty instance and verified:

- `GET /health` returned `status=ok`, `version=0.2.6`, `items=0`.
- `GET /api/catalog` returned an empty, well-formed catalog.
- `GET /` returned the embedded UI (`200`, about 320 KiB) with a
  `Content-Security-Policy` header.
- `GET /api/admin/sharing/status` reported `sharing.enabled=false` with zero
  opt-ins and zero sessions.

## Linux x86_64

Environment: WSL2 Ubuntu 24.04.1 LTS, systemd 255 (255.4-1ubuntu8.4), x86_64.
The repository was mounted from the Windows checkout; the Cargo target
directory was kept inside the Linux filesystem.

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 512 passed |
| Release build | `cargo build --locked --release` | `arcad 0.2.6` |
| Shell syntax | `bash -n build.sh packaging/linux/install.sh packaging/linux/uninstall.sh` | Pass |
| Shellcheck | `shellcheck -x build.sh packaging/linux/install.sh packaging/linux/uninstall.sh` | Pass |
| Live smoke | init plus `serve --bind 127.0.0.1:18081` | Pass |
| Dry run | `ARCA_DRY_RUN=1 ARCA_BINARY=... ./packaging/linux/install.sh` | Pass (rendered config and unit, wrote nothing) |
| Installer | `ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh` | Pass |
| Unit verification | `systemd-analyze verify /etc/systemd/system/arcad.service` | Pass |
| Sandbox score | `systemd-analyze security arcad.service` | 4.4 OK (systemd 255) |
| Upgrade | installer run a second time | Configuration SHA-256 unchanged |
| Mount guard | installed unit and installer with the ext4 disk unmounted | Unit `inactive`, `ConditionResult=no`; installer exit 1 |
| Uninstall | `./packaging/linux/uninstall.sh` | Binary and unit removed; config, state and archive kept |

The installer lifecycle used a fresh 2 GiB ext4 loop device mounted at
`/mnt/arca`. After install:

- `systemctl is-active arcad` returned `active`.
- `GET http://127.0.0.1:8080/health` returned `status=ok`, `version=0.2.6`.
- The unit ran as `User=arca`, `Group=arca`, `ProtectSystem=strict`,
  `NoNewPrivileges=yes`.
- `systemd-analyze verify` accepted the unit.
- Permissions were `640 root:arca` for `/etc/arca/arca.toml` and
  `/etc/arca/arca.env`, and `750 arca:arca` for `/var/lib/arca` and
  `/mnt/arca/archivio`.
- The mount guard failed closed with `error: /mnt/arca is not a mount point`
  and exit code 1; the installed unit showed `ActiveState=inactive` and
  `ConditionResult=no`.
- After remounting the same image, `systemctl start arcad` returned `active` and
  `/health` answered again.
- The second install stopped the service before replacing the binary, kept the
  configuration, restarted the service and passed the health check.
- The uninstaller removed the unit and binary and kept `/etc/arca/arca.toml`,
  `/var/lib/arca` and `/mnt/arca/archivio/manifest.json`.

The local WSL build needs glibc 2.39 because it is built on Ubuntu 24.04. That
is a property of a developer build, not of the release artifact: the release
workflow builds x86_64 on Ubuntu 22.04 and fails if the artifact requires glibc
above 2.36.

`node` is not installed in WSL, so the JavaScript syntax check runs on Windows;
the Linux run reports this explicitly instead of skipping silently.

## Release assets

The asset layout from `.github/workflows/release.yml` was rehearsed locally with
the Windows and Linux x86_64 binaries:

- `arcad-0.2.6-x86_64-unknown-linux-gnu.tar.gz` contains `arcad` at the archive
  root.
- `arca-install-0.2.6.tar.gz` contains `install.sh`, `uninstall.sh`,
  `arca.toml.example` and `systemd/arcad.service.in`.
- `arcad-0.2.6-x86_64-pc-windows-msvc.zip` contains `arcad.exe`.
- Each archive has a matching `.sha256` file, and a combined `SHA256SUMS`
  verifies all three with `sha256sum -c`.

This is a layout and checksum rehearsal, not a signature. The release assets
remain unsigned; signing is listed as an open item in `RELEASE.md` and
`SECURITY.md`.

## Linux aarch64 and Raspberry Pi

CI on the release line (PR #12 head):

- `aarch64 build`: `cross build --locked --release
  --target aarch64-unknown-linux-gnu`, then `readelf` confirms AArch64.
- `aarch64 native smoke`: the built artifact runs on an `ubuntu-24.04-arm`
  hosted runner and prints the expected version.

A local `cargo check --target aarch64-unknown-linux-gnu` on the Windows host was
not used as evidence because the host has no
`aarch64-linux-gnu-gcc`; the target build is exercised by CI instead.

No physical Raspberry Pi, 10 TB HDD, USB enclosure, power-loss run, restore run
or 72-hour soak was available. Those gates stay open in
[RELEASE.md](../RELEASE.md), and the documentation must not call the Pi
hardware-validated until they are recorded.

## Sharing and security checks

The 512 unique tests include 10 policy unit tests plus manager tests for
enable/start gating. They cover:

- a clear, non-gated licence is allowed on a LAN without an acknowledgement;
- `redistributable = false` is blocked even with an acknowledgement;
- gated, conditional, unknown and undeclared items need a matching
  acknowledgement;
- changing the licence or redistribution facts invalidates an old
  acknowledgement;
- wide mode blocks gated, unlicensed and conditional items;
- a missing manifest entry is unknown and needs an acknowledgement on a LAN;
- download-only opt-in and `auto` without complete files stay allowed;
- `auto` with complete files requires the acknowledgement;
- pickle-based file names produce a warning without changing the decision.

Local Docker runs on 2026-12-19 (Docker Desktop 4.37.1, engine 29.1.3,
privileged Ubuntu 24.04 container with Docker-in-Docker and `vfs` storage):

- **Interop matrix:** 16/16 required cells passed against qBittorrent `v5.3.1`
  (digest `sha256:e1f616788e97894585e831da5a104aa09c6d91526fd00d5d931fff047dc3d8bf`)
  and Transmission `4.1.5 (004527f8d1)` (digest
  `sha256:1e4550fd5a2ad828a77b80f7ebdebf1d28d1b442f6047a9dd4c307e4a3666a2a`),
  `arcad 0.2.6`. The machine-readable result is
  `interop/results/matrix-20261219T181848Z.json`.
- **Crash/restart:** 6/6 scenarios passed (`before-mapping`, `after-mapping`,
  `mid-download`, `after-pieces`, `during-lock-write`, `during-shutdown`),
  `arcad 0.2.6`. The result is
  `tools/crash/results/crash-20261219T180648Z.json`.

CI on the pull-request head is the [PR #12 check
suite](https://github.com/BitMakerMan/ARCA/pull/12/checks): Windows, Ubuntu,
aarch64 build, native arm64 smoke, five fuzz targets, supply chain, the pinned
client matrix, crash/restart and the soak smoke.

`cargo deny --locked check` reports no advisory, ban, licence or source
violation. The two accepted advisories (`ringbuf`, `chrono`) remain documented in
`SECURITY.md` and `deny.toml`.

## Not verified

These items are not covered by this record:

- physical Raspberry Pi 4, 10 TB disk, USB power and cooling;
- power loss and `fsck`, backup restore and a 72-hour soak;
- an external security audit (the review scope is the sharing stack and supply
  chain, not a full audit);
- cryptographic signing of tags or release assets;
- a Windows service installer, MSI/MSIX, official Docker images and a second UI
  language;
- the Trust layer and a public sharing network. Sharing remains opt-in, per-item
  and disabled by default.

## Reproduce

Windows:

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo deny --locked check
node --check src/web/app.js
cargo build --locked --release
.\target\release\arcad.exe --version
```

Linux (from a source checkout):

```console
cargo test --locked --all-targets
cargo build --locked --release
sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
systemctl is-active arcad
curl -fsS http://127.0.0.1:8080/health
sudo ./packaging/linux/uninstall.sh
```

The installer test also needs a mounted ext4 archive path. Do not run it against
production data; use a disposable VM or loop device.

Release asset layout (after a build):

```console
tar -tzf arcad-0.2.6-x86_64-unknown-linux-gnu.tar.gz
tar -tzf arca-install-0.2.6.tar.gz
sha256sum -c SHA256SUMS
```
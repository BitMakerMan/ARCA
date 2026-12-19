# Validation record

This page records what was actually executed for the current local release
candidate. It is evidence, not a roadmap: commands, environment and results are
kept together so a claim can be checked. The release gates themselves are in
[RELEASE.md](../RELEASE.md).

- **Date:** 2026-12-19
- **Code commit:** `671fa02bdd9aef071e814537d1545ccc3954201c`
- **Version:** `0.2.5` (the release number is still chosen at the release gate)
- **Branch:** `release/linux-packaging`, open as pull request #12
- **CI:** [run 50515389464](https://github.com/BitMakerMan/ARCA/actions/runs/50515389464)
  and the sharing workflows linked below, all green on this commit
- **Documentation:** this record is updated in pull request #12; documentation
  edits do not change the binary described here

## Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 512 tests, `cargo deny`, web syntax, release build, live server smoke | Pass |
| Linux x86_64 (Ubuntu 24.04.1, WSL2, systemd 255) | Format, clippy, 512 tests, release build, shellcheck, live server smoke, installer/upgrade/uninstall, mount guard, systemd hardening | Pass |
| Linux aarch64 | CI cross build and native arm64 smoke on `ubuntu-24.04-arm` | Pass |
| Release assets | Local rehearsal of the zip, tar, installer bundle, per-asset `.sha256` and `SHA256SUMS` | Pass (layout and checksums) |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |
| Sharing stack | Bounded fuzz, pinned interop, soak smoke, crash/restart matrices | Pass |
| Documentation | Relative-link resolution (37 files, 131 links), CLI help review, platform-claims review | Pass |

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
| Release build | `cargo build --locked --release` | `arcad 0.2.5` |
| Live smoke | `arcad init`, then `arcad --config ... serve --bind 127.0.0.1:18080` | Pass |

The live smoke created an empty instance and verified:

- `GET /health` returned `status=ok`, `version=0.2.5`, `items=0`.
- `GET /api/catalog` returned an empty, well-formed catalog.
- `GET /` returned the embedded UI (`200`, about 319 KiB) with a
  `Content-Security-Policy` header.
- `GET /api/admin/sharing/status` answered from loopback with zero opt-ins and
  zero sessions.

## Linux x86_64

Environment: WSL2 Ubuntu 24.04.1 LTS, systemd 255 (255.4-1ubuntu8.4), x86_64.
The repository was mounted from the Windows checkout; the Cargo target
directory was kept inside the Linux filesystem.

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 512 passed |
| Release build | `cargo build --locked --release` | `arcad 0.2.5` |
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
- `GET http://127.0.0.1:8080/health` returned `status=ok`, `version=0.2.5`.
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

- `arcad-0.2.5-x86_64-unknown-linux-gnu.tar.gz` contains `arcad` at the archive
  root.
- `arca-install-0.2.5.tar.gz` contains `install.sh`, `uninstall.sh`,
  `arca.toml.example` and `systemd/arcad.service.in`.
- `arcad-0.2.5-x86_64-pc-windows-msvc.zip` contains `arcad.exe`.
- Each archive has a matching `.sha256` file, and a combined `SHA256SUMS`
  verifies all three with `sha256sum -c`.

This is a layout and checksum rehearsal, not a signature. The release assets
remain unsigned; signing is listed as an open item in `RELEASE.md` and
`SECURITY.md`.

## Linux aarch64 and Raspberry Pi

CI on commit `671fa02`:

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

CI workflows on the same commit:

- [CI run 50515389464](https://github.com/BitMakerMan/ARCA/actions/runs/50515389464):
  10/10 jobs green, including Windows, Ubuntu, aarch64 build, native arm64
  smoke, five fuzz targets and supply chain.
- [Interop matrix 50515389428](https://github.com/BitMakerMan/ARCA/actions/runs/50515389428):
  green.
- [Crash recovery 50515389444](https://github.com/BitMakerMan/ARCA/actions/runs/50515389444):
  green.
- [Soak 50515389352](https://github.com/BitMakerMan/ARCA/actions/runs/50515389352):
  green.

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
- a Windows service installer, MSI/MSIX, Docker images and a second UI
  language;
- the final version number (`0.2.6` or `0.3.0`), which remains a joint
  maintainer decision.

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
tar -tzf arcad-0.2.5-x86_64-unknown-linux-gnu.tar.gz
tar -tzf arca-install-0.2.5.tar.gz
sha256sum -c SHA256SUMS
```
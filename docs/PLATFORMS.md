# Platform support

Arca is one codebase and one protected `main` branch for every supported
platform. A single tag builds the Windows, Linux x86_64 and Linux aarch64
artifacts from the same commit. Platform differences are handled at compile time
and in `packaging/`; there are no per-platform branches and no per-platform
version numbers.

## Support matrix

| Platform | Architecture | Status | Install path | Evidence |
|---|---|---|---|---|
| Windows 10/11 | x86_64 | Supported | Release zip; `arcad.exe` portable | CI on `windows-latest`; 512 tests; release build and live server smoke on 2026-12-19 ([VALIDATION](VALIDATION.md)) |
| Debian 12+ / Ubuntu 22.04+ | x86_64 | Supported | systemd installer | CI; installer, upgrade, mount-guard and uninstall lifecycle on Ubuntu 24.04.1 on 2026-12-19 ([VALIDATION](VALIDATION.md)) |
| Raspberry Pi OS 64-bit Bookworm+ (Pi 4 or newer) | aarch64 | Packaging supported; hardware validation pending | systemd installer | Cross build plus native arm64 `--version` smoke in CI; physical Pi gate open ([VALIDATION](VALIDATION.md)) |
| Other 64-bit Linux with systemd | x86_64 / aarch64 | Expected; not in the test matrix | systemd installer | Community reports only |
| Windows Server 2016+ | x86_64 | Expected; not in the test matrix | Portable executable | Not tested in CI |
| macOS | x86_64 / arm64 | Not supported | Build from source only (untested) | No CI, artifact or test matrix |
| 32-bit ARM (armv6 / armv7) | arm | Not supported by published builds | Build from source only (untested) | No artifact |
| Windows 7/8, 32-bit Windows | x86 | Not supported | None | Toolchain and binary target |
| Docker and containers | - | Not part of this release | - | No image is published |

Status meanings:

- **Supported**: the build, install path and documentation are covered by CI
  and at least one recorded end-to-end run. A regression is a release blocker.
- **Packaging supported**: artifacts and installers exist and build in CI, but
  the physical-hardware gate in [RELEASE.md](../RELEASE.md) is not recorded yet.
  Do not describe the platform as hardware-validated.
- **Expected**: should work, but it is outside the test matrix and carries no
  support promise.
- **Not supported**: no published artifact and no support commitment.

## Linux requirements

- 64-bit, systemd, glibc-based distribution.
- The released x86_64 binary requires glibc 2.35 or newer. The release workflow
  fails if either Linux artifact requires glibc above 2.36, so Debian 12 and
  Raspberry Pi OS Bookworm remain compatible. The aarch64 build uses an older
  cross sysroot. A binary built locally on a newer distribution can require a
  newer glibc; use a release asset or the pinned release job for deployment
  evidence.
- Alpine/musl and 32-bit userlands are not covered by the published builds.
- See [INSTALL-LINUX.md](INSTALL-LINUX.md) for the disk layout, mount guard,
  upgrade, backup and uninstall procedures.

## Raspberry Pi requirements

- Raspberry Pi 4 or newer for a 10 TB archive; 64-bit Raspberry Pi OS Bookworm
  or newer.
- A powered USB enclosure for a 3.5-inch disk, a reliable power supply and
  cooling. A UPS is strongly recommended.
- The same installer as Linux x86_64. The archive must be on a mounted ext4
  filesystem; the service refuses to start when the mount point is absent.
- Physical Pi validation, a power-loss test, a restore test and a 72-hour soak
  are release gates in [RELEASE.md](../RELEASE.md), not completed claims.

## Windows requirements

- Windows 10 or 11, x86_64. The executable uses the static CRT and has no
  Visual C++ Redistributable dependency.
- The supported path is the portable executable: download the release zip,
  verify its SHA-256, extract `arcad.exe` and run it. See the
  [README](../README.md#windows-double-click).
- There is no MSI, MSIX or Windows service installer in this release. The
  current status and the requirements for a future service installer are in
  [packaging/windows/README.md](../packaging/windows/README.md).

## One version, one tag

- The version is chosen once for the whole project and recorded in
  [RELEASE.md](../RELEASE.md).
- A tag `vX.Y.Z` produces the Windows, Linux x86_64 and Linux aarch64 assets
  from the same commit:

  ```text
  arcad-<version>-x86_64-unknown-linux-gnu.tar.gz
  arcad-<version>-aarch64-unknown-linux-gnu.tar.gz
  arcad-<version>-x86_64-pc-windows-msvc.zip
  arca-install-<version>.tar.gz
  ```

  Each asset has a `.sha256` file and `SHA256SUMS` covers all of them.
- A platform that is not ready is recorded as an accepted risk or a pending
  gate; it does not get its own version or branch.

## Branch and release policy

- `main` is the only stable branch and is protected. Every change arrives
  through a pull request.
- Feature and fix branches are short-lived.
- A `release/0.x` branch, if ever needed, is for maintenance and security
  backports. It is not a per-platform branch.
- The release workflow creates a draft GitHub release. Publication is manual and
  requires both maintainers, as described in `RELEASE.md`.
- Do not maintain a separate `main` for Windows, Linux or Raspberry Pi.
  Divergent branches duplicate security fixes, split the version history and
  make review harder. Platform-specific code belongs behind `cfg` gates and in
  `packaging/`.

## Adding or promoting a platform

1. Make the shared code compile for the target, using `cfg` gates only where
   the platform truly differs.
2. Add packaging under `packaging/<platform>/`; do not add a branch.
3. Add a CI job that builds the target. Run the artifact on native hardware or
   a native hosted runner; do not rely on QEMU for release smoke tests.
4. Add an installation guide and update this matrix.
5. Record the evidence required by the matching gate in `RELEASE.md`.
6. Keep the project version and the release assets shared.

## Evidence and gaps

- [RELEASE.md](../RELEASE.md): phases, gates, test matrix, risk register and
  sign-off checklist.
- [VALIDATION.md](VALIDATION.md): commands and results recorded on the current
  release candidate, including the exact gaps.
- [SECURITY.md](../SECURITY.md): threat model, residual risks and reporting.
- [INSTALL-LINUX.md](INSTALL-LINUX.md): Linux and Raspberry Pi operations.
- [packaging/windows/README.md](../packaging/windows/README.md): Windows
  packaging status and future service requirements.

This page describes what is supported, not a promise that every listed
combination has been tested under every workload. The release issue is the
authoritative record for a specific version.

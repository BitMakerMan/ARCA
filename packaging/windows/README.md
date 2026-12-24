# Windows packaging

The supported Windows distribution is the portable executable. There is no MSI,
MSIX or Windows service installer in this release. This directory records the
current layout and the requirements a future service installer must meet before
it can be advertised as an official install path.

## Current release path

- Asset: `arcad-<version>-x86_64-pc-windows-msvc.zip`.
- Verify the adjacent `.sha256` file or the combined `SHA256SUMS` before use:

  ```powershell
  Get-FileHash .\arcad-<version>-x86_64-pc-windows-msvc.zip -Algorithm SHA256
  ```

- Extract `arcad.exe` into an empty folder and run it. The binary is
  self-contained, uses the static CRT and does not need the Visual C++
  Redistributable.
- On first run the launcher creates `config\arca.toml`, `config\state\` and an
  empty `archivio\` next to the executable, then serves the interface. Keep the
  console window open while Arca runs.
- To place the archive on another disk, initialize with an explicit data
  directory:

  ```powershell
  .\arcad.exe init --config .\config\arca.toml --data-dir E:\arca-data
  ```

- To build the same binary locally, run `.\build.ps1`; the result is
  `target\release\arcad.exe`. The script uses `--locked`, like `build.sh`.
- Full usage is in the [README](../../README.md); configuration is documented in
  [docs/CONFIGURATION.md](../../docs/CONFIGURATION.md).

The portable path was validated on 2026-12-19 on Windows 11 x86_64: 512 tests,
a release build, an empty-start `init`, `/health`, `/api/catalog`, the embedded
UI with CSP, and the loopback admin sharing status. The 2026-12-23 re-release
smoke repeated the release build and live-server checks with 637 tests, the git
ZIP export and inline PDF headers. The exact commands and the remaining platform
gaps are in [docs/VALIDATION.md](../../docs/VALIDATION.md). Windows Server and a
service installer are not validated.

## Not implemented

- Windows service registration through the Service Control Manager, automatic
  start, recovery actions and stop/shutdown handling.
- A dedicated service account or virtual service account.
- MSI/MSIX packaging, upgrades and uninstall entries.
- Windows Event Log integration.
- ACL hardening of the configuration and state directories beyond the current
  user profile.
- Firewall rule creation for a LAN bind.
- Code signing of the executable or installer.

Do not publish NSSM, WinSW or a scheduled task as an official installation
method before it is designed, reviewed and tested. A wrapper adds a binary
dependency and a second lifecycle that the project does not currently verify.

## Requirements for a future service installer

Any implementation must cover at least:

1. **Identity**: run as a dedicated low-privilege account or a virtual service
   account. Never run as `LocalSystem` by default.
2. **Paths**: configuration, state and logs under
   `%ProgramData%\Arca\`, not under `Program Files`; the archive stays on the
   configured volume.
3. **Lifecycle**: idempotent install, start, stop, upgrade, rollback and
   uninstall. An upgrade preserves the configuration and never deletes archive
   files.
4. **Recovery**: explicit service recovery actions and a documented behaviour
   when the archive volume is missing. Equivalent to the Linux mount guard, the
   service must not write to an unmounted path.
5. **Logs**: Event Log or bounded rotating files, without tokens or provider
   credentials in messages.
6. **ACLs**: configuration and state readable only by administrators and the
   service account.
7. **Network**: loopback default; a LAN bind requires explicit opt-in, tokens
   and a firewall rule.
8. **Testing**: clean install, upgrade, rollback, uninstall preserving data,
   reboot, disk detached, and a long run on Windows 11 and a supported Windows
   Server. Record the results in `RELEASE.md`.
9. **Supply chain**: every external wrapper pinned and checksummed; the
   installer itself covered by the release checksums. Signing remains a separate
   gate.
10. **Documentation**: an installation guide, a security note and an entry in
    [docs/PLATFORMS.md](../../docs/PLATFORMS.md).

Until these are met, the portable executable remains the only supported Windows
path and a Windows service is listed as future work in `RELEASE.md`.

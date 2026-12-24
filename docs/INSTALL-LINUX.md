# Install Arca on Linux and Raspberry Pi

Arca runs as a single executable on 64-bit Linux and on Raspberry Pi OS
64-bit. This guide covers a systemd installation with a dedicated service
account and a large external disk. The Windows portable build remains
supported; see the main [README](../README.md).

The installer is explicit and auditable. It does not use `curl | bash`, it
never deletes archive files, and it keeps an existing configuration during an
upgrade. Read the script before running it with `sudo`.

## Supported platforms

| Platform | Status |
|---|---|
| Debian 12+ / Ubuntu 22.04+ x86_64, systemd | Supported |
| Raspberry Pi OS 64-bit Bookworm or newer (aarch64), systemd | Supported packaging; physical hardware validation pending |
| Other 64-bit Linux with systemd | Expected to work; not part of the test matrix |
| 32-bit ARM (armv7/armv6) | Not supported by the published build; build from source if you accept the limits |
| Windows | Separate portable `.exe` build |
| Docker | Not part of this installer |

The Raspberry Pi must run the **64-bit** operating system. A 32-bit userland
cannot address a 10 TB disk comfortably and is not covered by the release
artifacts.

## What the installer creates

| Path | Purpose |
|---|---|
| `/usr/local/bin/arcad` | Root-owned executable |
| `/etc/arca/arca.toml` | Configuration with tokens, mode `0640`, owner `root:arca` |
| `/etc/arca/arca.env` | Optional service environment, mode `0640` |
| `/var/lib/arca` | State, cache, jobs, credentials and the server lock |
| `/mnt/arca/archivio` | Default archive root on the data disk |
| `/etc/systemd/system/arcad.service` | Hardened systemd unit |
| user/group `arca` | Unprivileged service account |

The archive and the state directory are deliberately separate. Backups of the
configuration and state are small; the model files are large.

## Requirements

- 64-bit Linux with systemd.
- A glibc-based 64-bit distribution. The release workflow builds x86_64 on
  Ubuntu 22.04 (glibc 2.35) and fails if any artifact requires glibc above
  2.36; Debian 12 and Raspberry Pi OS Bookworm provide 2.36. The aarch64 build
  uses an older cross sysroot.
- `curl`, `tar`, `sha256sum`, `install`, `useradd`, `groupadd`, `runuser`,
  `findmnt`, `mountpoint` and `stat`. These are present on a normal
  Debian/Raspberry Pi OS installation.
- Rust only when building from source. Released binaries do not need Rust.
- A powered USB enclosure for a 3.5-inch hard disk. Do not power a 10 TB
  3.5-inch drive from the Raspberry Pi USB port.
- A reliable power supply and cooling. An unexpected power loss is the most
  common cause of filesystem damage on a small server.

## 1. Prepare the data disk

> These commands destroy the selected disk. Confirm the device name with
> `lsblk` and, when available, the serial number. Never guess between
> `/dev/sda` and `/dev/sdb`.

```console
lsblk -o NAME,SIZE,TYPE,MODEL,SERIAL,TRAN
sudo apt install --no-install-recommends parted
sudo parted /dev/sdX --script mklabel gpt
sudo parted /dev/sdX --script mkpart primary ext4 1MiB 100%
sudo mkfs.ext4 -m 0 -L arca /dev/sdX1
```

`-m 0` removes the 5% root reserve. That is appropriate for a dedicated data
disk, not for the operating-system disk. Keep the filesystem **ext4**: NTFS and
exFAT do not provide the Unix permissions, case behaviour and atomic rename
semantics Arca expects.

Mount it by UUID:

```console
sudo mkdir -p /mnt/arca
sudo blkid -s UUID -o value /dev/sdX1
```

Add one line to `/etc/fstab`, replacing the UUID:

```fstab
UUID=xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx /mnt/arca ext4 defaults,nofail,x-systemd.device-timeout=30s,noatime 0 2
```

Then:

```console
sudo systemctl daemon-reload
sudo mount -a
findmnt /mnt/arca
```

`nofail` lets the machine boot when the disk is disconnected. It does **not**
let Arca start without the disk: the service unit contains a mount-point guard
and refuses to start, so the empty mount directory cannot receive data that the
real mount would later hide.

Do not place the archive on the root filesystem unless you explicitly disable
the guard; a full root filesystem can make the whole server unusable.

## 2. Install Arca

### From a source checkout

```console
git clone https://github.com/arca-localhub/ARCA.git
cd ARCA
./build.sh
sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
```

For a LAN server, generate tokens automatically and bind to the LAN:

```console
sudo ARCA_BINARY=target/release/arcad \
  ARCA_BIND=0.0.0.0:8080 \
  ./packaging/linux/install.sh
```

The installer prints newly generated runner and admin tokens **once**. Store
them in a password manager. They are also written to
`/etc/arca/arca.toml`, which is readable only by `root` and the `arca` group.

### From a published release

Download the installer bundle and its checksum from the GitHub Releases page,
verify the checksum, extract it, and run the installer. The installer downloads
the matching `arcad` binary for `x86_64` or `aarch64` and verifies its
`.sha256` file before replacing anything.

```console
# Replace X.Y.Z with the release shown on the Releases page.
VERSION=vX.Y.Z
curl -fSLO "https://github.com/arca-localhub/ARCA/releases/download/$VERSION/arca-install-${VERSION#v}.tar.gz"
curl -fSLO "https://github.com/arca-localhub/ARCA/releases/download/$VERSION/arca-install-${VERSION#v}.tar.gz.sha256"
sha256sum -c "arca-install-${VERSION#v}.tar.gz.sha256"
tar -xzf "arca-install-${VERSION#v}.tar.gz"
cd "arca-install-${VERSION#v}"
sudo ARCA_VERSION="$VERSION" ./install.sh
```

Use the version that actually exists. Arca 0.7.1 is the current release and
includes this installer bundle and the Linux x86_64/aarch64 assets. For a
private repository, build from source and pass `ARCA_BINARY` instead.

### Review before writing

A dry run prints the configuration and the rendered unit without writing
anything:

```console
ARCA_DRY_RUN=1 ARCA_BINARY=target/release/arcad \
  ./packaging/linux/install.sh
```

### Installer options

All options are environment variables:

| Variable | Default | Meaning |
|---|---|---|
| `ARCA_BINARY` | empty | Local binary to install. When empty, download a release. |
| `ARCA_VERSION` | latest release | Release tag, with or without the leading `v`. |
| `ARCA_SHA256` | empty | Expected SHA-256 when installing a local binary. |
| `ARCA_BIND` | `127.0.0.1:8080` | Listen address. Use `0.0.0.0:8080` for the LAN. |
| `ARCA_RUNNER_TOKEN` | generated for LAN | Public/runner token. |
| `ARCA_ADMIN_TOKEN` | generated for LAN | Admin token. Keep it separate from the runner token. |
| `ARCA_HF_TOKEN` | empty | Hugging Face token for gated repositories. |
| `ARCA_DATA_DIR` | `/mnt/arca/archivio` | Archive root. |
| `ARCA_STATE_DIR` | `/var/lib/arca` | State and cache directory. |
| `ARCA_MOUNT_POINT` | auto | Mount point that must be mounted before the service starts. Set it explicitly for paths outside `/mnt` and `/media`. |
| `ARCA_ALLOW_UNMOUNTED` | `0` | Test-only bypass of the mount guard. Never use it in production. |
| `ARCA_USER` / `ARCA_GROUP` | `arca` | Service account. |
| `ARCA_SERVICE` | `arcad` | systemd service name. |
| `ARCA_START` | `1` | Start the service after installation. |
| `ARCA_HEALTH_SECS` | `30` | How long to wait for `/health` after a start or upgrade. |
| `ARCA_NO_SYSTEMD` | `0` | Install files without a unit, for containers or tests. |
| `ARCA_DOWNLOAD_JOBS` | `4` | Parallel downloads per item, 1-32. |
| `ARCA_RESERVE_GB` | `50` | Free space kept on the archive volume. |

The default bind is loopback-only. On loopback the admin console needs no token,
which is convenient for a single-user machine. For a LAN bind the installer
generates two independent random tokens and writes them to the configuration.
Review the security section before exposing the service.

## 3. Verify the service

```console
systemctl status arcad
journalctl -u arcad -n 50 --no-pager
curl -fsS http://127.0.0.1:8080/health
sudo -u arca /usr/local/bin/arcad --config /etc/arca/arca.toml info
```

Open the web interface at the printed URL. The admin console is the same UI
with admin authentication; the public catalog remains read-only.

Check the mount guard deliberately, on a test machine:

```console
sudo systemctl stop arcad
sudo umount /mnt/arca
sudo systemctl start arcad
systemctl is-active arcad       # must print "inactive"
systemctl show arcad -p ConditionResult   # must report the unmet mount condition
sudo mount /mnt/arca
sudo systemctl start arcad
systemctl is-active arcad       # must print "active"
```

A `systemctl start` call can return success while the condition is unmet; always
check `is-active` and `ConditionResult`, not only the exit code.

If the guard is missing from the unit, the installer was run with
`ARCA_ALLOW_UNMOUNTED=1` or `ARCA_MOUNT_POINT=/`. Re-run it without those
overrides before trusting the installation.

Inspect the sandboxing score and the effective paths:

```console
systemd-analyze security arcad
systemctl cat arcad
```

## 4. Add content

Arca starts empty. Add models, datasets and software through the admin console
or the CLI. The two supported paths are:

- download from Hugging Face with the native engine;
- import or adopt a folder that already contains the files.

Examples:

```console
sudo -u arca /usr/local/bin/arcad --config /etc/arca/arca.toml \
  plan --tier core
sudo -u arca /usr/local/bin/arcad --config /etc/arca/arca.toml \
  download --tier core
```

The public site is read-only. See [CLI.md](CLI.md) for import modes,
[CONFIGURATION.md](CONFIGURATION.md) for the full TOML reference and
[API.md](API.md) for HTTP access.

## 5. Raspberry Pi notes

- Use Raspberry Pi OS **64-bit** (Bookworm or newer) and a Pi 4 or newer for a
  10 TB archive. A Pi Zero or an early Pi is not a realistic server for this
  workload.
- Use a powered USB 3.0 enclosure. A 3.5-inch drive needs a 12 V supply; the Pi
  cannot provide it.
- Use the official power supply or a better one. Undervoltage causes USB
  resets, filesystem errors and corrupted downloads.
- Add a heatsink or fan. Sustained hashing and downloads heat the SoC.
- A UPS is strongly recommended. ext4 survives power loss better than most
  alternatives, but it is not a substitute for a UPS.
- Keep the disk cool and check it regularly:

  ```console
  sudo apt install --no-install-recommends smartmontools
  sudo smartctl -a /dev/sdX
  sudo journalctl -k -g 'usb|sd|ext4'
  ```

- Avoid aggressive spin-down if the archive is used interactively. Repeated
  spin-up cycles are hard on drives. If you use `hdparm`, test it and monitor
  the drive temperature and SMART attributes.
- The first index of a large archive reads metadata, not every model file.
  A full `verify --hash` reads all data and can take many hours on a Pi; run it
  during a quiet period.

## 6. LAN, TLS and tokens

Arca serves plain HTTP. The runner token and admin token travel in headers (or,
for convenience, a query string). On a trusted LAN that may be acceptable; on
Wi-Fi, guest networks, or anything reachable from the Internet it is not.

Recommended deployment:

1. Bind Arca to loopback: `ARCA_BIND=127.0.0.1:8080`.
2. Put a TLS-terminating reverse proxy on the same machine, for example Caddy.
3. Expose only the proxy port on the LAN.
4. Set an admin token even behind the proxy. The tokenless admin path is
   intended for loopback only.
5. Do not forward the admin routes to the Internet.

A minimal Caddy site:

```caddyfile
arca.example.lan {
    reverse_proxy 127.0.0.1:8080
}
```

If you bind directly to `0.0.0.0:8080`, restrict the port with the host
firewall and keep the service on a trusted network. Never port-forward Arca
directly from the Internet. See [SECURITY.md](../SECURITY.md) for the threat
model and residual risks.

Sharing is **opt-in and disabled by default**. The installer writes a commented
`[sharing]` block and starts no sharing runtime. Read [SHARING.md](SHARING.md)
before enabling it.

## 7. Upgrade

Back up the configuration, state and archive metadata first (see below). Then:

```console
cd ARCA
git pull --ff-only
./build.sh
sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
```

The installer:

1. stops the service if it is running;
2. verifies the new binary (checksum when `ARCA_SHA256` is set);
3. replaces `/usr/local/bin/arcad` atomically;
4. keeps an existing `/etc/arca/arca.toml` unchanged;
5. reinstalls the unit and restarts the service;
6. runs a local health check.

For a released binary, run the installer bundle with the new
`ARCA_VERSION`. To roll back, keep the previous binary before upgrading:

```console
sudo cp -a /usr/local/bin/arcad /usr/local/bin/arcad.previous
```

Then stop the service, copy the previous binary back, and start it. Do not roll
back the archive metadata with an older binary unless the release notes say the
formats are compatible.

## 8. Backup and restore

The archive is large; the metadata is small and irreplaceable. Stop the service
for a consistent copy:

```console
sudo systemctl stop arcad
sudo tar -C /etc -czf /var/backups/arca-config-$(date +%F).tar.gz arca
sudo tar -C /var/lib -czf /var/backups/arca-state-$(date +%F).tar.gz arca
sudo tar -C /mnt/arca/archivio -czf /var/backups/arca-meta-$(date +%F).tar.gz \
  manifest.json 00_meta
sudo systemctl start arcad
```

Keep at least one copy off the machine and test a restore. A model file can be
downloaded again; a lock, manifest and provenance record cannot be
reconstructed exactly. Protect backups: the configuration and state can contain
tokens and provider credentials.

For a filesystem-level backup of the data disk, use a snapshot or a cold copy;
do not copy a live ext4 filesystem with `cp -a` and expect a consistent result.

## 9. Uninstall

If you installed from the published bundle, run the uninstaller from the
extracted bundle directory:

```console
cd arca-install-X.Y.Z
sudo ./uninstall.sh
```

From a source checkout, use the script under `packaging/linux/`:

```console
sudo ./packaging/linux/uninstall.sh
```

This stops and disables the service and removes the binary and unit. It keeps
the configuration, state and archive by default. Explicitly opt in to removing
the small files by adding the variables to the command for your layout, for
example from the bundle:

```console
sudo env ARCA_PURGE_CONFIG=1 ARCA_PURGE_STATE=1 ./uninstall.sh
```

The archive is never removed. The service account is not removed
automatically; the script prints the manual commands. Do not delete the archive
until you have a verified backup and no other Arca instance uses it.

## 10. Troubleshooting

### The service refuses to start

Check the mount guard first:

```console
findmnt /mnt/arca
systemctl status arcad
journalctl -u arcad -n 100 --no-pager
```

If the disk is not mounted, mount it; do not create files in the empty mount
directory. If the unit was installed with `ARCA_ALLOW_UNMOUNTED=1`, reinstall
without it.

### `address already in use`

Another process uses the port. Find it with `ss -ltnp` and stop it, or choose a
different `ARCA_BIND`. The explicit `serve` command fails instead of silently
choosing another port; the no-argument Windows launcher has a different
behaviour.

### `permission denied` on the archive

The service runs as `arca`. The archive and its writable directories must be
owned by that user:

```console
sudo chown -R arca:arca /mnt/arca/archivio
```

Do not run Arca as root to work around permissions. Fix ownership instead. If
the volume is intentionally read-only, set `read_only = true` in the TOML and
use filesystem permissions as a second layer.

### The configuration is rejected

Validate it without starting the server:

```console
sudo -u arca /usr/local/bin/arcad --config /etc/arca/arca.toml info
```

Common causes: a relative path that resolves somewhere unexpected, a volume
root that does not exist, a duplicate volume id, a port below 1024, or a
sharing setting outside its allowed range. See [CONFIGURATION.md](CONFIGURATION.md).

### The disk disappears or the service reports I/O errors

Check the kernel log and SMART data, then replace cables or the enclosure before
trusting the disk:

```console
sudo journalctl -k -n 200 --no-pager
sudo smartctl -a /dev/sdX
```

Do not run `fsck` on a mounted filesystem. Stop Arca, unmount the disk, run
`fsck` on the unmounted device, then mount it again.

### 32-bit ARM is rejected

The published aarch64 binary does not run on a 32-bit userland. Install the
64-bit Raspberry Pi OS, or build from source for your target and accept that it
is outside the release matrix.

## Validation status

The release gate and the exact test matrix are recorded in
[RELEASE.md](../RELEASE.md). On 2026-12-19 the installer, upgrade, mount guard
and uninstaller were exercised on Ubuntu 24.04.1 under WSL2 (systemd 255) with a
loop-mounted ext4 disk: the service passed `/health`, `systemd-analyze verify`
accepted the unit, the mount guard failed closed with `ConditionResult=no`, and
uninstall preserved configuration, state and archive. The commands and results
are in [VALIDATION.md](VALIDATION.md).

The aarch64 artifact is built in CI and the packaged binary runs `--version` on
a native arm64 runner. A real Raspberry Pi with a 10 TB HDD, a power-loss test,
a restore test and a 72-hour soak are release gates, not assumptions. Until
those runs are recorded, treat Raspberry Pi deployment as supported packaging
with pending hardware evidence, and keep backups.

## See also

- [PLATFORMS.md](PLATFORMS.md) - official support matrix and pending gates
- [RELEASE.md](../RELEASE.md) - release phases, gates and checklist
- [CONFIGURATION.md](CONFIGURATION.md) - TOML reference and operations
- [SECURITY.md](../SECURITY.md) - security model and residual risks
- [SHARING.md](SHARING.md) - opt-in sharing
- [README.md](../README.md) - overview and Windows quick start

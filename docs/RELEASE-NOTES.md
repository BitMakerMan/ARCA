# Release notes

> **WIP preview.** Arca 0.7.x is pre-1.0 and not production-ready. P2P sharing
> is experimental: keep it off until further notice.

> **Historical note (2026-12-24).** Notes for versions before 0.7.0 are kept as
> history. Their GitHub releases, assets and tags were withdrawn; those binaries
> are no longer distributed. 0.7.0 is the latest published release before 0.7.1.

## Arca 0.7.1

Arca 0.7.1 is a maintenance release. The project moved from `BitMakerMan/ARCA`
to `arca-localhub/ARCA`; this release updates the repository addresses used by
the documentation, the Linux installer, the systemd unit and the manual update
check. It adds no features and leaves the archive, manifest, lock, job and
public wire contracts unchanged.

### Upgrade from 0.7.0

The 0.7.0 update check hardcodes the old repository address. After the transfer
it can fail or keep returning a cached result, so do not rely on it for this
transition. Install 0.7.1 manually from
<https://github.com/arca-localhub/ARCA/releases/latest>, verify the `.sha256`
sidecar, replace the binary and restart the service. The update check in 0.7.1
uses the new address and works again afterwards.

### Install

Linux and Raspberry Pi: download `arca-install-0.7.1.tar.gz` and its `.sha256`
sidecar, verify it, extract it and run:

```console
sha256sum -c arca-install-0.7.1.tar.gz.sha256
tar -xzf arca-install-0.7.1.tar.gz
cd arca-install-0.7.1
sudo ARCA_VERSION=v0.7.1 ./install.sh
```

Windows: download `arcad-0.7.1-x86_64-pc-windows-msvc.zip`, verify it against
the `.sha256` sidecar, extract `arcad.exe` and run it.

### Verify

Linux and macOS: `sha256sum -c <asset>.sha256`. Windows PowerShell:
`Get-FileHash .\<asset> -Algorithm SHA256`.

### Known limitations

Arca is pre-1.0 and not production-ready. Peer-to-peer sharing remains
experimental and must stay off. Release assets are checksummed but unsigned and
have not been externally audited. The physical Raspberry Pi, 10 TB disk,
power-loss, restore and 72-hour soak gates remain open.

## Unreleased — trust-layer hardening (Sessions 001–007)

> In-progress work on the trust layer. The staged D39 gate decision opens
> `lan_trusted` for explicit trusted static/private LAN pilots; strict/wide
> untrusted-peer release support remains closed pending the named gates in
> `specs/trust-layer/release-gate.md`. P2P sharing remains experimental and off
> by default; no external security audit is claimed.

- **Launch gate and inert startup**: sharing stays disabled by default with
  `trust.mode = "local_only"`; wide mode and public DNS-seed/DHT discovery are
  rejected in configuration and runtime start paths, while static/private LAN
  peers remain the pilot path.
- **Global sharing bounds**: additive `global_max_connections` (default 128) and
  `global_connection_rate_per_sec` (default 64) cap concurrent connections and
  new connection attempts/accepts across all sessions and metadata downloads;
  per-session bounds remain.
- **Exposure contract**: Arca remains plain-HTTP/trusted-LAN by default. Any
  non-loopback or wide exposure requires a TLS-terminating/authenticating
  reverse proxy or firewall and must keep `/api/admin/*` off untrusted networks.
  See `docs/SHARING.md`.
- **Discovery observability**: counts-only discovery counters (lookups, seed/
  DHT/PEX endpoints, failures, fallbacks, timeouts, caps, PEX drops, announce
  outcomes, duration) are exposed in admin status JSON and as 14 additional
  fixed OpenMetrics signals (26 total) with the existing whitelist and
  100-series cap; no addresses, item ids, hashes or secrets.
- **Session-gated DHT announce**: live DHT announce is wired only for seed
  sessions with a trusted/verified item, explicit `sharing.mode = "wide"` plus
  `trust.mode = "strict"`, a real bound listener port and an additive
  `sharing.discovery.dht.announce_interval_secs` cooldown (default `900`,
  clamped `60..=86400`). `lan`, download-only sessions, startup, metadata
  lookups, missing/zero ports and unsigned/untrusted/unverified/quarantined/
  trust-denied items never announce; logs/counters carry static labels only.
- **Seed operator readiness**: `docs/DISCOVERY.md` and `docs/SHARING.md`
  document the seed contract/runbook (authoritative DNS `A`/`AAAA`/TXT `v1`,
  TTL/refresh rotation, liveness removal, global/private scope, no
  keys/tokens/secret leakage, private LAN pilot vs wide mode, fallback to
  static peers/`dht.bootstrap`/empty set, PEX only after the first connection).
  No production seed server or crawler is implemented; that remains a separate
  future spec.
- **Dependency advisory triage**: `cargo-audit 0.23.0` scanned `Cargo.lock` on
  2026-12-24 (RustSec DB 1691 advisories). `rsa 0.9.10`'s RUSTSEC-2023-0071 was
  fixed by upgrading to `rsa 0.10.0`; `ringbuf 0.4.8` (RUSTSEC-2026-0293 via
  `librqbit-utp 0.7.0`, `u8` elements whose `Drop` cannot panic) and the
  unmaintained `chrono 0.4.46` warning are recorded as time-boxed accepted risks
  in `deny.toml` with expiry `2027-03-24`. `cargo deny --locked check` passes.

- **Trust status, admin controls and docs**: additive per-item trust status
  (`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`,
  `quarantined`) with publisher key id, content root and live `checked_at`
  (not persisted) is exposed in the CLI, item API, admin trust view and web UI
  (EN/IT). Added audited admin re-verify (`POST /api/admin/trust/verify`) and
  sign (`POST /api/admin/trust/sign`; verifies files/content root, writes only
  the sidecar, never lock/manifest, never returns the private key). `RELEASE.md`
  Phase 2 wording now names RSA-4096 RSA-PSS/SHA-256 (D5/D25) and records the
  remaining external release conditions. Evidence and accepted risks are in
  `specs/trust-layer/release-gate.md`; `lan_trusted` is opened for the explicit
  trusted static/private LAN pilot, while strict/wide support remains gated and
  not release-supported (no production seed server, external audit, Windows CI
  observation or git hardening review in this program).

## Arca 0.7.0

Arca 0.7.0 connects the archive to Ollama. A complete Ollama bundle can be
pulled into a local store with the new `arcad runner pull` client, or served
read-only to a stock OCI client through `/v2`; the admin console gains a manual
update check. The manifest, lock, job and public wire contracts are unchanged.

### Runner pull

`arcad runner pull arca://<item>[:<tag>]` reads the public read-only API,
verifies the exact manifest and every config and layer SHA-256 against the lock,
and writes the bundle into a local Ollama store. Blobs are written before the
manifest, blobs already present are reused, and an interrupted layer resumes
with a `Range` request. `--dry-run` prints the plan, `--json` prints a
machine-readable report, `--verify` re-hashes existing blobs, and
`--models-dir`, `--name` and `--tag` control the destination. Only the current
release is pullable. See `docs/RUNNER.md`.

### Read-only OCI `/v2`

Stock OCI clients can read complete Ollama bundles for the current release.
`GET /v2/` is anonymous. Manifest `GET`/`HEAD` by tag or digest returns the
archived bytes with `Docker-Content-Digest`; blob `GET`/`HEAD` supports
`Range`/`206` and only serves files referenced by the manifest. A configured
runner token still protects manifests and blobs; Ollama 0.40.25 has no static
token option, so token-protected instances use `arcad runner pull` or a reverse
proxy. See `docs/OCI.md`.

### Update check

The admin console can ask the server for the latest published GitHub release,
compare it semantically with the running `arcad`, and show an admin-only banner
and an **Updates** card under **Settings > Advanced**. The card links to the
release page, the matching archive, its SHA-256 sidecar and `SHA256SUMS`, and
documents the manual upgrade steps. Results are cached for 24 hours in
`state/update.json` with ETag support, and an offline check keeps the last known
result. Arca never downloads, replaces or runs the binary: release assets are
checksummed but unsigned.

### Fixes

- Every route that serves archived bytes applies the sandbox CSP in
  `serve_item_path()`, including the Hugging Face-compatible `/{repo}/resolve/...`
  and `/datasets/{repo}/resolve/...` forms. GET, HEAD and Range keep their
  status, bytes and headers for HTML, SVG and PDF.
- One completed item shows the singular Italian status "Completato"; the plural
  filter label stays "Completi".
- Every CI action is pinned to a full commit SHA with the version in a comment,
  and a regression test rejects tags or branches.

### Upgrade

Replace the binary and restart. Configuration, manifest, lock and job files are
compatible with 0.6.0. The runner writes only the selected local Ollama store,
`/v2` is read-only, and neither starts a new inbound service; peer-to-peer
sharing remains off by default.

## Arca 0.6.0

Arca 0.6.0 consolidates configuration in the admin console. **Settings** is now
one area with sub-pages for Access & security, Hugging Face, Download engine,
AI providers, Sharing, Documentation and Advanced. The old **Engines** tab is
replaced by **Settings > AI providers**; **Sharing** remains the live-session
view. The manifest, lock, job and sharing wire contracts are unchanged.

### WIP re-release (2026-12-24)

The 2026-12-20 assets were withdrawn. This re-release is built from the current
`main` and keeps version `0.6.0`; the manifest, lock and job formats are
unchanged.

- **WIP status.** The UI shows a persistent work-in-progress banner, and
  `README.md`, `RELEASE.md` and these notes say that Arca is pre-1.0 and not
  production-ready.
- **P2P is experimental.** The Sharing tab, Settings > Sharing and the sharing
  documentation say to keep peer-to-peer sharing off until further notice.
  Nothing starts without the global switch, an item opt-in and a session.
- **ZIP export for git items.** Complete `kind = "git"` items expose
  `GET /zip/{id}` and a **ZIP** action on the catalog card and in the detail
  panel. The archive is built from the lock's file list with safe-path and size
  checks and cached under `state/zips/<id>/<revision>.zip`. Other kinds are
  downloaded file by file.
- **Read PDFs in place.** PDFs are served with `Content-Disposition: inline` and
  open in a new tab from the file list, with a PDF badge.
- **Search descriptions and topics.** Catalog search requires every
  whitespace-separated word, ignores accents, and covers type, revision,
  hardware and the published documentation as well as the manifest fields. It
  runs in the browser over catalog metadata and docs; file contents are not
  indexed.
- **Dependency security.** `serde_bencode` is updated to `0.2.5` and `zip` to
  `9.10.1` to close the recorded RUSTSEC advisories; `cargo deny check` passes.

### What shipped

- **One Settings area.** Access & security edits the bind address, runner token
  and admin token. Changes validate the complete TOML, write a timestamped
  backup, keep comments and unrelated sections, use a base SHA-256, and replace
  the file atomically. A restart is requested because the listener reads these
  values at startup.
- **Hugging Face from the UI.** Endpoint, token and token variable are stored in
  `state/control.json`. The token is write-only: the API returns `*_set` and
  `*_source`, never the value. A test button checks the endpoint and resolves a
  small public repo. Precedence is Settings token, TOML token, token variable,
  then `HUGGING_FACE_HUB_TOKEN`.
- **One engine configuration.** The console engine settings (reserve, parallel
  downloads) now initialize from `arca.toml`, and the CLI reads
  `state/control.json` unless a flag overrides it. Admin plan previews use the
  same Hugging Face endpoint and token as downloads.
- **Structured sharing.** Common `[sharing]` keys have a form under
  **Settings > Sharing**; the raw block, discovery and reachability stay under
  **Advanced**. Both paths keep sub-tables and comments, validate the whole
  file, write a backup and require a restart.
- **Visible Advanced section.** Refresh interval, cache path, redacted
  `arca.toml`, recent backups and the raw `[sharing]` editor are visible in a
  collapsible, documented page. Bootstrap and recovery remain file/CLI
  operations so a bad bind or token can be fixed from the shell.
- **Setup checklist.** **Overview** starts with volume, optional Hugging Face
  token, engine/provider, optional sharing and first import, each linking to
  the relevant page.

### Compatibility

- Existing `arca.toml` and `state/control.json` files load unchanged; missing
  Hugging Face fields default to empty and fall back to the previous behavior.
- `GET/PUT /api/admin/control` keeps its masking rules: `***` preserves a saved
  secret. New settings endpoints are additive.
- `GET /zip/{id}` is additive and read-only; existing `/files` downloads keep
  their Range, ETag and header contract. PDF responses gain
  `Content-Disposition: inline`.
- No archive, manifest, lock or public API format changed.

## Arca 0.5.0

Arca 0.5.0 reorganizes the admin console around the real archive workflow and
turns **Volumes** into a capacity and composition view. The release adds a
public catalog filter by volume, a job status filter with counts, and folds
external sources and local scans into **Import**. The manifest, lock and public
wire contracts are unchanged.

The release was validated on 2026-12-20 with an isolated Windows instance and a
real Chrome run. It does not claim Raspberry Pi hardware validation, an external
security audit, or cryptographic signing. See [Known limitations](#known-limitations)
and the command record in [`VALIDATION.md`](VALIDATION.md).

## What shipped

### Workflow navigation

The admin tabs now follow the order of the work instead of the order in which
the features were added:

1. **Overview** — store, engine and active work, with workflow shortcuts.
2. **Volumes** — capacity, composition and management.
3. **Add & download** — the guided path for new items.
4. **Import** — local imports, external sources and read-only scans.
5. **Plan & operations** — tier/kind/category or ID selection, budget and space.
6. **Jobs** — live queue, filtered history and new downloads.

Sharing, Engines and Manifest editor form the configuration group; Docs &
proposals close the reference group. The old `sources` tab is folded into
**Import**, and every link or shortcut that pointed to it now opens Import.

### Volume analytics and management

- Each volume reports `archive_bytes` (logical size of complete items),
  `planned_bytes` (size of incomplete items) and a per-kind split, all computed
  server-side from the same index that serves the catalog.
- The tab shows storage totals, a global doughnut by type, a stacked capacity
  bar per volume (archive, other data, free) and a per-volume doughnut with a
  legend. Volumes that share a filesystem report their own capacity instead of
  being summed, so the UI never double-counts a disk.
- A volume detail dialog adds capacity, composition and the ten largest items.
- Management actions open the catalog filtered to that volume, plan for the
  volume, add an item, or switch the volume between writable and read-only.
- Adding, adopting or changing a volume still edits `arca.toml` with a backup
  and a base-hash guard, and still requires an `arcad` restart. The styled
  restart prompt and banner are unchanged.

### Import

- External sources, source management and the read-only local scan moved from
  the old Volumes & sources tab into Import.
- Scan results still support selectable candidates, archive items and draft
  suggestions before an import is queued.

### Jobs and catalog

- The Jobs tab gains a status filter: All, Running, Queued, Paused, Done, Failed
  and Cancelled, each with a live count and a dedicated empty state.
- The public catalog gains a volume filter. Each volume card and each volume
  detail dialog can open the catalog already filtered to that volume.

## Compatibility and upgrade

- Replace the binary; no manifest, lock or configuration migration is required.
- The admin and public routes keep their contracts. `GET /api/admin/volumes`
  adds `archive_bytes`, `planned_bytes` and `kinds`; clients that ignore unknown
  fields are unaffected.
- The admin tab key `sources` is gone. Clients that deep-link the old tab are
  redirected to `volumes` for compatibility, while sources and scans live in
  `import`.
- A running process does not hot-reload `arca.toml`. Restart `arcad` to mount a
  new or changed volume.
- The `v0.4.0` and `v0.3.0` tags, release notes and assets were left in place
  when 0.5.0 shipped. They were withdrawn with the other pre-0.7.0 releases on
  2026-12-24.

## Operator surface

```console
# Read the volume aggregates used by the console
curl -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  http://127.0.0.1:8080/api/admin/volumes

# Dry run and add a volume through the API
curl -X POST -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"id":"cold","root":"E:\\arca-cold","mode":"new","create":true}' \
  http://127.0.0.1:8080/api/admin/volumes/check
```

The GUI paths are **Admin → Volumes → Add volume** and **Admin → Import** for
sources and scans. The endpoints are documented in [`API.md`](API.md),
[`CONFIGURATION.md`](CONFIGURATION.md) and [`SHARING.md`](SHARING.md).

## Validation

- Windows 11 x86_64: `cargo fmt --all -- --check`,
  `cargo clippy --locked --all-targets -- -D warnings`, the full
  `cargo test --locked --all-targets` suite, `node --check src/web/app.js` and
  `node --check src/web/i18n.js`.
- Real Chrome run with Playwright (69 checks in three passes) covering the
  workflow order, the volume analytics and doughnut arcs, the volume detail
  dialog and its actions, the catalog volume filter, the job status filter, the
  moved sources and scan panels, the restart prompt and banner, a real restart
  that applied read-only, and the Italian strings.
- The detailed commands and evidence are recorded in
  [`VALIDATION.md`](VALIDATION.md).

This release did not repeat the 0.3.0 Hugging Face, git-clone, magnet-transfer
and local-LLM documentation runs because the manifest, lock and wire contracts
are unchanged. Those records remain in the 0.3.0 section of `VALIDATION.md`.

## Known limitations

- **A volume change needs a manual restart.** There is no restart endpoint. The
  console gives the manual steps, but the operator stops and starts `arcad`.
- **Capacity is per filesystem.** Two volumes on the same disk report the same
  free and total space. The UI shows them separately and never adds them
  together; storage totals cover archive bytes, not disk capacity.
- **Archive size is logical.** `archive_bytes` sums item sizes from the index. It
  is not `du` output: hardlinks, sparse files and filesystem compression can
  make on-disk usage smaller.
- **A volume root must stay reachable.** Arca does not mount disks. Use the
  operating system mount and startup configuration for NAS shares and removable
  disks.
- **One writer per volume.** Read-only is an application guard. Adopting an
  archive does not take an OS lock; make sure no other process writes to it
  before enabling writes.
- The physical Raspberry Pi 4 with a 10 TB HDD, a power-loss run, a restore test
  and a 72-hour soak were not repeated. Linux and Raspberry Pi systemd packaging
  remains supported, but hardware validation is still an open gate.
- No external security audit and no cryptographic signing of tags or release
  assets. Assets are checksummed, not signed.
- The interface was exercised in headless Chrome. Safari, Firefox and physical
  mobile devices were not part of this record.
- The GLM model was not downloaded during the release run. The operator will
  import it through Arca separately.
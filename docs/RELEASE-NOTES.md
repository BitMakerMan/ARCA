# Release notes — Arca 0.5.0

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
- The `v0.4.0` and `v0.3.0` tags, release notes and assets are not moved or
  replaced.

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
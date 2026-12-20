# Release notes — Arca 0.4.0

Arca 0.4.0 is an operator-safety release for the admin console. It adds volume
creation and adoption from the browser, a persisted global switch for
peer-to-peer sharing, and a review-first Add & download flow with deterministic
placement. Confirmation dialogs and feedback are consistent across the console,
and the new surfaces are translated in English and Italian.

The manifest, lock and public wire contracts are unchanged. `state/sharing.json`
moves to schema 2 and upgrades **fail-closed**: item opt-ins are preserved, but
sharing stays off until an operator turns it on. The `v0.3.0` tag and its assets
remain final and untouched.

The release was validated on 2026-12-20 with an isolated Windows instance and a
real Chrome run. It does not claim Raspberry Pi hardware validation, an external
security audit, or cryptographic signing. See [Known limitations](#known-limitations)
and the command record in [`VALIDATION.md`](VALIDATION.md).

## What shipped

### Global sharing switch

- A persisted master permission in `state/sharing.json` (schema 2), off by
  default. Starting or resuming a session, fetching magnet/info-hash metadata,
  starting discovery and probing reachability all require it.
- Turning it off through the admin endpoint or console persists first, stops
  in-process live sessions with a bounded wait, and preserves opt-ins, pause
  state and resumable partial data. A session that is starting concurrently is
  stopped instead of being left running.
- `arcad share on` and `arcad share off` expose the same persisted switch to
  scripts and foreground sessions; `POST /api/admin/sharing/master` exposes it
  to the console. The CLI and the server are separate processes: while
  `arcad serve` is running, use the Sharing tab or the admin endpoint so its
  in-process state and sessions change immediately. Turning the switch on is a
  permission only: it never starts a session or opts an item in.
- The header shows a **P2P** chip only while the switch is on. There is no
  "sharing off" badge.
- A schema 1 state file upgrades fail-closed. The old sticky `enabled` flag is
  not treated as a global permission. Existing opt-ins remain, but the operator
  must run `arcad share on` or use the Sharing tab after upgrading.

### Volume management

- **Volumes & sources** lists every configured volume with availability,
  manifest state, archive name, item counts, free space and read-only status.
- **Add volume** supports a new empty archive or an existing Arca archive. It
  accepts an absolute local path or a UNC share, browses folders, runs a
  read-only check, then appends one `[[volumes]]` block.
- A new volume is created writable with `manifest.json` and `00_meta/`. An
  adopted archive starts read-only and can be switched to writable after the
  operator confirms exclusive ownership.
- The save validates the complete configuration with the normal loader, writes
  a timestamped `arca.toml` backup, replaces the file atomically and guards the
  write with the file SHA-256. A stale hash returns `409` and the console reloads
  the list.
- A styled restart prompt explains that the running `arcad` keeps its previous
  configuration and lists the manual stop/start commands. Choosing **Restart
  now** reminds the operator; the process is never restarted behind the
  operator's back.
- A volume card can toggle `read_only`. The change edits only that block, keeps
  comments and other sections, and still requires a restart.

### Review-first Add & download

- The item id comes deterministically from the repository tail, with an
  `<org>-<tail>` fallback and numeric suffixes on collision. The target follows
  the kind and category: `01_modelli/<id>`, `01_modelli/<category>/<id>`,
  `02_dataset/<id>` or `03_software/<id>`. No LLM is used for naming or
  placement.
- The category is a dropdown with a custom option. Advanced fields remain
  available, and a manually edited target is not overwritten.
- Inspect, preview and apply stay separate. The review states whether the change
  updates an existing item, and `manifest/apply` returns `409 replace_required`
  until the operator confirms the replacement.
- A read-only or unavailable volume disables the apply step with an explicit
  message. The wizard uses the existing manifest, lock, hash, budget, licence,
  backup and audit paths.

### Admin experience and safety

- Ten consolidated tabs: Overview, Add & download, Manifest editor, Plan &
  operations, Sharing, Import, Volumes & sources, Engines, Jobs, Docs &
  proposals.
- Every native `window.confirm` is replaced by the styled dialog. Async callers
  await the answer before continuing. Success and error feedback uses toasts.
- Planning, manifest preview/apply and download start refuse a configured root
  that is not a directory instead of treating an unavailable mount as an empty
  archive.
- New and changed strings are translated in English and Italian, including
  composed plan rows, the verify button, volume dialogs, restart prompts and the
  sharing switch.

## Compatibility and upgrade

- Replace the binary; no manifest or lock migration is required.
- `state/sharing.json` upgrades from schema 1 to schema 2. Item opt-ins, modes,
  pauses and licence acknowledgements are kept; `master_enabled` starts `false`.
  Run `arcad share on` or use the console switch to restore sharing.
- `POST /api/admin/manifest/apply` can now return `409 replace_required`. A
  client that used to replace an item blindly must resend with
  `"confirm_replace": true` after showing the existing item to the operator.
- `GET /api/admin/sharing/status` adds `master_enabled`, `config_enabled` and
  `sessions_active`; `enabled` mirrors `master_enabled`. The public API is
  unchanged.
- `GET /api/admin/volumes` and the `/volumes` routes are additive. A running
  process does not hot-reload `arca.toml`; restart `arcad` to mount a new or
  changed volume.
- The `v0.3.0` tag, release notes and assets are not moved or replaced.

## Operator surface

```console
# Turn sharing on or off (persisted; off also asks foreground sessions to stop)
arcad share on
arcad share off

# Read the master switch and live sessions
curl -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  http://127.0.0.1:8080/api/admin/sharing/status

# Dry run and add a volume through the API
curl -X POST -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"id":"cold","root":"E:\\arca-cold","mode":"new","create":true}' \
  http://127.0.0.1:8080/api/admin/volumes/check
```

The GUI path is **Admin → Volumes & sources → Add volume** and **Admin →
Sharing → Peer-to-peer sharing**. The endpoints are documented in
[`API.md`](API.md), [`CONFIGURATION.md`](CONFIGURATION.md) and
[`SHARING.md`](SHARING.md).

## Validation

- Windows 11 x86_64: `cargo fmt --all -- --check`,
  `cargo clippy --locked --all-targets -- -D warnings`, 537 tests with
  `cargo test --locked --all-targets`, `node --check src/web/app.js` and
  `node --check src/web/i18n.js`.
- Real Chrome run with Playwright: 36 checks covering catalog load, the P2P chip
  on and off, all admin tabs, the Add volume dialog, nested-folder rejection, a
  valid check, the restart prompt and banner, the Italian volume and restart
  strings, the volume dropdown, automatic ids, default/dataset/custom-category
  targets, an invalid-source message, and no page errors.
- Italian audit of every admin tab: overview, download, volume, sharing, plan,
  import, sources, engines, jobs and docs text rendered in Italian, including
  counted rows and the verify button.
- Volume tests cover new-volume creation, adopted archives, read-only toggles,
  duplicate roots, non-empty new folders and stale-hash rejection; the browser
  run covers nested-root rejection.
- Sharing tests cover schema 2 persistence, the master switch independent from
  item opt-ins, fail-closed schema 1 migration, start and metadata gating, and a
  live session stopped by the kill switch. Manifest tests cover the replacement
  gate.
- The detailed commands and evidence are recorded in
  [`VALIDATION.md`](VALIDATION.md).

This release did not repeat the 0.3.0 Hugging Face, git-clone, magnet-transfer
and local-LLM documentation runs because the manifest, lock and wire contracts
are unchanged. Those records remain in the 0.3.0 section of `VALIDATION.md`.

## Known limitations

- **A volume change needs a manual restart.** There is no restart endpoint. The
  console gives the manual steps, but the operator stops and starts `arcad`.
- **A volume root must stay reachable.** An unavailable root now fails clearly
  instead of looking empty, but Arca does not mount disks. Use the operating
  system mount and startup configuration for NAS shares and removable disks.
- **One writer per volume.** Read-only is an application guard. Adopting an
  archive does not take an OS lock; make sure no other process writes to it
  before enabling writes.
- **Schema 1 upgrades turn sharing off.** This is intentional. Existing sessions
  are not resumed automatically after the upgrade.
- The physical Raspberry Pi 4 with a 10 TB HDD, a power-loss run, a restore test
  and a 72-hour soak were not repeated. Linux and Raspberry Pi systemd packaging
  remains supported, but hardware validation is still an open gate.
- No external security audit and no cryptographic signing of tags or release
  assets. Assets are checksummed, not signed.
- The interface was exercised in headless Chrome. Safari, Firefox and physical
  mobile devices were not part of this record.
- The GLM model was not downloaded during the release run. The operator will
  import it through Arca separately.
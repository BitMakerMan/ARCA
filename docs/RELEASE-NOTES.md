# Release notes — Arca 0.3.0

Arca 0.3.0 delivers the bilingual interface and documentation milestone, the
completed sharing administration surface, and a guided **Add & download** flow
in the admin console. The manifest, lock and wire contracts are unchanged, and
the `v0.2.6` tag and release assets remain final and untouched.

The release was validated on 2026-12-20 with isolated Windows instances. It does
not claim Raspberry Pi hardware validation, an external security audit, or
cryptographic signing. See [Known limitations](#known-limitations) and the
command record in [`VALIDATION.md`](VALIDATION.md).

## What shipped

### Bilingual interface

- English and Italian cover the public pages and the admin console. English is
  the default; the choice is stored in the browser and survives a reload.
- Titles, descriptions, dates, numbers, empty states, dialogs, validation
  messages and the accessibility attributes are localized. Item identifiers,
  repositories, paths and generated document prose are not translated.
- The translation catalog, CSS and JavaScript are compiled into `arcad`. There
  is no translation service, external runtime, CDN or network dependency.

### Bilingual documentation

- English and Italian variants are generated from the same deterministic fact
  pack. Numbers, hashes, licences and provenance are identical across languages;
  only the narrative differs.
- Each language is stored and reviewed as its own proposal. Approval publishes
  `docs.json` / `docs.md` for English and `docs.<lang>.json` / `docs.<lang>.md`
  for other languages.
- `GET /api/docs/{id}?lang=it` returns the served variant in `lang`, the request
  in `lang_requested`, `lang_fallback` when the variant is missing, and
  `available_langs`. Unknown languages fall back to English; older documents
  without a `lang` field are treated as English.
- The admin Documentation tab shows published, pending, stale and missing
  variants per item and opens each language separately.

### Guided Add & download

- Paste a Hugging Face model or dataset link, an `hf.co` link, a `/tree/<rev>`
  URL or an `org/model` shorthand. The form normalizes it, suggests the id,
  target, kind and revision, and inspects the commit, licence, gated flag and
  size.
- Review the manifest diff and budget impact, then apply the change and
  optionally queue a normal download job. Git remotes use the same flow and
  bypass Hugging Face inspection.
- Read-only volumes disable the apply step. The wizard uses the existing
  manifest, lock, hash, budget, licence, backup and audit paths; it does not
  bypass them. The JSON manifest editor remains for bulk imports.
- A metadata download reserves its id and target while the network fetch runs,
  so a job or a second fetch cannot race the same target.

### Completed sharing administration

- **Configuration editor**: edit only the raw `[sharing]` TOML block. Arca
  validates the complete candidate with the startup loader, preserves comments
  and unrelated sections, keeps file permissions, writes a timestamped backup,
  replaces the file after validation and rejects a stale base SHA-256 with `409`.
  Restart `arcad` to apply the change.
- **Magnet and info-hash download**: fetch metadata and start a download from the
  Sharing tab. The item and target are reserved during the bounded fetch.
- **Per-item actions**: opt in, start, pause, resume, stop, cancel and backfill
  from the table.
- **Persisted pause**: `paused` is stored in `state/sharing.json`, so a paused
  item still shows as paused after the session leaves the live list and after an
  `arcad` restart. Resume starts a fresh session and clears the flag.
- **Session detail**: bounded peer and endpoint lists (32 each) beside the
  counts, plus a detail column in the session table.
- **Listener lifecycle**: stopping a session releases the TCP and uTP listening
  sockets before the stop completes. A following session can reuse the
  configured address without restarting `arcad`.

## Compatibility and upgrade

- Replace the binary; no migration step is required. Existing manifests, locks,
  indexes, state and English-only documents remain readable.
- `state/sharing.json` gains an optional `paused` field with a default of
  `false`; older state files load unchanged.
- The public documentation response is additive. Existing clients that read
  `markdown`, `summary` and the other 0.2.6 fields keep working.
- Sharing stays opt-in, per item and disabled by default. There is no protocol,
  manifest or lock change in this release.
- The `v0.2.6` tag, release notes and assets are not moved or replaced.

## Operator surface

```console
# Raw [sharing] block and the full-file SHA-256
curl -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  http://127.0.0.1:8080/api/admin/sharing/settings

# Save an edited block (restart required)
curl -X PUT -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"toml":"[sharing]\nenabled = false\n...","base_sha256":"<hash>"}' \
  http://127.0.0.1:8080/api/admin/sharing/settings

# Fetch metadata and start a download from a magnet link
curl -X POST -H "X-Arca-Admin: $ARCA_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"magnet":"magnet:?xt=urn:btih:<info-hash>","id":"demo","target":"01_modelli/demo"}' \
  http://127.0.0.1:8080/api/admin/sharing/download
```

The GUI path is **Admin → Add & download** for a new item and **Admin →
Sharing** for opt-ins, sessions, backfill, magnet download and the `[sharing]`
editor. The endpoints are documented in [`API.md`](API.md) and
[`SHARING.md`](SHARING.md).

## Validation

- Windows 11 x86_64, Rust 1.100.1: `cargo fmt --all -- --check`,
  `cargo clippy --locked --all-targets -- -D warnings`, 529 tests with
  `cargo test --locked --all-targets`, `node --check src/web/app.js`, and a
  release build reporting `arcad 0.3.0`.
- Real Hugging Face flow against an isolated instance: inspect
  `hf-internal-testing/tiny-random-bert` at commit
  `f171d7baecaf37b5da5a3616d8833b9969753535`, apply it through the manifest
  preview, download all 7 files, verify every SHA-256 and size, and confirm the
  catalog entry is complete.
- Git and import flows: clone a local git fixture at
  `e1ca8d837f0014666063fb3305997975d3d02e39`, import a local folder with two
  files and 300072 bytes, verify both hashes, and exercise the same import on a
  second instance.
- Bilingual docs with a local Ollama `gemma3:4b`: generate and approve English
  and Italian proposals, verify `docs.json` and `docs.it.json`, and check
  `?lang=it`, the English default and the unknown-language fallback.
- Sharing settings: save, backup, stale-hash `409`, invalid-value `400`, restart
  and reload. Sharing actions: backfill, licence acknowledgement, start, pause,
  persisted pause across restart, resume and stop.
- Real magnet flow between two instances: metadata exchange, one peer, one
  piece, 135024 bytes, matching SHA-256 for both files, lock and catalog
  complete. This run found the listener-release defect fixed in 0.3.0.
- Real browser check with Playwright and Chrome: four catalog items, English and
  Italian switch with persistence, live Hugging Face inspect, Italian document
  dialog, sharing settings and mobile layout without horizontal overflow, with
  no console errors.
- The detailed commands and evidence are recorded in
  [`VALIDATION.md`](VALIDATION.md).

## Known limitations

- **One live session per listen address.** `sharing.listen` is a single socket.
  Starting a second item while a session is active returns a bind error; stop
  the active session first, or run another instance on a different address.
  Sequential sessions reuse the address after the 0.3.0 listener fix.
- A physical Raspberry Pi 4 with a 10 TB HDD, a power-loss run, a restore test
  and a 72-hour soak were not available. Linux and Raspberry Pi systemd
  packaging remains supported, but hardware validation is still an open gate.
- No external security audit and no cryptographic signing of tags or release
  assets. Assets are checksummed, not signed.
- Docker images are not published. The repository is private and has no
  Dockerfile; the native binary remains the recommended Raspberry Pi path.
- Documentation generation needs a configured LLM provider. The release run used
  a local Ollama model; cloud providers and very small models were not part of
  this validation.
- The 0.2.6 fuzzing, pinned qBittorrent/Transmission matrix and longer soak were
  not repeated for 0.3.0 because the wire and sharing protocol are unchanged.
  The 0.3.0 run repeated the unit, clippy, E2E and browser checks above.
- The GLM model was not downloaded during the release run. The operator will
  import it through Arca separately.
- The interface was exercised in headless Chrome. Safari, Firefox and physical
  mobile devices were not part of this record.
# Arca development plan

## Vision

Arca is **a single executable** that contains the HTTP server, the web UI, the
admin console, the download engine, indexing, documentation, and import. It
does not depend on Python, Node.js, a database, or an external service.

Arca **starts empty**. It does not ship a catalog: on first run the user chooses
where the archive lives, then plans what to download, what to clone, and what to
import from archives that already exist. The catalog grows only through explicit,
approved actions.

One rule governs the design:

> **The LLM proposes, Arca decides.**

The model never writes `manifest.json`, never moves files, and never creates
locks. It produces staged proposals; code validates them, a human approves them,
and Arca applies them.

---

## On-disk structure

One program, three separate responsibilities:

```text
Arca\
  arcad.exe                server + UI + engine + admin, all embedded
  config\
    arca.toml              bind, tokens, volumes, paths
    state\                 control.json, jobs.json, proposals, docs, curation
  archivio\                data (or an external volume)
    manifest.json          the archive plan, source of truth
    00_meta\
      locks\               one lock per complete item
      checksums\
      selections\
      logs\
    01_modelli\
    02_dataset\
    03_software\
```

- The `config` directory is separate from the archive: configuration can be
  backed up without copying weights.
- The archive can live on another disk or be an external volume.
- Portable mode uses the folders next to the executable; alternatively pass
  `--config` and `--data-dir`.
- No static files next to the executable: HTML, CSS, and JS are compiled in.

The content folder names `01_modelli`, `02_dataset`, and `03_software` are part
of the on-disk contract and stay in Italian for compatibility with existing
archives. They must not be renamed.

---

## User flow

1. **First start** — Arca is empty. The user chooses the archive directory and
   creates an empty `manifest.json` with schema 1.
2. **Planning** — Add models, datasets, and git repositories from Hugging Face,
   from a list, from a local folder, or from another Arca. Choose tier,
   category, target, and file-selection rules.
3. **Validation** — Arca checks budget, free space, reserve, volumes,
   collisions, and rules. It shows a manifest diff; the user approves.
4. **Download or clone** — The queue downloads from Hugging Face, copies from a
   local source, clones git, or adopts an existing archive. Locks and checksums
   are written only at the end.
5. **Import** — A read-only scan of an existing archive or disk, followed by
   volume adoption, or by verified copy/hardlink of missing items.
6. **Documentation** — Deterministic fact pack, LLM proposal, human review,
   publication, and curation overlay.
7. **Sharing** — Final phase, after everything else: opt-in torrent sharing
   between Arca instances, with configurable sharing and per-item flags.

---

## Phases

### Phase 0 — Contracts and layout (complete)

- Define the `config` / `state` / `archivio` separation.
- Freeze the contracts:
  - `manifest.json` schema 1;
  - lock schema 1, with optional fields compatible with future sharing;
  - one item = one volume, no JBOD, no spanning.
- Define the engine boundary in Rust: `plan`, `verify`, `download`, `import`.
- Keep reading manifests and locks that already exist.

**Criterion:** Arca reads an existing archive without modifying it and can start
with an empty manifest without errors.

Status: complete. The layout, manifest schema, and lock schema are implemented,
and `init` produces an empty working instance.

### Phase 1 — Native Rust engine (complete)

The engine is native Rust inside Arca:

- Hugging Face repository and revision resolution (`repo_info`, tree, resolve,
  redirect, gated repositories, tokens);
- HTTP downloads with Range, retry, resume, concurrency, and a bandwidth limit;
- SHA-256 computed during the download, not merely declared by the API;
- atomic writes of locks, checksums, selections, and provenance;
- `plan`, `verify`, and `download`, with `--update` to resolve a new upstream
  revision;
- git clone and handling of manual items;
- free space, reserve, and per-volume budget;
- admin queue on the native engine, with cooperative pause and cancellation;
  one engine inside the executable.

The Python engine has been retired. There is no `engine = "rust" | "python"`
switch and Arca does not execute external download scripts.

**Criterion:** a complete download produces a lock with the same structure as a
legacy lock and is readable by Arca. The engine is single.

Status: complete and covered by tests, including Range, retry, Xet, and gated
repositories. The admin queue always uses the native engine.

### Phase 2 — Empty Arca and first start (complete)

- First run without `arca.toml`: automatic creation of the configuration and an
  empty archive next to the executable, with the archive directory, volumes, and
  tokens editable in `arca.toml`.
- Creation of an empty manifest, `00_meta`, and the index cache.
- UI with an "empty archive" state and actions **Import from your disks** and
  **Plan models and datasets**.
- Portable configuration and separate configuration.
- No mandatory network call at startup.

**Criterion:** delete `state` and `manifest.json` in a test folder, start the
executable, and get a working, empty instance with no manual steps.

Status: complete. The no-argument launcher initializes `config\arca.toml`,
`config\state\`, and `archivio\` next to the executable, starts the server, and
prints bind address, URL, volumes, and status. If the port is busy it tries the
next one; `state\server.lock` prevents two instances on the same configuration.

### Phase 3 — Planning and manifest (started)

- Add, edit, and retire items from the UI.
- Fetch Hugging Face metadata: repository, revision, license, size, files.
- `allow` / `ignore` / `select` rules with a preview of the selected files.
- Tiers (`core`, `extended`, `optional`), category, family, role, target.
- Total budget, free space, and reserve; no impossible plan is accepted.
- Manifest diff, automatic backup, and audit of every change.
- Import of an item list from JSON.
- The LLM curator may propose additions or changes, but application remains
  human.

**Criterion:** from an empty archive, add a model, see the diff, approve it, and
find it in the plan without touching files by hand.

Status: first complete version in Rust and UI. The **Manifest** tab handles add,
edit, retire, JSON import, Hugging Face metadata, file preview, field-by-field
diff, budget, backup, and audit. Applying a change requires the manifest hash
seen in the preview and rebuilds the index immediately. The **Plan &
operations** tab previews the same selection as `arcad plan` and queues
downloads for planned items or verifications for complete items, with force,
git update, and SHA256 options. Bootstrap (`init`, `serve`) and whole-archive
adoption still belong to the CLI.

Still missing: LLM curator proposals that can be applied to the manifest with
the same preview. Today those proposals modify only the curation overlay.

Adoption and import are also available:

- `arcad adopt` adds an existing Arca archive as a read-only volume, with a
  configuration backup and no writes in the adopted root.
- `arcad import` imports a single folder: adopt in place inside the volume,
  copy, move, or hardlink from outside, SHA-256 per file, rejection of
  incomplete downloads, deduplication against existing locks, and `.bad-*`
  quarantine with `--force`. The **Import** tab exposes the same modes with
  preview, confirmation, and result. `move` frees the source only after
  verification and warns when the source belongs to another Arca archive.
- A local scan produces draft items with suggested IDs and targets but writes
  nothing.

Still missing: Ollama bundle import and a single catalog entry with multiple
locations for the same SHA-256.

### Phase 4 — Import and local sources (in progress)

- **Adoption:** a folder with `manifest.json` and `00_meta/locks` becomes an Arca
  volume, read-only until the user enables writes.
- **Existing archive import:** comparison with the current manifest, proposal
  of the missing items, verified copy or hardlink.
- **Orphan scan:** folders with safetensors/GGUF and `config.json` but no
  manifest; Arca proposes a draft item without inventing repository or license.
- **Local browser:** folder picker in the Import tab, with Windows drives or
  Linux roots, manual path entry, visible files, and a metadata-only total size
  for the selected folder; the import concerns the folder that contains the
  model, and the destination is proposed from the source layout.
- **Ollama:** local blobs and manifests become a bundle with a `Modelfile`.
- **Deduplication:** SHA-256 as truth; same content, one catalog entry with
  multiple locations.
- **Safety:** no automatic deletions; unknown files quarantined and reviewed
  manually.

**Criterion:** connect an existing local archive, Arca proposes its items, and
they can be adopted or imported without downloading anything again.

Status: adoption, single-folder import, folder browser, metadata-only folder
size, destination suggestions, read-only scanning, bulk archive import with
select-all and one job per item, inherited provenance, and live hash/copy
progress with a queue view are implemented. Ollama bundle import and
multi-location deduplication are not.

### Phase 5 — Single package and service (partial: Linux done)

- No runtime or external script next to the executable: no Python, venv, or
  `.ps1`. Development scripts stay in the repository and are not needed for
  distribution.
- Single Windows `.exe` build; then a multi-stage Docker image with `/data` and
  `/config` volumes and a non-root user. In Docker the **Browse** feature sees
  the container filesystem: disks must be mounted as volumes and the picker
  starts from the mounted folders.
- Optional Windows service, logs under `config/state/logs`.
- Automatic backup of manifest and curation before every change.
- Healthcheck, metrics, and concurrency tests: one writer per volume.

**Criterion:** on a clean machine, the executable and an empty folder are
enough.

Status: the single Windows executable with the static CRT is done, as are
manifest backups and the single-writer lock. Linux and Raspberry Pi packaging
is implemented in `packaging/linux`, `packaging/systemd` and
`docs/INSTALL-LINUX.md`: an installer, an uninstaller, a hardened systemd unit,
a mount-point guard, a configuration example and a release workflow. The
official support matrix is in `docs/PLATFORMS.md`. A Windows service installer,
Docker images and general server metrics are not implemented. See `RELEASE.md`
for the release gates, including the pending real-hardware Raspberry Pi
validation.

### Phase 6 — Torrent between Arca instances (final phase, last)

Goal: users' Arca instances can exchange models they have already downloaded,
without downloading from the Internet again. It is not mandatory: each user
decides whether and what to share. Users with more space can keep more models;
users with less space participate with what they have. New models continue to
come from Hugging Face, imported local archives, or other sources, not only
from the swarm.

Design constraints to respect **now**:

- the files of a complete item are immutable;
- every file has a SHA-256 in the lock;
- items have stable IDs and a home volume;
- no indexes or hashes "invented" after the fact: structures must allow adding
  `piece_size` and piece hashes without breaking existing locks;
- seeding is **opt-in** and configurable, only complete and verified items, with
  bandwidth and space limits;
- a sharing flag per model/dataset, off by default;
- sharing can stop at any time without touching the files;
- discovery and swarm are configurable (LAN by default, wider network only if
  the user enables it);
- integrity verified before serving a piece; no code execution.

Do not implement this now. First Arca must be a single, portable, reliable
engine with complete import, planning, and documentation.

Status: the opt-in sharing runtime, per-item controls, discovery, transport,
admin status/metrics and the web UI exist in the tree and are disabled by
default. The Trust layer (content roots, signed locks, `.arcalink`, trust
policy, verification before use and quarantine) is not implemented, so sharing
with untrusted peers is not supported yet. The lock format already reserves
`piece_size` and `pieces`. The first release remains Arca Local; see
`RELEASE.md`.

---

## 0.3.0 — bilingual interface and documentation

This milestone is independent of the phase order: Phase 6 remains the final
phase. In 0.2.x the web interface was English-only and generated documentation
was English by default. Version 0.3.0 adds the switch and a second published
variant while keeping the English-only contract valid.

### UI internationalization

- Add an Italian/English switch to the public interface and the admin console.
- English remains the default.
- Persist the reader's choice across sessions and restarts.
- Cover all public and admin strings, including validation messages, empty
  states, confirmations, and errors.
- Keep the UI compiled into the executable: no external runtime, translation
  service, or CDN.

### Bilingual documentation pipeline

- Generate English and Italian variants from the same deterministic, verified
  fact pack. Facts, numbers, hashes, licenses, and warnings must be identical
  across languages.
- Keep the existing rule: the LLM proposes, code validates, and a human
  approves. Neither variant is published automatically.
- Publish both approved variants for an item.
- Extend the public documentation API so a reader can request a language. If
  the requested variant is missing, fall back safely to an available variant
  instead of returning an empty document.
- Keep existing English-only documents readable and compatible; they remain
  valid with a missing Italian variant.

### Admin workflow

- Choose which languages to generate for an item.
- Review, approve, or reject each language variant independently.
- Show which variants are missing, pending, stale, or published.

### Invariants that do not change

- The LLM proposes; Arca decides.
- The LLM never writes the manifest, locks, or archive files directly.
- Deterministic facts are identical across languages; translation cannot
  introduce new claims, numbers, or provenance.
- Public content remains read-only, and admin remains a separate plane.

---

## Versioned local registry (in progress, 2026-12-22)

Arca's next major extension is a **versioned, pull-only local registry** between
upstream sources and LAN runners. It keeps the current item/lock contract: the
item remains the compatibility view, while releases, blobs and aliases are
added beside it.

The program is specified in
[`specs/versioned-registry/`](specs/versioned-registry/README.md). The fixed
decisions are:

- Arca never pushes content to runners and never executes models. Runners pull,
  verify, keep a local copy and execute locally.
- **Artifact → Release → Blob → Alias**: releases are immutable, aliases are
  mutable, and identical bytes share a SHA-256 blob within a volume.
- Manifest schema 1 and lock schema 1 remain readable. The release layer is
  additive; there is no big-bang archive rewrite.
- One item still lives entirely on one volume. A mirror is availability, not
  backup; state is part of the backup contract.
- Ollama is a full source: the complete bundle (weights, template, parameters,
  system prompt, licence, config, manifest), not only the GGUF. The primary
  runner path is a client that writes the Ollama store; a read-only OCI `/v2`
  endpoint is also available and was version-tested with Ollama 0.40.25.
- Git versioning needs history, LFS and submodules; the current shallow clone and
  reset are not a version model.
- Papers are metadata-first; paywalled PDFs are link-only.
- Licences, gated flags and `redistributable` gate runner distribution and
  shared mirrors; a private local backup remains the operator's responsibility
  under the source terms.

Phases, in dependency order:

1. **Done:** release descriptors, aliases, index derivation and read-only
   backfill.
2. **In progress:** blob store, hardlink/reflink materialization, retention and
   previewed GC.
3. **Done:** Ollama registry source and complete bundle.
4. **Done:** runner client, Ollama store materialization and the optional
   read-only OCI `/v2` endpoint.
5. **Planned:** whole-volume mirror and state backup.
6. **Planned:** git history, LFS and submodules.
7. **Planned:** papers, engine artifacts and catalog filters.
8. **Planned:** trust, per-runner ACL and observability.

This program does not renumber the existing phases and does not change the
non-negotiable principles below. The first three phases are in the tree and
landed before the runner client. Phase 6 remains the final sharing phase; the
release layer strengthens it by making versions and blob identity explicit.

## Non-negotiable principles

1. The public distribution stays read-only.
2. The admin plane is separate from runners and protected.
3. No archive file is moved without a manifest and a lock.
4. No remote mounts: runners download and infer from local disk.
5. No direct LLM writes into the archive.
6. No number, hash, license, or checksum invented by the model.
7. One volume per item: no JBOD, no spanning.
8. Every destructive action has preview, confirmation, and audit.
9. Arca starts empty: the catalog is only what the user approved.
10. One executable: no hidden runtime dependencies.

---

## Current status

- **0.7.1** is the current release (2026-12-24). It is a maintenance release
  after the move to `arca-localhub/ARCA`: it updates the repository, installer
  and update-check addresses and adds no features. The 0.7.0 line added the
  versioned local registry (release layer, retention, blob store), complete
  Ollama bundles, `arcad runner pull`, the read-only OCI `/v2` endpoint and the
  admin update check. Arca remains a portable, empty-start server with the
  native engine, admin console, job queue, documentation pipeline, model
  discovery, task-level model tests with live progress, folder browser, and
  bulk import from a read-only source scan.
- **Phase 0 complete:** manifest and lock contracts in Rust, `config` / `state` /
  `archivio` layout, `init`, and first start with an empty manifest.
- **Phase 1 complete:** native `plan` and `verify`; native Hugging Face
  downloader (repo info, tree, Range/resume, SHA-256, atomic lock, git clone)
  covered by tests with a fake Hugging Face server, a real repository, an Xet
  file, and a gated repository. The admin queue always uses the native engine.
  The executable uses the static CRT and starts from an empty folder without
  external runtimes.
- **Phase 2 complete:** the launcher creates the portable instance and serves an
  empty catalog.
- **Phase 3 started:** the **Manifest** tab covers add, edit, retire, JSON
  import, Hugging Face metadata, file preview, diff, budget, backup, and audit;
  the **Plan & operations** tab previews `arcad plan` and queues downloads or
  verifications for the resulting rows.
- **Phase 4 in progress:** adoption, single-folder import, local folder browser,
  read-only source scanning, and bulk archive import with inherited provenance
  are available.
- **Phase 5 partial:** single executable, static CRT, manifest backups,
  single-writer protection, and Linux/Raspberry Pi systemd packaging with an
  installer, a hardened unit, a mount guard and a release workflow. A Windows
  service installer, Docker images and general server metrics are pending.
- **Phase 6 runtime implemented, not release-supported:** opt-in, per-item
  BitTorrent-compatible v1 transport with piece hashes and `ut_metadata`,
  discovery, admin controls and metrics, disabled by default. The manifest
  `license`, `gated` and `redistributable` fields gate seeding, with a
  fingerprinted per-item acknowledgement on a LAN, a hard block when
  redistribution is forbidden, and a wide-mode block. The Trust layer is still
  the gate before sharing with untrusted peers; see `RELEASE.md`.
- **Versioned local registry: release layer, retention, blob store, Ollama
  source, runner client and read-only OCI `/v2` implemented, the rest planned.**
  Every complete item now has an immutable release descriptor and aliases, old
  locks derive a synthetic release in memory, and the admin backfill writes
  descriptors only on writable volumes. Updates snapshot the previous target when
  `keep_releases` is enabled, with per-artifact retention, pinning and previewed
  pruning. The optional blob store keeps one content-addressed object per
  SHA-256, can restore a missing target, and has previewed garbage collection
  under **Settings > Advanced**. The Ollama source resolves tags through the OCI
  registry, selects a platform or digest, downloads every layer plus the exact
  manifest bytes, and records the bundle in the lock. `arcad runner pull` reads
  the public API, verifies every blob, writes the Ollama store atomically,
  resumes a partial blob with a Range request and preserves the exact manifest.
  The read-only `/v2` surface serves the current release to a stock Ollama
  client; manifests and blobs stay behind the public token. The mirror and state
  backup, git history and papers remain in
  [`specs/versioned-registry/`](specs/versioned-registry/README.md). No lock or
  manifest schema changed.
- **Earlier validation recorded on 2026-12-19:** Windows 11 x86_64, Ubuntu 24.04.1
  x86_64 (WSL2, systemd), the full installer lifecycle, the Docker
  interoperability and crash-recovery matrices, and the aarch64 CI build and
  native smoke pass. The physical Raspberry Pi, 10 TB disk, power-loss, restore
  and 72-hour soak gates remain open. Commands and results are in
  `docs/VALIDATION.md`; version **0.2.6** was the release at that time. The
  current release, **0.7.1**, is recorded at the top of the same file.
- **Bilingual milestone implemented on the 0.3.0 line:** Italian/English
  interface switch and bilingual generated documentation, with per-language
  review and safe reader fallback. English remains the default and English-only
  archives stay readable. Release preparation follows the feature merge.

## Engines model picker (implemented in 0.2.1)

A provider used to store only a free-text `models` field and the task model
rows were free-text inputs. That is error-prone and hides what each model can
do. The 0.2.1 implementation:

- **Discovery:** saving, testing, or connecting a provider fetches its model
  list automatically; **Refresh models** is always available.
- **Model picker:** the provider card shows a readable list with badges.
  **Task → model** is a select populated from the chosen provider. A configured
  model missing from the current list stays visible as
  `(not in current list)`; there is no custom-ID field in the normal flow.
- **Capabilities:** per-model context window, max output, text/vision/audio,
  tools, reasoning, JSON, embeddings, parameter size, quantization, family, and
  size when exposed.
- **Sources:** OpenAI-compatible `/v1/models` metadata; for Ollama
  `/api/tags` plus `/api/show` (`capabilities`, `model_info`, context length,
  parameter size, quantization); OpenRouter-style `context_length`,
  `architecture`, and `supported_parameters`.
- **Cache:** per-provider `model_catalog` and `models_fetched_at` in
  `control.json`. The catalog is metadata only, survives restarts, and is
  preserved across form saves while the base URL is unchanged.
- **Efficiency:** one request per provider per refresh, probes run in
  parallel, `/api/show` failures are bounded, and the catalog is capped at 200
  entries. No fetch on render or keystroke.
- **API:** `/api/admin/providers/models` returns structured `catalog` entries
  alongside the compatible `models: string[]`, plus `source`, `fetched_at`,
  and `warnings`.

Validation so far: local Ollama discovery returned 29 models in about one
second with `source=ollama+openai` and no warnings; the catalog persisted
across save, reload, restart, and a direct `PUT` without cache fields. A
headless Chrome test verified the model list, capability badges for
`qwen3.8:27b` (`text`, `vision`, `tools`, `reasoning`), 30 task options,
saving and reloading all three task models, provider-switch reset, a failed
refresh against an unreachable URL, recovery, and no JavaScript errors or
horizontal overflow.

### Remote runner check (complete)

Validated on 2026-12-14 against `192.168.1.213:11434` with Arca 0.2.1
(`127.0.0.1:8080`), read-only on the runner:

- `/api/tags` and `/v1/models` both expose 55 models.
- Discovery through Arca: `source=ollama+openai`, 55 models in about 8 seconds,
  with the expected warning that capabilities are loaded for the first 40.
- `qwen3.8:27b` reports text, vision, tools, and reasoning; 262144 context,
  27.3B parameters, Q4_K_M, 17.7 GB.
- Headless Chrome: 55 model rows with badges and metadata, three task selects
  populated (55 models plus the placeholder) with the saved `qwen3.8:27b`,
  refresh shows the busy state and then `55 models from ollama+openai`, no
  JavaScript errors, no horizontal overflow.
- Persistence: the catalog and `models_fetched_at` survive a restart, and
  reading the configuration does not rewrite `control.json`.
- Error state, tested on a temporary instance with a bad path on the same host:
  HTTP 400 listing both the `/models` and `/api/tags` failures, with no catalog
  written.

No pull, delete, or model change was run on the runner. Keep Arca bound to
`127.0.0.1:8080`; do not expose the admin plane to the LAN for these tests.

## Open decisions

- Configuration next to the executable (portable) or in `%APPDATA%`? Current
  default: next to the executable, with an override.
- Import: adoption in place as the default; copy, move, and hardlink only on
  explicit request.
- Manifest: full editing from the **Manifest** tab (add, edit, retire, preview,
  budget, backup, audit) and bulk download or verification from **Plan &
  operations** are already available.
- Sharing: resolved as opt-in and per item, using a BitTorrent-compatible v1
  wire with content hashes persisted in locks. A public sharing plane waits for
  the Trust layer; see `RELEASE.md`.
- Versioned registry: descriptor location, blob-store timing, mirror granularity,
  Git depth and paper storage are recorded in
  [`specs/versioned-registry/progress.md`](specs/versioned-registry/progress.md#open-questions).
  The recommended defaults are per-volume descriptors, blob store before Ollama,
  whole-volume mirror first, full Git mirror under a size threshold, and
  link-only papers.

# Arca

[![CI](https://github.com/arca-localhub/ARCA/actions/workflows/ci.yml/badge.svg)](https://github.com/arca-localhub/ARCA/actions/workflows/ci.yml)
[![Status: WIP](https://img.shields.io/badge/status-WIP-orange)](https://github.com/arca-localhub/ARCA)
[![Release](https://img.shields.io/badge/release-v0.7.1-blue)](https://github.com/arca-localhub/ARCA/releases/latest)

> [!WARNING]
> **Work in progress (WIP).** Arca is pre-1.0 and not production-ready. Its
> formats and interfaces can still change. Keep a backup and test upgrades
> before relying on an instance.
>
> **P2P sharing is experimental.** The sharing code is in the tree and is off
> by default. The Trust layer (content roots, RSA-4096-signed locks, `.arcalink`,
> trust policy, verification before use and quarantine) and the explicit
> `lan_trusted` trusted static/private LAN pilot are implemented, but `strict`
> and wide/untrusted-peer support remain closed pending the named gates in
> [`specs/trust-layer/release-gate.md`](specs/trust-layer/release-gate.md). The
> local catalog, downloads and HTTP file serving do not require sharing.

**An offline archive for AI models, datasets, and git repositories.**

Project site: [arca-localhub.github.io/ARCA](https://arca-localhub.github.io/ARCA/).
**Italiano:** [Guida rapida in italiano](docs/GUIDA-RAPIDA.md).

Arca is a single Rust binary that runs a local HTTP archive. It starts empty:
you decide what to plan, download, clone, or import. Completed content is
described in `manifest.json` and recorded in a lock: per-file SHA-256 hashes for
models and datasets, and the commit for git repositories. Runners on the LAN
read the public side over HTTP and copy files to their own disks. Arca does not
mount remote storage and does not load model weights.

Alongside the public distribution there is a separate admin plane, reachable
only from localhost or with an admin token. It manages planning, imports,
download jobs, documentation, and curation. The rule is:

> **The LLM proposes, Arca decides.**

The model produces staged proposals. Code validates them and a human approves
them. The LLM never writes directly to the manifest, locks, or archive files.

```text
runner 1 ─┐
runner 2 ─┼── HTTP ──→ arcad(.exe)
runner 3 ─┘              ├── catalog and files from locks
                         ├── admin plane (localhost or admin token)
                         └── volumes: local archive, additional disks
```

## Why Arca

- **One executable.** The HTTP server, web UI, Hugging Face downloader,
  indexing, documentation pipeline, and admin console are compiled into
  `arcad.exe` on Windows and `arcad` on Linux. There is no Python, Node.js,
  database, or Visual C++ Redistributable requirement.
- **English and Italian.** The public interface and admin console switch between
  English and Italian from the header; English is the default and the choice is
  stored in the browser. Documentation can be generated and approved per
  language from the same verified facts, and the public API serves the requested
  variant with a safe fallback. Translations are embedded in the executable; no
  translation service or CDN is called.
- **Empty by design.** Arca does not ship a catalog and does not scan disks on
  its own. A volume is used only after it is configured or adopted.
- **Verifiable content.** A lock is written only after the files have been
  downloaded or imported and hashed, or after a git clone completes. A lock is
  the completion contract; a manifest entry without a lock is still a plan.
- **Read-only public side.** The public API exposes catalog, metadata, docs,
  file downloads, inline PDF reading and a ZIP export for complete git items.
  It has no upload, delete, or write endpoints.
- **Separate administration.** Download jobs, imports, manifest changes, LLM
  providers, and documentation approvals are behind a different token or
  loopback access.
- **Portable and multi-volume.** Keep `arcad.exe`, `config\`, and `archivio\`
  together on a disk, or put the archive on another volume. One item always
  lives entirely on one volume.
- **Hugging Face compatible.** Point `HF_ENDPOINT` at Arca and use `hf` or
  `huggingface_hub` against items that are already complete.
- **Ollama without the cloud.** Archive a complete Ollama bundle from
  `ollama.com`, verify every layer, and pull it on a runner with
  `arcad runner pull` or `ollama pull --insecure`. The runner needs only the
  local Arca server, not the Ollama registry.

## Quick start

### Windows: double-click

Download `arcad-<version>-x86_64-pc-windows-msvc.zip` from the
[latest release](https://github.com/arca-localhub/ARCA/releases/latest), verify it
against the published `.sha256` file, and extract `arcad.exe`. The executable is
self-contained.

> [!NOTE]
> **Windows SmartScreen.** The executable is not code-signed. Verify the
> SHA-256 first. If it matches, choose **More info** > **Run anyway**. If it
> does not match, do not run the file. Do not disable SmartScreen or your
> antivirus.

Double-click `arcad.exe`. On first run it creates `config\arca.toml`,
`config\state\`, and an empty `archivio\` next to the executable, then starts
the server and prints the address to open. If the configured port is busy, the
launcher tries the next ports. A second instance using the same configuration
is refused so that downloads and manifest edits cannot overlap.

The window is the server console. Keep it open while Arca is running.

The portable executable is the supported Windows path. There is no Windows
service installer or MSI in this release; the current status and the
requirements for a future service are in
[packaging/windows/README.md](packaging/windows/README.md).

### CLI

```powershell
# Create an empty instance next to the executable
.\arcad.exe init --config .\config\arca.toml --name "Arca"

# Inspect the plan (empty at first)
.\arcad.exe --config .\config\arca.toml plan

# Start the server
.\arcad.exe --config .\config\arca.toml serve
```

Open <http://127.0.0.1:8080>, or the address printed by the server. No network
access is required to start. Commands that need a configuration create one
automatically when it is missing; `import` is the exception and requires an
existing configuration.

To place the archive on another disk, pass `--data-dir` during initialization:

```powershell
.\arcad.exe init --config .\config\arca.toml --data-dir E:\arca-data
```

### Linux and Raspberry Pi

Linux and Raspberry Pi use a systemd service and a dedicated `arca` account.
The installer creates `/etc/arca/arca.toml`, `/var/lib/arca`, the archive root
and the hardened `arcad.service` unit. It refuses to install while the archive
mount point is missing, so an unmounted 10 TB disk cannot receive data that the
later mount would hide.

```console
# Replace X.Y.Z with the version on the Releases page.
VERSION=vX.Y.Z
curl -fSLO "https://github.com/arca-localhub/ARCA/releases/download/$VERSION/arca-install-${VERSION#v}.tar.gz"
curl -fSLO "https://github.com/arca-localhub/ARCA/releases/download/$VERSION/arca-install-${VERSION#v}.tar.gz.sha256"
sha256sum -c "arca-install-${VERSION#v}.tar.gz.sha256"
tar -xzf "arca-install-${VERSION#v}.tar.gz"
cd "arca-install-${VERSION#v}"
sudo ARCA_VERSION="$VERSION" ./install.sh
```

The installer downloads the matching `x86_64` or `aarch64` binary and verifies
its checksum before replacing anything. To build from source instead, use
`./build.sh` and pass `ARCA_BINARY=target/release/arcad` to the installer.

The full guide covers disk preparation, ext4, `nofail`, the mount guard, LAN
and TLS exposure, upgrades, backups and uninstall:
[docs/INSTALL-LINUX.md](docs/INSTALL-LINUX.md). The release gates and the
hardware-validation status are in [RELEASE.md](RELEASE.md); recorded results
are in [docs/VALIDATION.md](docs/VALIDATION.md). The official support matrix,
including Windows and unsupported combinations, is in
[docs/PLATFORMS.md](docs/PLATFORMS.md).

## Portable layout

```text
C:\Arca\
  arcad.exe
  config\
    arca.toml          server, admin, engine, and volume configuration
    state\             providers, jobs, logs, proposals, docs, curation
  archivio\            managed by Arca
    manifest.json      what the archive is supposed to contain
    00_meta\
      locks\           one lock per complete item
      checksums\
      selections\
      logs\
      backups\         manifest backups
      audit.jsonl      manifest edit audit trail
      provenance.jsonl download provenance
    01_modelli\        models
    02_dataset\        datasets
    03_software\       software and git repositories
```

`config\` is separate from the archive, so configuration can be backed up
without copying weights. The archive can be a different disk or an external
volume.

The directory names `01_modelli`, `02_dataset`, and `03_software` are part of
the on-disk contract. They remain in Italian for compatibility with existing
archives; do not rename them.

## Core concepts

### Empty start

Arca begins with an empty manifest. Items enter the catalog only through an
explicit plan, import, adoption, or download. There is no automatic access to
any pre-existing archive.

### Manifest and locks

`manifest.json` is the plan: IDs, kinds, tiers, targets, revisions, licenses,
file-selection rules, and the archive budget. `00_meta/locks/<id>.json` is the
completion record: the resolved commit, file list, sizes, SHA-256 values, and
download metadata, including canonical source and revision URLs. The lock also
keeps repository facts captured at download time, including the licence declared
in the model card, the gated flag and the archived README/licence files. Locks
are written last, using an atomic replace. An item is complete when it has a
lock; `verify` checks that the recorded files are still present and intact.
The item dialog links to the source page and exact revision when known, and
shows the commit, download time, lock path, and API and file endpoints.

### Volumes

A volume is a root directory containing a manifest and its own `00_meta` and
content folders. Arca supports multiple volumes, but **one item lives entirely
on one volume**. Do not use JBOD, RAID 0, or spanning: losing one disk would
break every item that crossed it. If the same item exists on more than one
volume, Arca prefers the complete copy; ties go to the volume listed first in
`arca.toml`.

A volume can be marked `read_only = true`. Arca indexes and serves it but
refuses downloads, imports, and manifest changes until writes are enabled.
**Admin → Volumes → Add volume** creates a new empty volume or adopts an
existing archive after a read-only check; the configuration write is backed up,
hash-guarded and requires an `arcad` restart. The tab reports per-volume
capacity, archive composition by type and the largest indexed items, with
actions to browse the catalog, plan, add or change write access.

**Volumes** in the top navigation is the read-only storage overview: aggregate
archive size and composition, then per-volume capacity, health, mount state and
the space still free. It links each volume back to the filtered catalog and to
**Admin → Volumes** for changes; the static policy notes live under **How
volumes work**.

### Public plane

The public side is read-only. It serves the catalog, item metadata, published
documentation, file downloads with Range support, and a Hugging Face-compatible
subset, plus a read-only OCI `/v2` registry surface for complete Ollama
bundles. `GET /`, `GET /health`, `GET /v2` and `GET /v2/` are always open. If
`server.token` is set, all other public routes, including OCI manifests and
blobs, require `Authorization: Bearer <token>` or `?token=`.

Complete git items also have a ZIP export: the catalog card and the detail panel
link to `GET /zip/{id}`. Arca builds the archive from the lock's file list,
checks each size before adding it, and caches it under `state/zips/<id>/`; the
endpoint is deliberately limited to `kind = "git"`. Other items are downloaded
file by file. PDFs are served inline with `Content-Disposition: inline`, so a
PDF inside any item opens in the browser's PDF viewer without a save dialog.

Catalog search matches the item id, kind, repository, role, notes, category,
volume, target, revision, tags and the published documentation (summary,
description, tags, highlights, use cases and hardware). Multiple words are
combined with AND; accents are ignored. Search runs in the browser over the
catalog response, not over file contents.

### Admin plane

The admin plane lives in the same web UI but has its own authentication. It is
available only from loopback or with `X-Arca-Admin: <admin-token>`. With a
non-loopback bind and no admin token, the admin plane is disabled.

The interface separates daily acquisition from policy:

- **Downloads** is a first-class workspace with three sections: add & download,
  import from disk, and jobs & queue. It keeps the inspect → review → download
  loop together, including live progress, retries and logs.
- **Admin** holds configuration: overview, plan (capacity & queue plus the
  manifest editor), volumes, sharing, documentation and settings.

A fixed status dock is visible at the bottom of every view. It reports catalog
readiness, the current job (live progress, transfer speed and ETA when they can
be measured, a paused job's saved file counts, or the last outcome), the explicit
queue count and next job, and free space on the primary volume; each block opens
**Catalog**, **Downloads > Jobs & queue**, or **Volumes**. If the server stops
answering, the dock itself reports the outage and retries instead of leaving a
stale ready count on screen. Jobs are polled every two seconds while work is
active and every fifteen seconds when idle. The catalog refreshes itself while
it is visible - every three seconds during active work and every ten seconds
when idle - and immediately when a job finishes, so a new item, a completed
download or a published translation appears without reloading the page.
Unchanged data does not replace the DOM, so filters, search and scroll keep
their position.

### Documentation pipeline

For an item, Arca builds a deterministic fact pack, asks an LLM for a structured
proposal, validates the result in code, and keeps it in staging until a human
approves it. Published documents and curation overlays live under
`config\state\`, not in the archive. The LLM has no write access to the
manifest, locks, or archive files. Generation is proposal-first: an "all items"
or automatic run skips languages that are already published, waiting in a
current pending proposal, or covered by an active documentation job. The admin
table labels pending proposals separately from missing variants and offers
review beside each pending language. Each language is approved separately; a
public card served in the other published language is labelled `fallback`, so a
missing translation is visible instead of silently ignoring the language
selector.

## Adding content

### Download from Hugging Face

Arca has a native Hugging Face client. It resolves a repository revision to an
immutable commit, reads the recursive tree, applies `allow` / `ignore` /
`select` rules, downloads with Range and resume, verifies `Content-Range`,
computes SHA-256 while writing, and writes the lock only after all files pass.
Root-level README, LICENSE, COPYING and NOTICE files are always kept even when
the rules select only weights; `docs` in the manifest adds explicit card paths.
The lock stores the licence and gated flag reported by the source so the P2P
policy does not depend on a live lookup or a hand-edited manifest field.

```powershell
# Show what the core tier would download
.\arcad.exe --config .\config\arca.toml plan --tier core

# Download the selection, four files at a time
.\arcad.exe --config .\config\arca.toml download --tier core --jobs 4

# Single item, preview only
.\arcad.exe --config .\config\arca.toml download --only my-model --dry-run
```

A lock means the item is complete. Existing files with the right size are
reused. Use `--update` to resolve a new upstream revision, or `--force` to
ignore locks and space checks and replace bad files. Gated repositories need an
Hugging Face token in `arca.toml` or in the configured environment variable.

Open **Downloads** in the top navigation. **Add & download** is the guided
path: paste a Hugging Face model or dataset link, or an `org/model` shorthand,
an Ollama link, or a git remote. Inspect the source, review the manifest diff,
then choose **Add & download** to write the manifest entry and queue a normal
job, or **Add to list** to write only the manifest entry. The JSON manifest
editor stays available under **Admin > Plan > Manifest** for bulk edits.

### Download Ollama bundles

Paste an `https://ollama.com/library/...` link, a bare `name:tag`, an
`ollama://...` reference or a registry manifest URL into the same review. Arca
resolves the tag through the OCI registry and lists the available platform
variants; `variant` selects `os/arch`, an explicit variant suffix or a full
manifest digest, and otherwise Arca prefers `linux/amd64`, then `linux/arm64`,
then the first entry. The archive receives the complete bundle: weights,
template, parameters, system prompt, licence, config and the exact manifest
bytes. Every layer digest and size is verified before the lock. The lock records
`repo_type = "ollama"` and the bundle facts; a tag change creates a new release
instead of overwriting the old descriptor. `ollama.com`, `registry.ollama.ai`
and other `ollama.ai` subdomains are allowed by default; private or additional
hosts are configured in `[registry]`. See
[docs/CONFIGURATION.md](docs/CONFIGURATION.md#ollama-and-oci-registries).

Downloading and the manifest are deliberately distinct:

- a **manifest entry** says what Arca should have;
- a **lock** is written only after a job verifies every file and proves the item
  complete;
- **downloaded files** are the bytes on disk. A catalog item with a manifest
  entry but no lock is shown as planned, not complete.

Example:

1. Open `http://127.0.0.1:8080/#downloads/web`.
2. Paste `https://huggingface.co/hf-internal-testing/tiny-random-bert/tree/main`.
3. Check the suggested id `tiny-random-bert`, target
   `01_modelli/01_llm/tiny-random-bert` and revision `main`, then press
   **Inspect**.
4. Review the commit, licence, size and manifest diff, then choose
   **Add & download**.
5. Follow the job in **Jobs & queue** in the same workspace; pause, resume,
   cancel, retry or open its log there. Pausing keeps the `.arca-part` files.
   On resume Arca re-reads them to seed the SHA-256 check before sending Range;
   the job view reports that phase and the bytes already on disk, so the bar
   continues from partial progress instead of restarting at zero.
6. For a git remote, paste the repository URL instead; Hugging Face inspection
   is skipped and the same manifest review applies. For an Ollama link, the
   review shows the manifest digest, platform variants and bundle facts.

Git items are cloned with `git`, which must be available in `PATH`. Manual
items are catalog entries that are populated by import rather than download.

### Pull an Ollama bundle on a runner

`arcad runner pull` writes an archived Ollama bundle into the local Ollama store
without contacting the Ollama cloud:

```text
arcad runner pull arca://qwen2.5-coder:1.5b --server http://192.168.1.10:8080
ollama run arca/qwen2.5-coder:1.5b
```

The client reads the public API, verifies every blob against the lock, writes
the exact manifest last, reuses blobs that are already present and resumes a
partial blob with a `Range` request. The optional tag names the local store tag;
Arca currently serves the current release of the item. `--dry-run` prints the
plan, `--json` prints a machine-readable report and `--verify` re-hashes existing
blobs. The default store is `OLLAMA_MODELS` or `~/.ollama/models`; see
[docs/RUNNER.md](docs/RUNNER.md) for the layout, limitations and the recorded
live test.

A recent Ollama client can also pull the same bundle through Arca's read-only
OCI `/v2` endpoint:

```text
ollama pull --insecure 192.168.1.10:8080/arca/qwen2.5-coder:1.5b
ollama run 192.168.1.10:8080/arca/qwen2.5-coder:1.5b
```

Plain HTTP needs `--insecure`. Ollama 0.40.25 has no documented option for a
static registry token, so an Arca with the runner token enabled needs
`arcad runner pull` or a reverse proxy that adds the header. See
[docs/OCI.md](docs/OCI.md).

### Import local files

`import` brings in models or datasets that were downloaded elsewhere, without
downloading them again.

| Mode | Use when | Behavior |
|---|---|---|
| `adopt` | The folder is already inside the volume | No copy; target is derived from its location |
| `copy` | The folder is outside the volume | Copies files and verifies SHA-256 |
| `move` | The source should be emptied | Moves or copy-verifies, then removes the source |
| `hardlink` | Source and target are on the same volume | Links files without duplicating bytes |

```powershell
# Folder already inside the volume: adopt in place
.\arcad.exe --config .\config\arca.toml import `
  --id my-model --source .\archivio\01_modelli\my-model

# External folder: copy and verify
.\arcad.exe --config .\config\arca.toml import `
  --id my-model --source E:\downloads\my-model `
  --target 01_modelli/my-model --mode copy

# Inspect first, then import without prompting
.\arcad.exe --config .\config\arca.toml import `
  --id my-model --source E:\downloads\my-model `
  --target 01_modelli/my-model --mode copy --dry-run
```

Import hashes every file, deduplicates against existing locks, refuses folders
with incomplete downloads (`.arca-part`, `.incomplete`), and writes the lock
last. `--force` bypasses the duplicate check and moves conflicting destination
files to `.bad-<timestamp>` quarantine. See [docs/CLI.md](docs/CLI.md) for all
modes and safety rules.

**Downloads > Import from disk** exposes the same modes with preview and
confirmation. Its folder browser lists Windows drives or Linux roots and shows
a metadata-only total size for the open folder, so an empty or unfinished source
is obvious before hashing. Selecting a source proposes an ID and a destination
from its layout (`01_modelli/...`, `02_dataset/...`, or the last model folder
and format); the destination remains editable. The same section scans a folder
read-only: for an Arca archive it lists every manifest item with its repository,
target, revision, and lock; for a plain folder it lists the model, dataset, and
git folders it recognizes. You can select all or only some items, choose the
volume and hardlink/move, and queue one verified import job per item. Nothing is
written until the import is confirmed. When the source is another Arca archive,
its manifest and locks provide the repository, revision, and commit for the
imported items.

Import jobs report live progress with bytes and file counts, first while
hashing and then while copying, linking, moving, or adopting. The import section
shows the active bar, and **Downloads > Jobs & queue** keeps a live queue that
refreshes while work is running, so a long verification no longer looks
stalled.

### Adopt an existing archive

An existing Arca archive can become a volume without copying weights:

```powershell
.\arcad.exe adopt --config .\config\arca.toml --id legacy --root E:\archive
```

`adopt` reads `manifest.json` and the locks, adds a `[[volumes]]` block, and
backs up the configuration if it already exists. The volume starts read-only:
Arca indexes and serves it but does not download, rewrite the manifest, or write
locks. No file in the adopted archive is touched. Restart Arca after adoption.
When you are ready to allow writes, set `read_only = false` in the volume block
or pass `--writable` during adoption.

### Manage from the web UI

The public page is for browsing the catalog and downloading files. The rest of
the interface is organized by task:

**Downloads** (top navigation) is the acquisition workspace:

- **Add & download**: paste a Hugging Face model/dataset link, an Ollama link or
  a git remote, inspect commit, licence, size and platform variants, review the
  manifest diff and budget, then add the item and optionally queue the download.
  **Add to list** writes only the manifest entry; **Add & download** also queues
  a job.
- **Import from disk**: preview and apply a local import with a folder browser,
  manage external sources, and run read-only scans of local folders or Arca
  archives with selectable candidates.
- **Jobs & queue**: a live queue with byte and file progress for download,
  verify, index, documentation, and import jobs, plus a status filter with
  counts and pause, resume, cancel, retry, and logs. The same section starts
  downloads for manifest entries that have no lock yet.

**Admin** holds configuration and policy:

- **Overview**: archive, provider, job, proposal, and documentation status with
  workflow shortcuts and the setup checklist (volume, optional Hugging Face
  token, engine/provider, optional sharing, first item).
- **Plan**: two sub-pages. **Capacity & queue** previews the `arcad plan`
  selection for a tier, kind, category, or explicit IDs, inspects free space and
  budget, then queues download or verification for exactly those items; force,
  git update, and SHA256 verification are available before queueing.
  **Manifest** adds, edits, or retires manifest entries with a field-by-field
  diff, HF metadata inspection, budget and space checks, manifest backup, and
  audit. An upsert that would replace an existing entry asks for confirmation.
- **Volumes**: capacity and free space per volume, archive composition by type
  as doughnut charts, storage totals from the index, largest items, and actions
  to browse the catalog, plan for the volume, add an item, or switch between
  writable and read-only. Adding or adopting a volume still requires a restart.
- **AI providers** under **Settings**: connect an LLM provider once and pick
  models from the list it exposes. Arca reads OpenAI-compatible `/v1/models`
  metadata and, on Ollama hosts, the native `/api/tags` and `/api/show`
  endpoints. The normalized catalog (context window, modalities, tools,
  reasoning, JSON, embeddings, parameter size, quantization) is cached in
  `state\control.json`. Task model rows are dropdowns with capability badges,
  and **Refresh models** updates the cache on demand. Connecting or testing a
  provider saves its form first. A task tries its selected provider, then the
  configured fallback list; when that list is empty, the other enabled
  providers are tried as a last resort.
- **Settings**: a single configuration area with Access & security (bind,
  runner and admin tokens), Hugging Face (endpoint and token), Download engine,
  AI providers, Sharing, Documentation and Advanced. Tokens are write-only and
  show whether they are set and where they come from. Access and Advanced edits
  validate the complete TOML, back it up, and use a base hash; a restart is
  requested where the runtime needs one. Rare settings stay visible in
  **Advanced** instead of hidden menus.
- **Update check**: when the admin console opens, the server reads the public
  GitHub release feed and shows an admin-only banner plus an **Updates** card
  under **Settings > Advanced** when a newer `arcad` exists. The card links
  to the release page, the archive for the running platform, its SHA-256
  sidecar and `SHA256SUMS`, with platform-specific manual upgrade steps. Arca
  never downloads or replaces the binary. Results are cached for 24 hours in
  `state/update.json`; an offline check keeps the last known result.
- **Documentation**: per-item documentation status and generation beside the
  staged proposals; approve or reject each language separately. The section
  shows the latest documentation job, its progress and any provider error, so a
  failed generation is visible without opening the queue.
- **Sharing**: **experimental, keep it off until further notice.** When enabled
  for testing, the tab turns peer-to-peer sharing on or off with the global
  switch, opts in per item, starts, pauses, resumes, stops or cancels sessions,
  backfills piece metainfo, downloads a fresh item from a magnet link or info
  hash, and shows live counters, reachability and bounded peer/endpoint detail.
  The header shows a **P2P** chip only while the global switch is on.
  Configuration lives under **Settings > Sharing** (common keys) and
  **Advanced** (raw TOML).


## Hugging Face compatibility

Arca implements a subset of the Hugging Face Hub API. A client can use Arca as
its endpoint:

```powershell
$env:HF_ENDPOINT = "http://127.0.0.1:8080"
# If Arca has a runner token, use that same token:
# $env:HF_TOKEN = "<arca-token>"

hf download org/model-name --local-dir C:\models\model-name
```

Only complete items with a lock are served. `main`, a full commit, and commit
prefixes of at least seven characters are accepted. Model and dataset routes
are separate: a dataset is not visible under `/api/models/` and vice versa.
Note that `hf` creates a `.cache\huggingface` directory inside `--local-dir`;
this is normal client behavior.

The compatible routes and their exact behavior are documented in
[docs/API.md](docs/API.md).

## Security model

- **The public distribution is read-only.** There are no public upload, delete,
  or manifest endpoints.
- **The admin plane is separate.** Use a dedicated admin token; otherwise it is
  reachable only from loopback. With a non-loopback bind and no admin token, it
  is disabled.
- **Runner and admin tokens are separate.** If both are enabled, admin requests
  need both credentials. See [docs/API.md](docs/API.md).
- **Arca serves plain HTTP.** There is no built-in TLS. Do not expose it to the
  Internet without a TLS-terminating reverse proxy and authentication. The HTTP
  server defaults to loopback (`127.0.0.1:8080`); any non-loopback sharing or
  wide exposure requires the reverse-proxy/firewall contract in
  [docs/SHARING.md](docs/SHARING.md#exposure-and-reverse-proxyfirewall-contract),
  with the admin plane kept off untrusted networks.
- **Licenses still apply.** Model licenses, dataset terms, and gated-repository
  rules remain in force on a LAN. Arca does not bypass gating. Sharing blocks
  items marked non-redistributable, blocks gated/conditional/undeclared items
  and items without an archived README or licence file in wide mode, and
  requires an explicit per-item acknowledgement before seeding unverified terms
  on a LAN. The policy reads manifest fields first, then the source metadata
  stored in the lock. See [docs/SHARING.md](docs/SHARING.md).
- **Query-string tokens are a convenience.** They can leak through browser
  history and copied links; scripts should use the `Authorization` header.
- **The LLM cannot write the archive.** It produces proposals; code validates
  them and a human approves them.
- **Sharing is opt-in and off by default.** Enabling it is a per-item operator
  action; no listener or discovery traffic starts otherwise. The launch gate
  stays closed under the default `trust.mode = "local_only"` (wide mode and
  public DNS-seed/DHT discovery are rejected; static/private peers are the
  pilot path). The trust layer enforces RSA-4096 RSA-PSS/SHA-256 publisher
  signatures, content roots, trust policy, verification before use, quarantine
  and key lifecycle; per-item trust status (`unsigned`, `unverified`,
  `verified`, `revoked`, `retired`, `tampered`, `quarantined`) is surfaced in
  the CLI, item API, admin trust view and UI. The staged gate decision opens
  `lan_trusted` for explicit trusted static/private LAN pilots; `strict` and
  wide/untrusted-peer support remain closed pending the named gates (including
  a production seed/operator service) in
  [`specs/trust-layer/release-gate.md`](specs/trust-layer/release-gate.md).
  Sharing has process-wide connection/rate bounds, counts-only discovery
  metrics on the admin plane, and session-gated DHT announce (seed sessions
  only, trusted/verified items, explicit `wide` + `strict`, effective listener
  port, bounded cooldown); the seed operator readiness contract is documented
  without shipping a seed server. See [RELEASE.md](RELEASE.md) for the full
  phase status and residual release conditions.
- **What is signed, and what is not.** Publisher signatures cover the canonical
  lock payload (item id, repo, commit, requested revision, total bytes, content
  root, file list/hashes and `signed_at`) in the separate
  `00_meta/trust/items/<id>.json` sidecar, and the `.arcalink` descriptor
  envelope. The item target path and publisher display name are intentionally
  excluded; the manifest, `arca.toml`, SHA-256 hashes alone, archive bytes and
  release binaries are not publisher-signed. Release assets carry SHA-256
  checksums but no maintainer signature. A signature proves provenance from a
  trusted key, not that content is safe to load or legally redistributable; no
  external security audit is claimed.

## Build from source

Requirements: a Rust toolchain. Git is needed only for `git` items. The web UI
is embedded in the binary with `include_str!`, so there is no Node.js or static
asset build step.

```powershell
cargo build --locked --release
cargo test
.\build.ps1
```

```bash
./build.sh
```

`build.ps1` and `build.sh` run the locked release build and leave the executable
at `target\release\arcad.exe` or `target/release/arcad`. Nothing in the project
directory is copied into a distribution; for Windows, copy only the executable
to start a portable instance. On Windows the binary uses the static CRT and
does not require the Visual C++ Redistributable. On Linux, use the installer
above so the service, paths and permissions are created correctly.

Linux and Raspberry Pi packaging is included since 0.4.0; recorded validation
is in [docs/VALIDATION.md](docs/VALIDATION.md) and the remaining release gates
are in [RELEASE.md](RELEASE.md). Docker packaging and a Windows service
installer remain on the roadmap.

## Documentation

| Document | Contents |
|---|---|
| [docs/CLI.md](docs/CLI.md) | Complete command reference, import modes, plan/download/verify behavior |
| [docs/API.md](docs/API.md) | Public API, Hugging Face compatibility, admin endpoints, authentication |
| [docs/CONFIGURATION.md](docs/CONFIGURATION.md) | TOML reference, tokens, volumes, budget, state, data layout, operations |
| [docs/PLATFORMS.md](docs/PLATFORMS.md) | Official Windows, Linux and Raspberry Pi support matrix, branch and version policy |
| [docs/INSTALL-LINUX.md](docs/INSTALL-LINUX.md) | Linux and Raspberry Pi installation, HDD setup, systemd, upgrades, backups |
| [docs/SHARING.md](docs/SHARING.md) | Opt-in sharing operations, licence guardrails, discovery and limits |
| [docs/DISCOVERY.md](docs/DISCOVERY.md) | Opt-in DNS, DHT and PEX discovery configuration |
| [docs/METAINFO.md](docs/METAINFO.md) | Piece metainfo, swarm identity and backfill |
| [docs/nat-traversal.md](docs/nat-traversal.md) | Opt-in UPnP-IGD, NAT-PMP and PCP reachability |
| [docs/RUNNER.md](docs/RUNNER.md) | Pull an archived Ollama bundle into a local store |
| [docs/OCI.md](docs/OCI.md) | Read-only OCI `/v2` endpoint for stock Ollama clients |
| [docs/VALIDATION.md](docs/VALIDATION.md) | Recorded final validation for Windows, Linux, aarch64 and the sharing stack |
| [docs/RELEASE-NOTES.md](docs/RELEASE-NOTES.md) | What changed in 0.7.1, 0.7.0, 0.6.0 and 0.5.0, operator surface and known limitations |
| [RELEASE.md](RELEASE.md) | Release phases, gates, test matrix, risk register and checklist |
| [SECURITY.md](SECURITY.md) | Security model, reporting and residual risks |
| [PLAN.md](PLAN.md) | Architecture, phases, principles, and open design questions |
| [specs/versioned-registry/](specs/versioned-registry/README.md) | Partially implemented versioned registry: releases, blobs, aliases, Ollama source, runner pull and read-only OCI `/v2`; mirror and papers planned |
| [CHANGELOG.md](CHANGELOG.md) | Release history |

## Status and roadmap

Arca is **work in progress** and pre-1.0: interfaces, storage behaviour and the
operator surface can still change. Peer-to-peer sharing is **experimental** and
must stay disabled until further notice; everything else described here works
without it.

The current release line is **0.7.1**. It includes the empty-start portable
layout, manifest and lock contracts, native Hugging Face downloads, local import
and archive adoption, bulk import from a read-only source scan, multi-volume
serving, the Hugging Face-compatible API, the read-only public server with inline
PDF reading and git ZIP export, tokenized catalog search, the admin console, job
queue, documentation pipeline, the folder browser, Linux and Raspberry Pi
systemd packaging, and an opt-in sharing runtime with manifest-based
redistribution guardrails.

The **0.7.0** line adds the Ollama runner path: `arcad runner pull` verifies and
writes a complete bundle into the local Ollama store and resumes an interrupted
blob, and the read-only OCI `/v2` endpoint serves the current release to a stock
Ollama client. It also adds the manual update check, applies the archived-file
sandbox CSP on every file route, and uses the singular Italian status for one
completed item. The **0.7.1** maintenance release changes only the repository
addresses and the update-check target; it adds no features. The **0.6.0** line
consolidates configuration in **Settings**:
access and security, Hugging Face access, download engine, AI providers,
sharing, documentation and a visible Advanced section. Tokens are write-only and
report their source, the Hugging Face token and endpoint apply without a
restart, and the CLI reads the same `state/control.json` as the console. Common
sharing keys have a structured form, raw `[sharing]` TOML stays in Advanced, and
Overview opens with a setup checklist. The **0.5.0** line reorganized the admin
console around the real workflow and turned **Volumes** into a capacity view
with a volume filter in the public catalog. The **0.4.0** line added volume
management, the global sharing switch (off by default) and the review-first Add
& download flow.

The current program is a **versioned, pull-only local registry** between
upstream sources and LAN runners. It adds immutable releases, SHA-256 blobs,
aliases, an Ollama source with the complete bundle, a runner client that writes
the local Ollama store, volume mirroring and state backup, git history and paper
metadata. It is additive: the current manifest, locks, item APIs and public file
routes keep working. The design and phased plan are in
[`specs/versioned-registry/`](specs/versioned-registry/README.md). The release
layer, retention snapshots, the additive blob store, the Ollama source, the
runner pull client and a read-only OCI `/v2` endpoint are implemented:
immutable descriptors, aliases, synthetic releases for old locks, an admin
backfill, hardlink/copy snapshots before an update, per-artifact retention with
pinning, content-addressed objects with previewed garbage collection, complete
Ollama bundles with every layer and the exact manifest bytes, a client that
verifies and writes the local Ollama store, and a registry surface that lets a
stock Ollama client pull the current release over plain HTTP. The mirror, git
history and papers are not implemented yet.

One `main` branch and one version cover Windows, Linux and Raspberry Pi. The
support status and the evidence behind it are in
[docs/PLATFORMS.md](docs/PLATFORMS.md). The recorded validation is in
[docs/VALIDATION.md](docs/VALIDATION.md): the 0.7.0 release build and runner
records, the 0.6.0 WIP re-release asset and live-server verification, the earlier
Settings browser run, the 0.5.0 Windows E2E and 69-check browser run plus the
full Rust suite, and the earlier 0.4.0 admin run, Linux x86_64, Docker
interoperability, crash-recovery, native arm64 smoke and 0.3.0 network-flow
records. The physical Raspberry Pi, 10 TB disk, power-loss, restore and 72-hour
soak gates remain open and are not claimed.

Not implemented yet:

1. Per-runner ACLs and token-aware OCI client authentication. The read-only
   `/v2` endpoint exists, but a stock Ollama client cannot send Arca's static
   runner token.
2. Volume mirroring and automated state backup.
3. Git history, LFS and submodules; paper and engine artifact metadata.
4. Multi-location deduplication by SHA-256, with one catalog entry and several
   locations.
5. A Windows service installer and Docker images. The Windows path is
   portable-only; the Linux/Raspberry Pi systemd packaging is included in this
   release. See [packaging/windows/README.md](packaging/windows/README.md).
7. The Trust layer: content roots, RSA-4096 RSA-PSS/SHA-256 signed locks, a
   `.arcalink` descriptor, trust policy, verification before use, quarantine and
   key lifecycle. Implemented and gated by the trust-layer release gate; see
   [`specs/trust-layer/release-gate.md`](specs/trust-layer/release-gate.md).
8. A supported public sharing plane. The sharing runtime exists and is opt-in,
   per-item and disabled by default; only the explicit `lan_trusted` trusted
   static/private LAN pilot is opened by the staged gate, and strict/wide
   untrusted-peer support remains closed pending the named gates in the release
   report.

New items continue to come from Hugging Face, local imports, and adopted
archives. Sharing is an additional source, never the only one.

## Contributing

Contributions are welcome. Start with [PLAN.md](PLAN.md) for the design
constraints. Changes must preserve the stable archive layout, manifest and lock
compatibility, the read-only public plane, and the separation between public
and admin access.

## License

Arca's source code is released under the MIT license; see [LICENSE](LICENSE).
Models, datasets, and software stored in an archive keep their own licenses.

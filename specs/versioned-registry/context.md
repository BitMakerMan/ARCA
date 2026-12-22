# Context: what Arca is today

This document records the baseline studied on 2026-12-22, before any code change
for the versioned-registry program. It is intentionally specific about files and
contracts so a later session does not have to rediscover them.

## One executable, three planes

- `arcad` is a single Rust binary with the HTTP server, embedded web UI, admin
  console, download engine, index, documentation pipeline and import.
- Configuration lives in `config/arca.toml` and `config/state/`.
- The archive is data: `manifest.json`, `00_meta/` and the content folders
  `01_modelli/`, `02_dataset/`, `03_software/`.
- The public plane is read-only. The admin plane is separate and protected by
  loopback or `X-Arca-Admin`.
- There is no database and no external runtime.

## Volumes

`src/config.rs` defines volumes as `id`, `root`, `read_only`. A volume is a root
directory with its own `manifest.json` and `00_meta/`.

- One item lives entirely on one volume. There is no JBOD, spanning or RAID
  assumption.
- If the same item appears on several volumes, the index prefers the complete
  copy and breaks ties by volume order.
- A volume can be adopted read-only. Adding or adopting a volume requires a
  restart because the running process keeps its startup configuration.
- Relative locks make a whole-volume move safe after updating `root`; moving
  individual item directories is not safe.

These rules are non-negotiable and the release model must preserve them.

## Manifest and lock

`src/archive.rs` defines `Manifest` and `ManifestItem`:

- `schema = 1`;
- item fields include `id`, `kind` (`model`, `dataset`, `git`, `manual`), `repo`,
  `revision`, `target`, `tier`, `license`, `gated`, `redistributable`, `format`,
  `size_gb`, `allow` / `ignore` / `select`, `docs`, `tags`;
- `target` is relative to the volume root and is validated as a safe relative
  path.

`Lock` is the completion proof:

- `id`, `repo`, `repo_type`, `commit`, `revision_requested`, `downloaded_at`;
- `source_url` and `source_revision_url` (added in the current line, derived for
  old locks);
- `target`, `total_bytes`;
- `files: [{path, size, sha256}]`;
- optional `selection`, `repo_meta`, piece fields and `info_dict`.

Locks are written last, atomically. A lock present means the files were complete
at that time; `verify` checks them again. A manifest entry without a lock is a
plan, not content.

## Download engine

`src/engine.rs` implements:

- Hugging Face resolution (`repo_info`, tree, revision to immutable commit);
- Range/resume, retry, concurrency and bandwidth limits;
- SHA-256 computed while writing, not trusted from the source;
- free-space and reserve checks per volume;
- lock and provenance written only at the end;
- `--update` to resolve a new upstream revision and `--force` to replace files;
- git clone via the system `git`, currently `--depth 1` plus
  `fetch --depth 1` / `reset --hard` for updates;
- manual items and import.

The target directory is the primary copy. There is no content-addressed blob
store. An update replaces the current target; the previous version is not kept
unless the operator made an external copy.

## Import

`src/import.rs` supports `adopt`, `copy`, `move` and `hardlink`, hashes every
file, deduplicates against existing locks, rejects incomplete downloads
(`.arca-part`, `.incomplete`), quarantines conflicts with `.bad-<timestamp>` and
writes the lock last. Import can inherit provenance from another Arca archive.

Import is a natural producer of releases: it already knows the file hashes,
source and mode. It currently has no release descriptor.

## Index and catalog

`src/index.rs` builds an in-memory `ArchiveIndex` from the manifests and locks on
the configured volumes. An `Item` exposes catalog metadata, effective licence,
gated/redistributable flags, volume, target, size, file count and files. It also
derives source links for old locks.

The index is a cache, not the source of truth. Deleting `state/` does not lose
the catalog; it loses jobs, docs, proposals, providers and sharing state.

## Public distribution

`src/server.rs` exposes:

- `GET /`, `/health`, `/api/catalog`, `/api/items/{id}`, `/api/docs/{id}`;
- `GET /files/{id}/{path}` with Range, ETag and SHA-256 headers;
- a Hugging Face-compatible subset under `/api/models/...` and
  `/api/datasets/...` (repo info, refs, tree, paths-info, resolve);
- a fallback that serves the embedded UI.

Only complete items with a lock are served. The public plane has no write
endpoints. The runner token protects public routes except `/` and `/health`.

These routes are compatibility contracts. The release layer must add routes, not
change the meaning of the existing ones.

## Jobs and admin

`src/jobs.rs` has a persistent queue with `queued`, `running`, `paused`, `done`,
`failed`, `cancelled`; pause is cooperative and preserves `.arca-part` files.
Jobs cover download, verify, index, import, documentation and sharing actions.
`src/admin.rs` exposes the admin routes and the embedded UI drives them.

New work (release backfill, mirror, Ollama download, GC) can be ordinary jobs,
but the queue must not report queued/paused work as active progress.

## Documentation

`src/docs.rs` builds a deterministic fact pack, asks an LLM for a structured
proposal, validates it, stages it and requires human approval. “All items” and
automatic runs skip published variants, current pending proposals and variants
covered by active docs jobs. Published docs live under `state/docs/`, not in the
archive.

The release layer gives the docs fact pack more to describe (release history,
aliases, integrity, source, licence), but the LLM still never writes the archive.

## Sharing and licence policy

`src/sharing/policy.rs` and `docs/SHARING.md` evaluate:

- `license`: manifest value when declared, otherwise repository metadata from the
  lock;
- `gated`: manifest or lock, fail-closed;
- `license_files`: archived README/licence/notice files;
- `redistributable`: manifest-only; unknown for lock-only items.

The LAN policy requires an acknowledgement for gated, conditional, unknown or
undeclared licences; wide mode is blocked. The same policy must gate mirroring
and runner distribution. A mirror is a distribution channel.

## Ollama today

Ollama appears only as an **LLM provider**:

- `src/llm.rs` discovers models from `/api/tags` and `/api/show` and normalizes
  context window, modalities, parameters and quantization;
- the admin Settings > AI providers page stores the catalog in
  `state/control.json`;
- no code downloads model bundles from Ollama and no code writes the Ollama
  store.

The README lists “Ollama bundle import from local blobs and manifests” as not
implemented. The string `ollama` in `control.rs` and `docs.rs` is provider
configuration, not a model source.

## Git today

`src/engine.rs` runs `git clone --depth 1` for a new item and
`git fetch --depth 1` plus `reset --hard` for an update. The lock records the
commit and the target; the file array may be empty. There is no bare mirror, no
tag retention, no LFS handling, no submodule policy and no per-release worktree.

This is enough to serve a current working tree, not to preserve versions.

## Vocabulary

| Term | Meaning in this program |
|---|---|
| Artifact | The logical project (`qwen2.5-coder`, `llama.cpp`, a paper). Stable across versions. |
| Release | An immutable version of an artifact, identified by a source digest/commit or a canonical manifest digest. |
| Blob | A file addressed by its SHA-256, potentially shared by many releases. |
| Alias | A mutable name (`latest`, `7b`, `Q4_K_M`, `v1.2.0`) pointing at a release. |
| Item | The existing manifest entry and compatibility view. It remains the unit of one-volume placement and public serving. |
| Target | The relative directory where the current item is materialized. |
| Lock | The existing completion proof for an item. It remains valid and authoritative for “these files were complete”. |
| Materialization | A local view of a release: the target directory, a snapshot, a hardlink tree or a blob-backed view. |
| Runner | A LAN machine that pulls blobs from Arca and executes the model locally. |

## Gaps this program must close

1. No artifact/release/blob/alias model; one current lock per item.
2. No retention of previous versions across `--update`.
3. No content-addressed store and no deduplication by SHA-256.
4. No multi-location catalog entry for the same content.
5. No Ollama source, bundle import or runner client.
6. No mirror, no state backup orchestration, no hardware-transplant runbook.
7. No git history, LFS or submodule preservation.
8. No paper/engine artifact kinds or metadata.
9. No per-runner ACL or pull audit.
10. No release-aware catalog filters or item detail.

## Compatibility contracts to preserve

- manifest schema 1 and lock schema 1 remain readable and writable by older
  Arca versions where possible;
- item IDs, targets and relative lock paths stay valid;
- existing `/api/catalog`, `/api/items`, `/files`, `/api/models`, `/api/datasets`
  behavior stays unchanged;
- read-only volumes are never written during index or backfill;
- the public plane remains read-only and the admin plane remains separate;
- one item never spans volumes;
- licences and gating are never bypassed.

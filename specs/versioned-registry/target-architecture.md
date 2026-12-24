# Target architecture

This is the proposed design, not an implemented contract. It is additive: the
existing manifest, lock, item and public API remain the compatibility surface;
the release layer is a new sidecar that can be introduced incrementally.

## 1. Principles

1. **Pull-only.** Arca serves; runners pull. Arca never pushes content and never
   writes into a runner store.
2. **Immutable releases, mutable aliases.** A release is never rewritten. A tag
   or `latest` can move to another release.
3. **Content is addressed by SHA-256.** The same bytes are stored once per volume
   where the filesystem allows it.
4. **One item, one volume.** A release can have locations on several volumes
   later; an individual item still lives entirely on one volume.
5. **Compatibility first.** Old archives remain readable and servable without a
   migration step that rewrites files.
6. **No implicit deletion.** Retention and garbage collection are explicit,
   previewed and audited.
7. **Licences travel with content.** Mirroring and runner distribution use the
   same licence/gated/redistributable policy as sharing.

## 2. Data model

### Artifact

The logical project. Examples:

```text
qwen2.5-coder
llama.cpp
meta-llama/Llama-3.1-8B
paper:10.48550/arXiv.1706.03762
```

An artifact has a stable ID, a kind (`model`, `dataset`, `git`, `engine`,
`paper`), catalog metadata and a set of releases. The current manifest item is a
compatibility view of one artifact on one volume. The artifact ID defaults to
the item ID, so existing archives do not need a new identifier.

### Release

An immutable version. The release ID is one of:

- the source commit for Hugging Face models/datasets and git;
- the OCI manifest digest for Ollama bundles;
- the SHA-256 of a canonical release manifest for imports, manual items and
  anything without a source digest.

The canonical release manifest excludes volatile fields such as `created_at`,
`last_verified_at` and materialization details. That makes the ID reproducible.

### Blob

A file addressed by SHA-256. A release lists blobs with a role:

| Role | Use |
|---|---|
| `weights` | Safetensors, GGUF, model shards. |
| `config` | Model config, generation config, OCI config. |
| `tokenizer` | Tokenizer files. |
| `template` | Ollama template layer. |
| `params` | Ollama parameters layer. |
| `system` | Ollama system prompt layer. |
| `license` | Licence, README, notice. |
| `manifest` | Exact OCI/Docker manifest bytes. |
| `data` | Dataset shards or generic payload. |
| `source` | Source archive or repository snapshot. |
| `binary` | Engine release asset. |
| `metadata` | Paper metadata, sidecars. |
| `other` | Anything not classified. |

The role is a hint for the UI and the runner. It is not a security boundary.

### Alias

A mutable pointer managed per artifact:

```json
{
  "schema": 1,
  "artifact": "qwen2.5-coder",
  "aliases": {
    "latest": "sha256:abc...",
    "7b": "sha256:def...",
    "Q4_K_M": "sha256:def..."
  }
}
```

Aliases are not the source of truth for a runner that wants reproducibility. A
runner can pin a release ID. Following `latest` is an explicit choice.

Aliases are stored per volume so they travel with the content. If the same
artifact has aliases on several volumes, the index resolves the conflict by
volume order and reports a warning; a global alias override in `state/` is a
later option. The first implementation should avoid silent last-writer-wins.

### Item

The existing manifest entry stays:

- it is still the unit of one-volume placement;
- it still has a `target` and a current lock;
- it still powers `/api/catalog`, `/api/items`, `/files` and the HF-compatible
  routes;
- new optional fields can point at an artifact and a current alias.

Multiple releases of the same item coexist as release descriptors and snapshots;
the manifest item points at the current one. A future `variants` list can expose
side-by-side releases without changing the item ID.

## 3. On-disk layout

Per volume, additive:

```text
<volume>/
  manifest.json
  00_meta/
    locks/<id>.json                     existing, authoritative completion proof
    releases/
      <artifact-key>/
        <release-key>.json              immutable release descriptor
    snapshots/
      <artifact-key>/
        <release-key>/...               optional hardlink/copy snapshot
    aliases/
      <artifact-key>.json               mutable alias map
    objects/
      sha256/ab/<hex>                   content-addressed blobs (phase 2)
    provenance.jsonl                    existing append-only log
    ...
  01_modelli/
  02_dataset/
  03_software/
```

`artifact-key` and `release-key` are filesystem-safe names, not the logical IDs.
Item IDs already use letters, numbers, dot, hyphen and underscore, so they are
safe; a release ID such as `sha256:abc…` must be stored with a key such as
`sha256-abc…` because Windows forbids `:` in file names. A DOI or repository name
with `/` is sanitized the same way. The JSON descriptor keeps the logical
`artifact` and `release` values.

The descriptor lives on the volume that holds the content. The index merges
descriptors from all volumes. `state/` remains for jobs, docs, proposals,
providers and UI state; it is not the source of truth for releases.

A release descriptor:

```json
{
  "schema": 1,
  "artifact": "qwen2.5-coder",
  "release": "sha256:0123...",
  "kind": "model",
  "created_at": "2026-12-22T10:00:00Z",
  "source": {
    "type": "ollama",
    "url": "https://ollama.com/library/qwen2.5-coder:7b",
    "repo": "library/qwen2.5-coder",
    "revision": "7b",
    "manifest_digest": "sha256:0123..."
  },
  "format": "gguf",
  "quantization": "Q4_K_M",
  "parameters": "7B",
  "context_length": 32768,
  "license": "Apache-2.0",
  "license_source": "repository",
  "gated": false,
  "redistributable": true,
  "total_bytes": 4680000000,
  "files": [
    {
      "path": "model.gguf",
      "size": 4670000000,
      "sha256": "ab...",
      "role": "weights",
      "blob": "sha256:ab..."
    }
  ],
  "available": true,
  "materialization": {
    "volume": "archivio",
    "target": "01_modelli/01_llm/qwen2.5-coder",
    "mode": "hardlink"
  },
  "compatibility": {
    "item": "qwen2.5-coder",
    "lock": "00_meta/locks/qwen2.5-coder.json"
  }
}
```

Materialization modes:

| Mode | Meaning |
|---|---|
| `target` | The target directory is the only copy; no snapshot. |
| `snapshot` | A hardlink/copy snapshot exists under `snapshots/<artifact-key>/<release-key>`. |
| `blob` | The target is hardlinked/reflinked from the object store. |
| `copy` | The target is a verified copy of the object store (no hardlink support). |
| `metadata` | Only the descriptor remains; content is not available locally. |
| `external` | Content is adopted in place from an external archive. |

## 4. Release lifecycle

### New download

1. Resolve the source to an immutable revision and a file list.
2. Download/verify files with the existing engine.
3. Write the lock last: it remains the completion proof.
4. Write the release descriptor and alias map immediately after the lock. They
   are derived metadata, not the completion proof.
5. Rebuild the index.

If the descriptor write fails, the item is still complete because the lock is
valid. The index synthesizes a release from the lock and reports a warning; a
later repair can write the descriptor. If a descriptor survives but its lock is
missing or does not match the descriptor, the index ignores the descriptor and
derives from the lock, so an interrupted update cannot publish a half-written
release.

### Import

Import already produces a lock and hashes. It writes a release descriptor with
`source.type = "import"` and `materialization.mode = "external"` or `"target"`.
An imported Arca archive can inherit its release metadata when available.

### Update

Before `--update` or `--force` replaces the target:

1. Read the current lock and descriptor.
2. If retention is enabled, create a `snapshot` of the current target using
   hardlinks when possible.
3. Download/verify the new files.
4. Write the new lock (completion proof) and then the new descriptor.
5. Point the alias at the new release; keep the old descriptor and snapshot.
6. Rewrite the old descriptor so its materialization points at the snapshot, or
   mark it `metadata`/`available = false` when no snapshot exists.

Without a snapshot, the old descriptor remains but is marked
`materialization.mode = "metadata"` and `available = false`. The UI must say
“metadata only”, not pretend the old bytes are still present. The old descriptor
must never keep pointing at the reused target path.

### Backfill

On a writable volume, an explicit admin action can backfill descriptors for
existing locks:

- derive the artifact from the item ID;
- derive the release from the lock commit or a canonical file-hash manifest;
- mark `materialization.mode = "target"`;
- never move or rewrite content.

On a read-only or adopted volume, the index derives the same release in memory
and never writes.

## 5. Blob store and deduplication

The object store is optional in the first release layer and becomes the
canonical store in the next step.

### Layout

```text
00_meta/objects/sha256/ab/<hex>
```

Two hex characters are the fan-out directory. A blob has no extension and no
mutable metadata; its name is its hash.

### Ingest

1. Write the file to a temporary object path.
2. Compute SHA-256 while writing.
3. If the object exists with the same size and hash, reuse it.
4. Atomically rename the temporary object into place.
5. Materialize the target:
   - hardlink if the target and object store are on the same filesystem;
   - reflink if the filesystem supports it;
   - verified copy otherwise.
6. Mark the published object read-only where the platform supports it. A
   materialized hardlink inherits that protection and cannot be edited in place;
   an update creates a new object.
7. Record the materialization mode in the descriptor.

If neither hardlink nor reflink is available and copying would double the space
for a very large item, Arca may keep the target as the only copy
(`materialization.mode = "target"`) and forgo dedup for that item. The UI must
show that the item is not blob-backed.

### Deduplication scope

- **Within a volume:** one object per SHA-256; releases share it.
- **Across volumes:** no hardlink is possible; each volume has its own object.
  The catalog can show several locations, but it must not claim shared bytes.
- **Ollama tags:** layers with the same digest share blobs automatically once
  the blob store is enabled. Before that, each tag is a separate copy.

### Garbage collection

- A blob is live if any release descriptor references it and the release is not
  expired.
- Pinned releases are never collected.
- Retention policy per artifact: keep the last N releases, keep pinned, keep
  releases referenced by the current lock.
- GC has a dry-run preview with bytes to free and a confirmation; it writes an
  audit record.
- No automatic GC by default.

## 6. Mirror and backup

### Mirror

A mirror is a second volume that receives copies of releases for availability.
It is one-way and asynchronous. A private mirror on storage controlled by the
same operator is an availability copy, not a substitute for backup; if the
target is shared with other people or exposed to runners, the licence policy
applies and must be evaluated before the copy is served.

```toml
[[mirrors]]
id = "backup"
source = "archivio"
target = "cold"
enabled = false
delete = false
verify = "sha256"
interval_secs = 300
```

Recommended first implementation: **whole-volume mirror**.

- Copy `manifest.json`, locks, release descriptors, aliases and content.
- The target root is a valid Arca volume; it can be adopted read-only.
- Copy only missing or changed files; resume with Range for remote targets.
- Verify size and SHA-256 on the target; report mismatches.
- Never delete on the target unless `delete = true` and the operator confirms.
- One writer per volume: the mirror is the only writer on the target while it
  runs.

Selective/item-level mirroring is a later extension. It must create manifest
entries and locks on the target, not just copy directories.

Mirror is not backup: it replicates a bad deletion, a bad update or a ransomware
event. A backup must be versioned, verified and ideally offsite.

### State backup

`config/arca.toml` and `state/` contain the operational identity:

- providers and tokens;
- jobs and logs;
- documentation proposals and published docs;
- curation;
- sharing state;
- aliases and UI preferences if stored there.

Add an optional state backup target:

- snapshot `state/` and `arca.toml` atomically;
- exclude `state/server.lock` and transient logs if configured;
- verify the copy;
- keep N snapshots;
- protect the target because it contains secrets;
- document restore: stop Arca, restore config/state, start, verify index.

The archive can be reconstructed from manifest and locks, but state cannot.

### Hardware transplant

Runbook:

1. Stop Arca and every writer.
2. Move the disks; keep mount paths stable.
3. Adopt the volumes read-only.
4. Restore `config/` and `state/` from backup if the boot disk was lost.
5. Verify locks and content.
6. Enable writes on one volume at a time.
7. Rebuild the index and test a pull from a runner.

## 7. Ingest adapters

All adapters produce the same release descriptor and lock. The adapter is a
source of facts, not a second archive format.

### Hugging Face

Existing behavior stays. Add:

- release ID = resolved commit;
- source URL and revision URL already captured;
- optional per-file roles from the tree;
- Xet and gated behavior unchanged;
- dedup through the blob store when enabled.

### Ollama registry

Input forms:

```text
https://ollama.com/library/qwen2.5-coder:7b
ollama://qwen2.5-coder:7b
qwen2.5-coder:7b
https://registry.ollama.ai/v2/library/qwen2.5-coder/manifests/7b
```

Parsing:

1. Normalize to a registry repository and tag.
2. Fetch the manifest with
   `Accept: application/vnd.docker.distribution.manifest.v2+json` and the
   manifest-list media type.
3. If it is a list, show variants (architecture, OS, quantization, size) and let
   the operator choose.
4. Fetch the selected manifest and all layers.
5. Preserve the exact manifest bytes; do not re-encode them, because the digest
   must remain valid.
6. Verify every layer digest and size.
7. Write the lock last, after all layers pass, then write the release descriptor
   and aliases. The lock remains the completion proof.
8. Store the manifest as a `manifest` role file and record its digest.

Bundle contents:

- model weights (GGUF or other media type);
- template;
- parameters;
- system prompt;
- licence;
- config;
- projector/adapter layers when present;
- the exact manifest.

Do not download only the `.gguf`: template and parameters change the runtime
behavior, and the licence must travel with the bundle. Cloud-only Ollama models
are not downloadable bundles and cannot be archived; Arca also does not replace
Ollama Cloud inference.

Registry auth:

- public models use anonymous access;
- private models use a bearer token supplied by the operator;
- implement the `WWW-Authenticate` challenge and token endpoint generically;
- follow HTTPS redirects only to allowlisted hosts;
- never send the registry token to an unlisted host.

Host allowlist:

- `ollama.com` and `registry.ollama.ai` by default;
- additional registry hosts only when enabled in settings;
- reject loopback, link-local, private ranges and arbitrary redirects unless the
  operator explicitly enables a private registry.

Metadata to capture:

- tag, manifest digest, layer digests and roles;
- parameter size, quantization, context length when available;
- licence and gated status;
- family, format and runtime compatibility;
- original URL and registry repository.

### Git

The current shallow clone is not enough for version retention. Proposed:

- **Bare mirror** under `00_meta/git/<artifact-key>.git` with all refs and tags,
  or a partial clone (`--filter=blob:none`) for very large repositories.
- **Worktree** per materialized release: `git worktree add --detach` from the
  mirror, or a single current worktree plus snapshots.
- **LFS:** detect `.gitattributes` and fetch LFS objects explicitly; do not rely
  on smudge during clone of untrusted content.
- **Submodules:** record URLs and commits; fetch recursively only when enabled.
- **Release ID:** the commit.
- **Aliases:** branches and tags; `latest` follows the default branch only when
  the operator chooses.
- **Security:** no hooks, no automatic filter execution, no scripts from the
  repository; verify content and record it in the lock.

Engine artifacts add platform binaries and checksums on top of the source
release. A later `kind = "engine"` can group source, binaries and release notes.

### Papers

Metadata-first:

- DOI, arXiv ID, title, authors, venue, year, abstract;
- licence and open-access status;
- canonical landing page and PDF URL;
- citation key and tags.

Archive a PDF only when it is open access or the operator confirms the right to
store it. Otherwise keep a link-only record. Full-text search is a later
feature; metadata search comes first.

### Datasets

Existing HF dataset download stays. Add release snapshots per revision,
per-file roles, licence metadata and dedup. Small-file datasets are hostile to
HDDs; document the SSD-for-metadata/HDD-for-blobs split and avoid millions of
tiny files where possible.

## 8. Distribution API

Existing routes remain unchanged. Add a read-only registry surface:

```text
GET /api/registry/artifacts
GET /api/registry/artifacts/{artifact}
GET /api/registry/artifacts/{artifact}/releases
GET /api/registry/artifacts/{artifact}/releases/{release-or-alias}
GET /api/registry/releases/{release}
GET /api/registry/blobs/{sha256}
```

The release response contains the descriptor and the file list. The blob route
supports:

- `Range` and `206 Partial Content`;
- `ETag` and `X-Arca-SHA256`;
- `Content-Length`;
- `404` for an unknown blob, `409` if the item is incomplete, `410` if a
  metadata-only release no longer has the bytes.

Authentication uses the existing runner token. Per-runner tokens and ACLs are a
later addition; they must be additive and must not weaken the current token.

No upload, delete or push routes. No write method on the public plane.

The Hugging Face-compatible routes remain the compatibility path. They can serve
the current release of an item; a future `revision` mapping can expose older
releases without changing the route shape.

## 9. Runner client and Ollama

### Pull protocol

A runner command (working name):

```text
arcad runner pull arca://qwen2.5-coder:7b
```

Flow:

1. Resolve the alias or release through `/api/registry/...`.
2. Compare the release file list with the local store.
3. Download only missing blobs, with Range/resume.
4. Verify SHA-256 and size for every blob.
5. Write the Ollama manifest and blobs atomically.
6. Record the pinned release and the source URL locally.
7. Print a summary and the `ollama run` command.

The client must be usable on a machine that does not run the Arca server. It can
be a subcommand of the same binary or a small separate binary later.

### Ollama store layout

For a model exposed as `arca/<model>:<tag>`:

```text
$OLLAMA_MODELS/
  blobs/
    sha256-<hex>...
  manifests/
    registry.ollama.ai/
      arca/
        <model>/
          <tag>
```

The manifest file is the exact OCI/Docker manifest bytes. The layer files are
the blobs. The config blob is written like any other blob. This makes
`ollama run arca/<model>:<tag>` resolve locally without contacting a registry.

Rules:

- preserve the manifest digest; re-encoding changes it;
- sanitize model and tag names; reject path separators and `..`;
- write to a temporary path and rename atomically;
- hardlink from the Arca object store only when it is the same filesystem;
- otherwise copy and verify;
- never write a partial manifest;
- support `--dry-run`, `--verify`, `--pin` and a JSON output mode;
- do not require the `ollama` binary; only write its store format.

### Optional OCI endpoint (implemented 2026-12-24)

After the runner client works and a version matrix is tested, Arca can expose:

```text
GET /v2/<namespace>/<model>/manifests/<tag>
GET /v2/<namespace>/<model>/blobs/<digest>
HEAD ...
```

Then a recent Ollama may use:

```text
ollama pull --insecure arca.local:8080/arca/<model>:<tag>
ollama run arca.local:8080/arca/<model>:<tag>
```

This is optional because custom/private registry support varies by Ollama
version and TLS configuration. It must not become the only path.

Implementation notes:

- the repository is `arca/<item>`; `<item>` and the upstream path stored in the
  lock (for example `library/<model>`) are also accepted;
- only the current release is served; tags must resolve to it and digest
  requests must match it exactly;
- the manifest is the exact locked byte sequence, with the original media type
  and digest;
- only config and layer digests named by that manifest are served, and each must
  match a lock entry by SHA-256 and size;
- `GET /v2/` is anonymous; manifests and blobs keep the public runner token;
- there is no push, delete, mount or catalog endpoint.
- Ollama 0.40.25 has no documented static-token support, so token-protected
  instances use the runner client or a reverse proxy. Plain HTTP requires
  `--insecure`.

The full client-facing contract is in [`docs/OCI.md`](../../docs/OCI.md).

## 10. Catalog and UX

### Filters

Separate axes, not one “Ollama or GGUF” chip:

- source: Hugging Face, Ollama, import, git, paper;
- format: GGUF, Safetensors, OCI, source, binary;
- runtime: Ollama, llama.cpp, vLLM;
- quantization: Q4_K_M, Q8_0, …;
- parameter size: 3B, 7B, 70B, …;
- kind: model, dataset, git, engine, paper;
- volume, licence, gated, redistributable, mirror status.

Badges can combine them:

```text
Ollama · GGUF · Q4_K_M · 7B
```

### Item detail

Add to the existing provenance panel:

- releases and aliases, with the current one marked;
- release date, source digest/commit, size and availability;
- integrity status and last verification;
- licence and redistribution status with links to archived licence files;
- storage: volume, target, materialization mode, blob-backed or target-only;
- mirror status and last copy;
- documentation status per language;
- actions: pin, make current, verify, mirror, open source, copy pull command.

### Admin

- Sources: Hugging Face, Ollama registry hosts, git remotes, papers.
- Mirrors: source/target, status, lag, last verified, errors, run now.
- Retention: per artifact and global; preview GC; pin/unpin.
- Runners: tokens/ACLs later; audit of pulls later.
- Import/backfill: release descriptor backfill with preview.
- State backup: target, schedule, last result, restore instructions.

## 11. Trust, licensing and security

- SHA-256 is integrity, not trust. A malicious file can have a valid hash.
- Preserve the existing licence policy. Extend it to runner distribution and
  shared mirrors:
  - `redistributable = false`: never distribute to runners or share the mirror;
    a private local backup remains the operator's responsibility under the
    source terms;
  - gated/conditional/unknown: require an explicit acknowledgement and keep it
    LAN-only;
  - missing licence evidence: warn; do not claim redistribution rights.
- A private local mirror is not by itself a redistribution event; exposing it to
  other people or serving it to runners is.
- Do not archive paywalled papers without permission.
- Source hosts are allowlisted; link input is parsed, not fetched blindly.
- Reject private/loopback targets unless a private registry is explicitly
  enabled.
- Archive content is untrusted: no execution, no hooks, no automatic loading.
- Quarantine and signed locks remain the Trust layer; do not claim them early.
- Audit mirror, GC, backfill and pull-admin actions.

## 12. Deployment topology

- **Arca host:** a NAS, Raspberry Pi or small PC. Put the OS, configuration,
  state and index on an SSD; put content on HDDs. A Raspberry Pi should boot
  from SSD/USB, not a fragile SD card.
- **Volumes:** one item per volume; a second physical disk for the mirror. A
  partition on the same disk is not fault tolerance.
- **Runners:** each runner has its own local disk and pulls what it needs. No
  inference over SMB/NFS; no remote mount.
- **Network:** 1 GbE moves a 40 GB model in roughly six minutes at line rate,
  before protocol overhead; large fleets should plan 2.5/10 GbE.
- **Power and health:** UPS, SMART monitoring and a restore drill matter more
  than RAID for this design. RAID is not backup.
- **Exposure:** keep Arca on the LAN behind a TLS reverse proxy if it must be
  reached beyond a trusted network; never expose the admin plane directly.

## 13. Compatibility and migration

- No mandatory manifest or lock rewrite.
- New fields are optional; old readers ignore them.
- Release descriptors are sidecars; a missing descriptor is derived from the
  lock.
- The descriptor for the **current** release is trusted only when its lock exists
  and its path/size/hash list matches the lock. A stale or mismatched descriptor
  is ignored and reported; the lock wins. A **historical** release has no
  current lock, so its descriptor is the record; it is cross-checked against its
  snapshot when one exists, otherwise it is marked metadata-only.
- Writes to `00_meta/releases` and `00_meta/aliases` happen only on writable
  volumes.
- Existing targets and locks stay valid; the public API keeps serving them.
- A volume with no descriptors is fully usable.
- Migration is lazy and explicit; there is no big-bang conversion.
- Feature flags/config gates default to off for mirroring, GC and new sources
  until tested.

## 14. Testing strategy

Compatibility:

- old manifest and lock fixtures load unchanged;
- `/api/catalog`, `/api/items`, `/files`, HF routes keep their behavior;
- read-only volumes are never written during index or backfill;
- path safety and one-volume rules still hold.

Release layer:

- canonical release ID is stable across runs and metadata changes;
- alias resolution is deterministic;
- backfill from a lock produces the expected descriptor;
- snapshot/update preserves the old release and marks availability correctly;
- index merges releases from multiple volumes without inventing locations.

Blob store:

- identical files deduplicate within a volume;
- hardlink/reflink/copy fallbacks are exercised;
- GC never removes a referenced or pinned blob;
- interrupted writes leave no visible blob.

Mirror:

- missing files are copied; existing files are verified;
- a corrupted target is detected and reported;
- no deletion by default;
- state backup/restore round-trips.

Ollama:

- fake registry with manifest, manifest list, redirects, Range and auth;
- exact manifest bytes survive the round trip;
- layer digest mismatch fails the release;
- allowlist rejects private/loopback hosts;
- runner store layout matches Ollama and works offline.

Git:

- tags and history survive a mirror;
- LFS pointer files are not mistaken for content;
- submodule policy is explicit;
- no hooks or filters execute from untrusted content.

Browser QA:

- filters, release history, availability badges and pull command;
- mirror status and GC preview;
- error states, empty states and no horizontal overflow.

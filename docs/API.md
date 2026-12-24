# HTTP API reference

Arca exposes a read-only public API, a Hugging Face-compatible download surface,
and a separate admin API. All responses are JSON except file downloads and the
web UI. The default base URL is `http://127.0.0.1:8080`.

Public responses describe only what is in the index: configured volumes,
manifest entries, and locks. The public API has no write endpoints.

## Authentication

| Plane | Credential | When it is required |
|---|---|---|
| Public | `Authorization: Bearer <token>` or `?token=<token>` | When the runner token is enabled (`server.token` or `ARCA_TOKEN`). `GET /`, `GET /health`, `GET /v2` and `GET /v2/` stay open. |
| Admin | `X-Arca-Admin: <admin-token>` | When the admin token is enabled (`admin.token` or `ARCA_ADMIN_TOKEN`). Without it, admin is loopback-only. |
| Hugging Face clients | The public token as `HF_TOKEN` | When the public token is enabled. |

The runner token and admin token are separate. If **both** are enabled, an admin
request must send both headers:

```powershell
curl.exe `
  -H "Authorization: Bearer $env:ARCA_TOKEN" `
  -H "X-Arca-Admin: $env:ARCA_ADMIN_TOKEN" `
  http://127.0.0.1:8080/api/admin/status
```

The admin console is disabled when the server binds to a non-loopback address
and no admin token is configured. Without an admin token, requests from a
loopback client must also carry a loopback `Host` (`localhost`, `127.0.0.0/8`
or `::1`); this blocks DNS-rebinding pages that resolve to `127.0.0.1` while
keeping their own host name. When both a runner token and an admin token are
configured, admin routes require both headers. The query-string form of the
public token is a browser convenience; it can leak through history, logs, and
copied links. Scripts should use the header.

Admin write requests with an `Origin` header are subject to a same-origin check
against the `Host` header. Arca does not enable permissive CORS. Admin responses
are sent with `Cache-Control: no-store`. The UI adds a nonce-based CSP and
baseline security headers; archived files are served under a CSP sandbox.

### Authentication errors

| Status | Body | Cause |
|---|---|---|
| `401` | `{"error":"missing or invalid token"}` | Missing or wrong public token. The response includes `WWW-Authenticate: Bearer`. |
| `401` | `{"error":"missing or invalid admin token","admin_token_required":true}` | Missing or wrong admin token. |
| `403` | `{"error":"admin console disabled: non-local listen address without an admin token"}` | Any admin request when the server has a non-loopback bind and no admin token. |
| `403` | `{"error":"without an admin token the admin console is accessible only from localhost"}` | Admin requested without a token from a non-loopback client. |
| `403` | `{"error":"without an admin token the admin console requires a loopback Host"}` | Admin requested without a token using a non-loopback `Host` (DNS rebinding). |
| `403` | `{"error":"origin not allowed for admin"}` | Admin write request with a mismatched `Origin`. |

## Public endpoints

| Method | Path | Description |
|---|---|---|
| `GET` | `/` | Embedded web UI. |
| `GET` | `/health` | Liveness, version, item counts, byte totals. Always open. |
| `GET` | `/api/catalog` | Catalog and volume summary. |
| `GET` | `/api/items/{id}` | One item, including file SHA-256 values. |
| `GET` | `/api/docs/{id}` | Published documentation for an item; optional `?lang=en|it`. |
| `GET` | `/files/{id}/{path}` | Download a file from a complete item. |
| `GET` | `/zip/{id}` | ZIP export of a complete `git` item. |
| `GET` | `/v2/` | OCI registry version discovery; always open. |
| `GET`, `HEAD` | `/v2/{repository}/manifests/{tag-or-digest}` | Current Ollama bundle manifest. |
| `GET`, `HEAD` | `/v2/{repository}/blobs/{digest}` | Manifest-referenced config or layer, with `Range`. |

### GET /health

```json
{
  "status": "ok",
  "product": "Arca",
  "version": "0.7.1",
  "uptime_secs": 42,
  "generated_at": "2026-12-14T10:00:00+01:00",
  "items": 3,
  "complete": 2,
  "bytes": 1234567890,
  "auth_required": false,
  "admin_enabled": true,
  "hf_compatible": true
}
```

`items` is the catalog count, `complete` is the number of items with a lock, and
`bytes` counts complete items only. `/health` does not require the runner token.

### GET /api/catalog

Query parameters:

| Parameter | Type | Effect |
|---|---|---|
| `full` | boolean | Include each item's `files` array. Without it, `files` is empty. |
| `complete` | boolean | Keep only complete (`true`) or incomplete (`false`) items. |
| `kind` | string | Case-insensitive filter: `model`, `dataset`, `git`, or `manual`. |
| `lang` | string | Language for the compact `docs` metadata: `en` or `it`, default `en`. Falls back to English, then to any published variant. |

Response shape:

| Field | Description |
|---|---|
| `schema` | Index schema version. |
| `generated_at` | Time the index was built. |
| `volumes` | Configured volumes: `id`, `root`, `items`, `complete`, `read_only`. |
| `items` | Item objects. |
| `totals` | Archive-wide `items`, `complete`, and `bytes_complete`. Filters apply to `items`, not to `totals`. |

An item has these fields:

| Field | Description |
|---|---|
| `id` | Stable item ID. |
| `kind` | `model`, `dataset`, `git`, or `manual`. |
| `repo` | Hugging Face repository or git URL, when known. |
| `repo_type` | Source repository type, when known. |
| `revision` | Resolved immutable commit, or the requested revision for some manual/git items. |
| `revision_requested` | Revision requested in the manifest. |
| `source_url`, `source_revision_url` | Canonical upstream page and revision permalink, when recorded. |
| `downloaded_at` | Lock timestamp when complete. |
| `tier` | `core`, `extended`, or `optional`. |
| `category`, `format`, `family`, `role`, `notes`, `tags` | Manifest metadata. |
| `license` | Effective licence: the manifest value, or the licence captured from the source when the manifest has none. |
| `license_source` | `manifest`, `repository`, or empty when no declaration is known. |
| `license_files` | Archived README, licence and notice files used as redistribution evidence. |
| `gated`, `redistributable` | Manifest/source flags; may be booleans or strings. A lock-only item reports `redistributable` as `"unknown"`. |
| `volume` | Volume ID that owns the item. |
| `target` | Path relative to the volume root. |
| `size_bytes`, `size_gb`, `file_count` | Known or declared size information. |
| `complete` | Whether the item has a lock. |
| `release` | Current immutable release summary derived from the lock: `release`, `source_type`, `source_url`, `revision`, `created_at`, `total_bytes`, `file_count`, `available`, `materialization`, `volume`, `target`, `current`, `synthetic`, `pinned`. Omitted when the item has no lock. |
| `releases` | Release history found on the configured volumes, newest first. |
| `aliases` | Mutable aliases such as `latest` or the requested revision. |
| `release_warning` | Descriptor/lock mismatch, unavailable content, or an alias conflict between volumes. |
| `files` | File entries: `path`, `size`, `sha256`. Empty unless `full=true`. |
| `docs` | Compact published documentation in the requested language: `summary`, `description`, `role`, `category`, `family`, `tags`, `highlights`, `use_cases`, `hardware`, `warnings`, `lang`, `lang_requested`, `lang_fallback`, `available_langs`, `approved_at`. Omitted when nothing is published. |

The web UI filters this response in the browser by matching every
whitespace-separated word against the item metadata and the compact `docs`
fields. There is no server-side search endpoint, and file contents are not
indexed.

A release descriptor is written under `00_meta/releases/<artifact>/<release>.json`
after the lock, with aliases under `00_meta/aliases/<artifact>.json`. Both are
additive sidecars: old archives without them still index every complete item. In
that case the API reports a `synthetic` release derived from the lock, and the
admin backfill can persist it. The descriptor never replaces the lock as proof
that the files are complete.

```powershell
curl.exe http://127.0.0.1:8080/api/catalog

curl.exe "http://127.0.0.1:8080/api/catalog?complete=true"

curl.exe "http://127.0.0.1:8080/api/catalog?kind=dataset&full=true"
```

### GET /api/items/{id}

Returns a single item object in the same shape as a catalog item, including its
`files` array with SHA-256 values. `?lang=en|it` selects the compact `docs`
variant. Returns `404` if the ID is not indexed or, in `lan_trusted`/`strict`
mode, if trust policy hides the item from public routes (D34).

The response also carries an additive `trust` object (present for visible items
in every mode; older clients can ignore it):

| Field | Description |
|---|---|
| `state` | One of `unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`, `quarantined`. `verified` requires a valid signature from a trusted, active publisher key; hash integrity alone is never reported as verified. |
| `verified`, `trusted` | Booleans; true only for a trusted signature matching the lock and content root. |
| `allowed`, `blocked` | Whether the current policy mode allows use and whether the item is blocked/quarantine-recommended. |
| `reason` | Structured policy reason (`trusted`, `unsigned`, `unknown_key`, `revoked_key`, `retired_key`, `signature_mismatch`, `content_mismatch`, `malformed_descriptor`, `quarantined`, `freshness_stale`, `revision_mismatch`, `scope_mismatch`). |
| `mode`, `scope` | Effective trust mode and evaluation scope (`serving` for the public item endpoint). |
| `key_id` | Publisher key id, when a sidecar or block record carries one. |
| `content_root` | Signed content root, when known. |
| `signed_at` | Persisted timestamp from the signed sidecar payload. |
| `sidecar_present` | Whether a sidecar file exists on disk. |
| `checked_at`, `checked_at_source` | Time this response evaluated the item and `live`; it is computed per request and is **not** a persisted last-verified record. |
| `blocked_at` | Persisted quarantine/block timestamp when the item is blocked in `state/trust-state.json`. |
| `detail` | Optional human-readable detail for denials/mismatches. |
| `sidecar` | Present, unchanged, when a lock sidecar exists (used by `arcad runner pull`). |

The endpoint evaluates sidecar/signature/key policy without re-hashing every
file on each public request. Full on-disk content-root verification is done by
`arcad trust verify`, `arcad verify --hash`, signing, explicit admin re-verify
and the trust enforcement boundaries.

```powershell
curl.exe http://127.0.0.1:8080/api/items/my-model

curl.exe "http://127.0.0.1:8080/api/items/my-model?lang=it"
```

### GET /api/docs/{id}

Returns the approved documentation object for an item. Published documents
contain at least `item_id`, `approved_at`, `summary`, `description`,
`highlights`, `use_cases`, `tags`, `hardware`, `warnings`, and `markdown`, plus
the source fact pack and signature. Returns `404` when no approved document
exists.

Use `?lang=en` or `?lang=it` to request a language variant. The response always
reports the variant actually served in `lang`, the requested value in
`lang_requested`, `lang_fallback` when the requested variant was unavailable,
and `available_langs`. Readers fall back to English first, then to any other
published variant, so English-only archives keep working. Documents without a
`lang` field are treated as English.

```powershell
curl.exe "http://127.0.0.1:8080/api/docs/my-model?lang=it"
```

### GET /files/{id}/{path}

Downloads a file listed in the lock of a complete item. `path` is relative to
the item's target and must match a lock entry. URL-encode spaces and special
characters.

Behavior and headers:

- `200 OK` for a full download, `206 Partial Content` for a valid `Range`.
- `409 Conflict` if the item is not complete.
- `404` if the item or file is not indexed or is missing on disk.
- `500` if the volume is not configured or its root is not accessible.
- `400` for an invalid path, and `403` for a path outside the volume.
- `ETag` is the quoted SHA-256 of the file.
- `X-Arca-SHA256` and `X-Linked-Etag` contain the SHA-256.
- `X-Arca-Item` contains the item ID.
- `X-Linked-Size` contains the file size.
- `X-Repo-Commit` contains the locked commit when available.
- `.pdf` files are served with `Content-Disposition: inline`, so a browser opens
  them in its PDF viewer instead of saving them first.

Resuming a download with curl:

```powershell
curl.exe -OJ "http://127.0.0.1:8080/files/my-model/model-00001-of-00004.safetensors"

curl.exe -C - -OJ "http://127.0.0.1:8080/files/my-model/model-00001-of-00004.safetensors"
```

### GET /zip/{id}

Returns a ZIP archive for a complete item whose `kind` is `git`. The archive is
generated from the lock's file list, not by walking the directory: every member
is checked against the item target and the locked size before it is added. The
first request builds and caches `state/zips/<id>/<revision>.zip`; later requests
serve the cache, and a new commit replaces it. The response uses
`Content-Disposition: attachment`; `Range` is supported by the file service.

- `400` for a non-git item.
- `409` if the item is not complete or has no file list.
- `500` if the archive cannot be built; the server log has the reason.
- If files changed on disk after the lock, the build fails instead of producing
  an archive that no longer matches the recorded sizes.

```powershell
curl.exe -OJ "http://127.0.0.1:8080/zip/llama.cpp"
```

## OCI registry compatibility

Complete Ollama bundles are also exposed through a read-only OCI `/v2` surface.
Manifests are served byte for byte from the lock, blobs are limited to the config
and layers named by that manifest, and only the current release is visible.
`GET /v2/` is anonymous; manifests and blobs use the public token when it is
enabled. Stock Ollama 0.40.25 can pull from an unauthenticated Arca with
`ollama pull --insecure <host>/arca/<item>:<tag>`, but has no documented static
token option. The routes, headers, error envelope and limitations are documented
in [OCI.md](OCI.md).

## Hugging Face compatibility

Arca implements the subset needed by common `huggingface_hub` operations:
repository info, refs, recursive tree, paths-info, and file resolve.

### Routes

| Method | Model route | Dataset route |
|---|---|---|
| `GET` | `/api/models/{repo}` | `/api/datasets/{repo}` |
| `GET` | `/api/models/{repo}/revision/{rev}` | `/api/datasets/{repo}/revision/{rev}` |
| `GET` | `/api/models/{repo}/refs` | `/api/datasets/{repo}/refs` |
| `GET` | `/api/models/{repo}/tree/{rev}?recursive=true` | `/api/datasets/{repo}/tree/{rev}?recursive=true` |
| `POST` | `/api/models/{repo}/paths-info/{rev}` | `/api/datasets/{repo}/paths-info/{rev}` |
| `GET` | `/{repo}/resolve/{rev}/{file}` | `/datasets/{repo}/resolve/{rev}/{file}` |

Notes:

- Only complete items with a lock are exposed here.
- The model and dataset route families are separate. An item does not appear in
  both.
- `rev` may be `main`, the exact full commit, the requested revision string, or
  a commit prefix of at least seven characters.
- `refs` reports a synthetic `main` branch pointing at the locked commit. Tags
  and pull requests are empty.
- `tree` without `recursive=true` returns immediate files and directories.
- `paths-info` accepts either a JSON body such as `{"paths":["config.json"]}` or
  a form-encoded body such as `paths=config.json`.
- `resolve` supports Range requests and returns `X-Repo-Commit` and the file
  ETag.
- No Hugging Face account or Hugging Face token is needed to read from Arca.
  If Arca's runner token is enabled, send that token instead.

### Client example

```powershell
$env:HF_ENDPOINT = "http://127.0.0.1:8080"
# Enable only when Arca has a runner token:
# $env:HF_TOKEN = "<arca-public-token>"

hf download org/model-name --local-dir C:\models\model-name
```

```python
from huggingface_hub import snapshot_download

snapshot_download(
    "org/model-name",
    endpoint="http://127.0.0.1:8080",
    local_dir=r"C:\models\model-name",
)
```

The compatible surface covers the operations used by common clients:
`model_info`, `list_repo_refs`, `list_repo_tree`, `get_paths_info`,
`hf_hub_download`, `snapshot_download`, and `hf download`. Clients may create a
`.cache\huggingface` directory inside `--local-dir`; that is normal.

## Admin endpoints

All admin routes are under `/api/admin` and use the admin authentication rules
described above. They are not reachable through the public read-only surface.

| Method | Path | Description |
|---|---|---|
| `GET` | `/status` | Archive, provider, job, proposal, and documentation status. |
| `GET` | `/update` | Latest published GitHub release, using the 24-hour cache and refreshing it when stale. |
| `POST` | `/update/check` | Force a GitHub release check and refresh the cache. |
| `POST` | `/plan` | Read-only plan preview for a volume and selection. |
| `GET` | `/control` | Current control document with secrets masked. |
| `PUT` | `/control` | Replace the control document. Secrets sent as `***` are preserved. |
| `POST` | `/providers/models` | List models from a configured provider. |
| `POST` | `/providers/test` | Test a provider connection and model. |
| `POST` | `/tasks/test` | Test a task (`docs`, `tags`, or `curator`) and JSON output. |
| `GET` | `/jobs` | List jobs and a queue summary. |
| `POST` | `/jobs` | Enqueue a job. |
| `GET` | `/jobs/{id}` | Job detail. |
| `POST` | `/jobs/{id}/{action}` | `pause`, `resume`, `cancel`, or `retry`. |
| `GET` | `/jobs/{id}/log` | Job log tail; `?tail=400`, capped at 5000 lines. |
| `GET` | `/docs` | Documentation status for indexed items, including per-language `published_langs`, `pending_langs`, `stale_langs`, and `missing_langs`. |
| `POST` | `/docs/generate` | Enqueue documentation generation. |
| `GET` | `/manifest` | Manifest, current `sha256`, summary, lock annotations, and the configured volumes with their `read_only` flag. `?volume=` selects a volume. |
| `POST` | `/manifest/inspect` | Inspect a draft item before adding it. Hugging Face sources return the commit, license, gated state and file selection; Ollama sources return the manifest digest, platform variants, bundle facts and layers; git and manual sources return `network: false`. |
| `POST` | `/manifest/preview` | Validate a manifest change and return a diff without writing. |
| `POST` | `/manifest/apply` | Apply a previewed change with base-hash protection, backup, and audit. A replacing upsert returns `409 replace_required` unless `confirm_replace` is true. |
| `GET` | `/volumes` | Configured volumes, the configuration `sha256`, and per-volume availability, manifest, archive name, item counts, free space and index aggregates (`archive_bytes`, `planned_bytes`, `kinds`). |
| `POST` | `/volumes/check` | Read-only dry run for a new or adopted volume; body `{"id":"cold","root":"E:\\arca-cold","mode":"new|adopt","create":true,"read_only":false}`. |
| `POST` | `/volumes` | Append one validated `[[volumes]]` block after a backup and base-hash check. Requires `base_sha256`; returns `restart_required: true`. |
| `PATCH` | `/volumes/{id}` | Set `read_only` on one volume; body `{"read_only":true,"base_sha256":"..."}`. Edits only that block and returns `restart_required: true`. |
| `GET` | `/proposals` | List staged documentation proposals. |
| `GET` | `/proposals/{id}` | One proposal with staleness information. |
| `POST` | `/proposals/{id}/approve` | Approve and publish a proposal. |
| `POST` | `/proposals/{id}/reject` | Reject a proposal. |
| `POST` | `/index` | Rebuild the index immediately. |
| `POST` | `/releases/backfill` | Preview or apply immutable release descriptors for existing locks. Body `{"apply":false,"volume":"main"}`; omit `volume` for all volumes. Preview never writes; apply refuses read-only volumes, writes an audit record on each writable volume, and rebuilds the index when something changed. |
| `POST` | `/releases/prune` | Preview or apply release retention. Body `{"apply":false,"artifact":"org/model","keep":1,"volume":"main"}`; `keep` falls back to `[registry] keep_releases`, `volume` to all volumes. Preview reports `candidates` without writing or deleting. Apply keeps the current release plus the newest historical releases, preserves pinned releases, turns older descriptors into metadata-only entries, removes their snapshot directories, refuses read-only volumes and audits each change. |
| `POST` | `/releases/pin` | Pin or unpin an available release. Body `{"artifact":"org/model","release":"<id>","volume":"main","pinned":true}`. Pinned releases survive retention pruning. Refuses read-only volumes and metadata-only releases. |
| `POST` | `/objects/ingest` | Store every locked file under `00_meta/objects/sha256` on the selected writable volumes. Body `{"volume":"main"}`; omit `volume` for all volumes. Restores a missing target from its object when possible and audits each volume. |
| `POST` | `/objects/gc` | Preview or apply garbage collection for content-addressed objects. Body `{"apply":false,"volume":"main"}`. Preview never writes; apply refuses read-only volumes, keeps every lock and available release, skips objects younger than one hour, deletes only unreferenced objects, and audits each writable volume. |
| `POST` | `/sources/scan` | Enqueue a read-only local source scan (default depth 12); an Arca archive also returns its manifest items. |
| `POST` | `/fs/list` | Browse filesystem roots and directories for the import UI. |
| `POST` | `/fs/usage` | Metadata-only recursive size for an import source or browser folder. |
| `POST` | `/import/preview` | Enqueue an import preview job (`dry_run`). |
| `POST` | `/import/apply` | Enqueue an import job; requires `confirm=true`. |
| `GET` | `/trust` | Additive trust policy/state view: mode, keys file path, key lifecycle/overlap/retirement/revocation summaries, blocked records, per-item trust status for **all** indexed items (including items hidden from public routes), state counts, and the live `checked_at` timestamp. No private keys or tokens. |
| `POST` | `/trust/verify` | Explicitly re-verify an item (`{"id":"demo","verify_disk":true}`; `verify_disk` defaults true) and append a `verify` audit event. Returns the unified per-item trust status; never modifies the item, lock or manifest. |
| `POST` | `/trust/sign` | Sign or re-sign a complete item from a server-local private key path (`{"id":"demo","key_path":"/path/key.pkey","name":"optional","signed_at":"optional RFC3339","volume":"optional"}`). Verifies every file/content root, writes only `00_meta/trust/items/<id>.json`, appends `sign`/`resign` audit, and returns public sidecar metadata; the private key is never returned. Refuses read-only volumes. |
| `POST` | `/trust/recover` | Explicitly clear a persisted trust block (`{"id":"demo","restore":false}`); `restore: true` also moves a recorded `<target>.trust-bad-*` directory back. Audited. |
| `POST` | `/trust/keys/add` | Add a public-only `[[keys]]` record from base64 SPKI DER (`public_key`, `scopes`, optional `name`/`not_after`); audited. |
| `POST` | `/trust/keys/revoke` | Add a revocation record (`key_id`, `reason`, optional `effective`); audited and fail-closed at verification. |
| `POST` | `/trust/keys/retire` | Set a key retirement timestamp (`key_id`, optional `effective`); audited. |
| `GET` | `/sharing/status` | Sharing opt-ins, the global master switch (`master_enabled`), the configured discovery flag (`config_enabled`), active-session count, live sessions, counters, and reachability. Finished paused sessions report `paused: true` from the persisted state. |
| `POST` | `/sharing/master` | Turn the global sharing switch on or off; body `{"enabled":false}`. Turning it off stops live sessions with a bounded wait and preserves opt-ins. |
| `GET` | `/sharing/settings` | Raw `[sharing]` TOML block, the full-file `sha256`, and the configuration path. |
| `PUT` | `/sharing/settings` | Replace only the `[sharing]` table after validating the complete candidate; body `{"toml":"[sharing]...","base_sha256":"..."}`. Writes a timestamped backup and requires a restart. Returns `409` when the file changed. |
| `GET` | `/sharing/metrics` | Prometheus/OpenMetrics text for the sharing runtime. |
| `POST` | `/sharing/download` | Fetch metadata for a magnet link or info hash and start a download session; body `{"magnet":"magnet:?xt=urn:btih:...","id":"demo","target":"01_modelli/demo"}`. Waits up to 75 seconds. |
| `POST` | `/sharing/enable` | Opt an item in; `{"id":"demo","mode":"auto","accept_license_risk":false}`; mode is `auto`, `seed`, or `download`. Returns `409 license_ack_required` or `409 sharing_blocked` when policy refuses it. |
| `POST` | `/sharing/disable` | Opt an item out; `{"id":"demo"}`. |
| `POST` | `/sharing/start` | Start one item (`{"id":"demo"}`) or every opted-in item (`{}`). |
| `POST` | `/sharing/stop` | Stop one session or all sessions. |
| `POST` | `/sharing/pause` | Pause one session or all sessions; partial state stays resumable. |
| `POST` | `/sharing/cancel` | Cancel one session or all sessions; partial state stays resumable. |
| `POST` | `/sharing/resume` | Restart a paused item after its session has finished. |
| `POST` | `/sharing/backfill` | Derive missing v1 piece metainfo; `{"ids":["demo"]}` or `{}`. |
| `POST` | `/sharing/reachability/reprobe` | Re-probe UPnP/NAT-PMP/PCP mapping for active sessions. |
| `POST` | `/sharing/reachability/cleanup` | Remove mappings owned by active sessions. |

Job actions return `{ "result": ..., "job": ... }`. For `retry`, `job` is the
newly queued job; for `pause`, `resume` and `cancel` it is the updated job.

### Provider model discovery

`POST /providers/models` fetches the catalog exposed by a configured provider
and caches it in `control.json` with a `fetched_at` timestamp. It reads only
model metadata; it never sends prompts or starts a download.

```json
{"provider": "ollama"}
```

The response keeps `models` as a string array for compatibility and adds
structured entries in `catalog`:

```json
{
  "ok": true,
  "provider": "ollama",
  "source": "ollama+openai",
  "fetched_at": "2026-12-14T08:16:48Z",
  "count": 29,
  "models": ["qwen3.8:27b"],
  "catalog": [
    {
      "id": "qwen3.8:27b",
      "name": "qwen3.8:27b",
      "family": "qwen35",
      "parameter_size": "27.3B",
      "quantization": "Q4_K_M",
      "context_length": 262144,
      "max_output": 32768,
      "input_modalities": ["text", "image"],
      "output_modalities": ["text"],
      "capabilities": ["text", "vision", "tools", "reasoning"],
      "size_bytes": 17700000000,
      "source": "ollama"
    }
  ],
  "warnings": [],
  "control": {}
}
```

- Discovery probes the OpenAI-compatible `/models` endpoint and, for local or
  Ollama hosts, the native `/api/tags` plus `/api/show` endpoints in parallel.
  `source` reports which probes answered, for example `ollama+openai`,
  `openai`, or `ollama`.
- Fields the provider does not expose are omitted. `warnings` lists partial
  failures such as a per-model `/api/show` error while the list itself
  succeeded.
- The cached catalog is stored per provider as `model_catalog` and
  `models_fetched_at`. A normal `PUT /control` that omits these fields keeps
  the previous cache while the provider ID and base URL are unchanged; a
  changed base URL invalidates it.
- Discovery is on demand or on **Connect/Refresh models** in the admin UI. It
  is not run on page render or on every control save.

### Plan preview

`POST /plan` uses the same selection and sizing code as `arcad plan`. It reads
the manifest, locks, and free space; it writes nothing and starts no job.

```json
{
  "volume": "archivio",
  "tier": "core",
  "kind": "",
  "category": "",
  "only": [],
  "include_optional": false
}
```

- `tier` is `core`, `extended`, `optional`, or `all`. The default is `core`.
- `kind` and `category` accept comma-separated lists; empty means no filter.
- `only` is a list of item IDs and overrides the tier when non-empty.
- `include_optional` extends an `extended` plan to optional items.

The response contains `volume`, `selection`, `counts`, `summary`, and `rows`.
`summary` reports selected and complete bytes, missing bytes, free disk space,
reserve, budget, budget left, and the `over_budget` and `insufficient_space`
flags. `reserve` is the live `engine.reserve_gb` from `state/control.json`, so a
change in Settings applies to the next plan without a restart. Each row has
`id`, `kind`, `tier`, `target`, `expected_bytes`, `status` (`complete`,
`planned`, or `unsupported`), and `detail`.

The admin UI uses this response to queue downloads for planned rows and
verifications for complete rows, without duplicating selection logic.

### Job progress

`GET /jobs` and `GET /jobs/{id}` return each job with `status`, `stage`,
`message`, `progress`, timestamps, and `result` or `error`. `progress` can be
`null` before the engine reports anything.

```json
{
  "done": 2,
  "total": 3,
  "unit": "files",
  "bytes_done": 1224736811,
  "bytes_total": 3221225515
}
```

- `done` / `total` count files or items and are always present.
- `bytes_done` / `bytes_total` are overall bytes when the job knows them.
  Local import uses them; older state files without these fields load as 0.
- Import jobs reset the bar at each phase and use these stages: `hashing`,
  `checking existing files`, `copying`, `linking`, `moving`, `registering`,
  `finalizing`, then `complete`.
- Documentation jobs use `unit: "variants"`, where a variant is one item and
  language pair. A pause or cancel takes effect at the next variant boundary;
  the log records how many variants completed.
- Index, source-scan and documentation jobs write a log file, available from
  `GET /jobs/{id}/log` while the job runs and after it finishes.
- Clients should prefer bytes when `bytes_total > 0`, otherwise files, and
  show an indeterminate bar while a running job has no totals.

### Admin job bodies

`POST /jobs` accepts a kind, item IDs, optional parameters, and an optional
title:

```json
{
  "kind": "download",
  "item_ids": ["my-model"],
  "params": {
    "volume": "archivio",
    "force": false
  },
  "title": "Download my-model"
}
```

Supported kinds:

| Kind | Inputs |
|---|---|
| `download` | `item_ids`; optional `params.volume`, `params.force`, and `params.update`. A complete item needs `force` or `update` to be downloaded again. All items must belong to one volume, and it must be writable. |
| `verify` | `item_ids`; optional `params.volume` and `params.hash`. Items must be complete. |
| `index` | No item IDs. |
| `docs` | `item_ids`; the docs task must be enabled. Optional `params.langs` (default `["en"]`); each language produces its own proposal. |
| `import_scan` | `params.path`; optional `params.depth` (default 4) and `params.max_entries` (default 200000). |
| `import` | `params.source`, `params.id`, `params.mode`; for `copy`, `move`, and `hardlink` also `params.target`. Optional `params.volume`, `params.kind`, `params.tier`, `params.repo`, `params.force`. |

Example: rebuild the index.

```powershell
curl.exe -X POST `
  -H "X-Arca-Admin: $env:ARCA_ADMIN_TOKEN" `
  -H "Content-Type: application/json" `
  -d '{"kind":"index"}' `
  http://127.0.0.1:8080/api/admin/jobs
```

### Manifest editing

`POST /manifest/preview` and `POST /manifest/apply` share the same body. The
default action is inferred, but explicit is clearer:

```json
{
  "volume": "archivio",
  "action": "upsert",
  "item": {
    "id": "example-model",
    "kind": "model",
    "repo": "org/example-model",
    "tier": "core",
    "target": "01_modelli/example-model",
    "size_gb": 12.5
  }
}
```

Actions:

| Action | Body |
|---|---|
| `upsert` | `item` object; adds or replaces one ID. |
| `remove` | `id` string. A remaining lock keeps the item visible until files and lock are removed manually. |
| `import` | `items` array; optional `replace: true`. |

`preview` returns `ok`, `base_sha256`, `diff`, `errors`, `warnings`,
`selections`, `will_replace`, and a summary. Space warnings and the summary
reserve use the live engine setting, so they match the value a queued download
will enforce. `apply` requires the `base_sha256`
from the preview. If the manifest changed in the meantime, it returns `409` and
the preview must be repeated. An upsert that would replace an existing id also
returns `409 replace_required` with the existing item unless the body includes
`"confirm_replace": true`; the console shows the replacement before applying. A successful apply writes a backup under
`00_meta/backups`, appends to `00_meta/audit.jsonl`, and rebuilds the index.

**Downloads > Add & download** is a guided frontend over the same routes: it
normalises a Hugging Face URL or `org/model`, an Ollama link or `name:tag`, or
accepts a git remote, calls `inspect`, shows the manifest diff from `preview`,
then lets the operator apply it and optionally queue a normal download job. A
read-only volume disables the apply step. The JSON manifest editor remains
available under **Admin > Plan > Manifest** for bulk imports. The wizard never
bypasses the manifest, lock, hash, budget, licence, backup or audit checks.

### Ollama inspection

`POST /manifest/inspect` accepts either `{"item": {...}}` or a flat item and
normalises `ollama://library/qwen3`, `https://ollama.com/library/qwen3`,
`https://registry.ollama.ai/v2/.../manifests/<tag>` and bare `name:tag`
references. The item keeps `kind = "model"`; the `ollama://` repository marks
the source:

```json
{
  "item": {
    "id": "qwen3-8b",
    "kind": "model",
    "repo": "ollama://library/qwen3",
    "revision": "8b",
    "variant": "linux/arm64",
    "target": "01_modelli/qwen3-8b"
  }
}
```

Inspection reads the registry manifest and never writes to the archive. The
response adds `source: "ollama"`, `network: true`, `commit` (the selected
manifest digest), `registry`, `repository`, `tag`, `source_url`,
`manifest_digest`, `media_type`, `variants`, `selected_variant`, `layers`,
`total_bytes`, `total_human`, `license`, `license_source`, `format`, `family`,
`parameters`, `quantization`, `context_length` (when known) and `platform`.
Each entry in `variants` carries `digest`, `os`, `architecture`, `variant`,
`manifest_bytes`, `total_bytes` and `selected`; each layer carries `path`,
`role`, `media_type`,
`digest` and `size`. The preview lists the first layers as `sample` and reports
`selected_files`, `selected_bytes`, `selected_human` and `suggested_size_gb` for
the chosen variant.

`variant` accepts an `os`, `os/arch` or `os/arch/variant` selector, or a full
`sha256:` manifest digest. Without it Arca prefers `linux/amd64`, then
`linux/arm64`, then the first entry. Only `ollama.com`, `registry.ollama.ai`
and other `ollama.ai` subdomains are accepted as item references by default; a
private/loopback registry also needs `allow_private_registry`, and another
public reference host must be listed in `registry_hosts`. Manifest and blob
downloads may redirect to a public HTTPS object store or CDN; those targets are
followed even when they are not listed, while plain HTTP and private targets
still follow the allowlist. Inspection returns `400` with the reason for a
rejected host, a missing tag or a digest mismatch. During a download, a failed
layer or digest check fails the job and writes no lock, descriptor or alias.

```powershell
curl.exe -X POST `
  -H "X-Arca-Admin: $env:ARCA_ADMIN_TOKEN" `
  -H "Content-Type: application/json" `
  -d '{"volume":"archivio","action":"remove","id":"example-model"}' `
  http://127.0.0.1:8080/api/admin/manifest/preview
```

### Import endpoints

`POST /import/preview` enqueues a dry-run import job.
`POST /import/apply` enqueues the real import and requires `"confirm": true`.

```json
{
  "source": "E:\\downloads\\example-model",
  "id": "example-model",
  "mode": "copy",
  "target": "01_modelli/example-model",
  "volume": "archivio",
  "kind": "manual",
  "tier": "core",
  "confirm": true
}
```

The same validation applies as the CLI: writable volume, safe target, no
incomplete downloads, SHA-256 verification, deduplication, and lock-last
ordering. See [CLI.md](CLI.md#import) for the full rules.

When the source folder is inside another Arca archive, the manifest and lock of
that archive provide provenance: an explicit `repo` wins, otherwise the source
repository is used, and the imported lock inherits `commit` and `revision`.
Batch import in the admin console sends one `/import/apply` request per selected
item, so each item remains a separate verified job.

`POST /fs/usage` computes a metadata-only recursive total for a folder before
an import. It never opens or hashes files: it walks directory entries, skips
symlinks and system folders, and stops at 150,000 entries or about six seconds.
The response reports `bytes`, `files`, `dirs`, `skipped`, `errors`,
`truncated`, and `elapsed_ms`. Empty folders are therefore visible before the
much more expensive SHA-256 preview.

### Volume administration

`GET /volumes` returns the configured volumes and the SHA-256 of the complete
configuration file. Each volume carries `id`, `root`, `read_only`,
`available`, `manifest`, `archive_name`, `items`, `complete`, `free_bytes`,
`total_bytes` and an `error` string when the root is missing. It also includes
the index aggregates used by the volume charts: `archive_bytes` is the logical
size of complete items, `planned_bytes` is the size of incomplete items, and
`kinds` is a list of `{kind, items, complete, bytes, planned_bytes}` ordered by
kind. Sizes are logical and come from the same index that serves the catalog;
`free_bytes` and `total_bytes` always describe one filesystem, so volumes that
share a disk report the same capacity rather than being summed.

`POST /volumes/check` is a read-only dry run. The body is
`{"id":"cold","root":"E:\\arca-cold","mode":"new","create":true,"read_only":false}`.
It resolves the absolute path, refuses a duplicate or nested root, verifies that
a new folder is empty (or can be created), and verifies that an adopted folder
contains a valid `manifest.json`. The response repeats the normalized path and
adds `will_create`, `empty`, `manifest`, `archive_name`, `items`, free space and
`warnings`. UNC paths are accepted; credentials are supplied by the operating
system and are never stored by Arca.

`POST /volumes` appends one `[[volumes]]` block. It requires `base_sha256` from
`GET /volumes`, validates the complete candidate through the normal
configuration loader, writes a timestamped backup, replaces the file atomically
and returns `restart_required: true`. A new volume is created with
`manifest.json` and `00_meta/` and is always writable; an adopted archive
defaults to read-only. A stale hash returns `409`. The stored root drops the
Windows `\\?\` or `\\?\UNC\` verbatim prefix while the running process keeps the
canonical form.

`PATCH /volumes/{id}` changes only `read_only`, with the same hash guard, backup
and restart requirement. Neither route reloads the running process; stop and
start `arcad` to mount the new or changed volume.

### Trust administration

`GET /api/admin/trust` is the admin trust view. It returns policy mode/keys
file, key lifecycle entries (`active`, `scheduled_retirement`, `retired`,
`scheduled_revocation`, `revoked`, plus overlap), `blocked` quarantine records,
`counts` (`total`, `unsigned`, `unverified`, `verified`, `revoked`, `retired`,
`tampered`, `quarantined`), and `items`: a per-item object in the same shape as
the public `trust` object (without the raw `sidecar` payload) for every indexed
item and every persisted blocked item. The admin endpoint is not filtered by
`lan_trusted`/`strict` public visibility. It never returns private key material
or tokens.

All trust responses expose `checked_at` with `checked_at_source: "live"`: it is
the time the response evaluated policy for the item, not a persisted
last-verification time. Persisted timestamps remain `signed_at` (inside the
signed sidecar) and `blocked_at` (the quarantine record). Verified state
requires a trusted publisher signature; hashes alone are never labelled
verified.

Mutations validate input, write atomically where applicable, and append audited
events to `state/trust-audit.jsonl`. Destructive admin UI actions (key
revoke/retire and quarantine recovery) require confirmation in the console;
API clients are expected to confirm explicitly. Signing and re-verification
never rewrite a lock or manifest.

```powershell
curl.exe -H "X-Arca-Admin: $env:ARCA_ADMIN_TOKEN" http://127.0.0.1:8080/api/admin/trust
curl.exe -H "X-Arca-Admin: $env:ARCA_ADMIN_TOKEN" -H "Content-Type: application/json" `
  -d '{"id":"demo","verify_disk":true}' http://127.0.0.1:8080/api/admin/trust/verify
```

### Sharing controls

Sharing is opt-in and does not start when the server starts. Two permissions
are required: the persisted global switch and the per-item opt-in. The admin
console exposes the same controls as the CLI; the full runtime contract is in
[SHARING.md](SHARING.md).

```json
{"enabled": true}
```

`POST /sharing/master` is the global switch. It is off by default and after a
schema 1 upgrade. Turning it on is only a permission: it never starts a session.
Turning it off persists the change, stops live sessions with a bounded wait and
preserves opt-ins and resumable partial data. The response repeats `enabled`,
`stopped`, `timed_out` and the fresh `sharing` status. While the switch is off,
start, resume, magnet metadata fetch, discovery and reachability probes are
refused.

```json
{"id": "demo", "mode": "auto"}
```

`mode` defaults to `auto`: seed when the files are present, download when the
item has a lock with piece metainfo and needs pieces. `seed` requires complete
verified files; `download` requires a writable volume and existing metainfo.
`enable` also evaluates the licence policy from the manifest fields and, when a
field is missing, from the repository metadata stored in the lock. A gated,
conditional, undeclared or otherwise unverified item needs
`"accept_license_risk": true` on a LAN and is refused in wide mode. An item
without an archived README or licence file is allowed with a warning on a LAN
and refused in wide mode. An item marked `redistributable = false` is always
refused. The status and the `409` item object report `license_source`
(`manifest` or `repository`) and `license_files`. The policy gate applies only
when the opt-in may seed:
`"mode":"download"` is never refused, and `"mode":"auto"` is treated as seed
only when a lock with complete files already exists. A missing acknowledgement returns `409` with
`{"error":"license_ack_required","item":{...}}`; a hard block returns `409` with
`{"error":"sharing_blocked","item":{...}}`. The same check runs again before
seeding starts, so a later manifest change cannot reuse an old acknowledgement.
Every control route accepts `id` for one item or `ids` for several; `enable`
and `disable` require at least one. Omitting both from `start`, `stop`, `pause`,
`cancel`, or `resume` applies the action to every opted-in item or active
session. `backfill` accepts `ids` or an empty body. `GET /sharing/metrics`
returns `application/openmetrics-text` and is covered by the same admin
authentication as every other route here.

### Sharing configuration editor

`GET /sharing/settings` returns the raw `[sharing]` block and the SHA-256 of the
complete configuration file. `PUT /sharing/settings` accepts the edited block
and that hash:

```json
{
  "toml": "[sharing]\nenabled = false\nmode = \"lan\"\n...",
  "base_sha256": "64 hex characters"
}
```

Arca replaces only the `[sharing]` table and its sub-tables, leaving comments
and every other section untouched. It validates the complete candidate through
the normal configuration loader on a same-directory temporary file, writes a
timestamped backup, replaces the file after validation, and verifies the bytes on
disk. A stale hash returns `409`. The change takes effect after `arcad`
restarts; the response reports `"restart_required": true`.

### Update check

`GET /update` reads the latest published release of `arca-localhub/ARCA` from the
GitHub Releases API and compares its semantic version with the running `arcad`.
`POST /update/check` forces the same check. The result is cached for 24 hours in
`<state_dir>/update.json`; the GET reuses a fresh cache, the POST always
refreshes it. Conditional requests use the stored ETag.

The check is informational. Arca never downloads or replaces its binary, and the
response contains no install action. When GitHub is unreachable, a cached result
is returned with `stale: true` and `error` set; without a cache, `latest` is
null, `available` is false, `release_url` points at the releases page and
`error` describes the failure.

```json
{
  "current": "0.7.0",
  "latest": "0.7.1",
  "available": true,
  "release_url": "https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1",
  "release_name": "Arca v0.7.1",
  "published_at": "2026-12-24T00:00:00Z",
  "checked_at": "2026-12-24T12:00:00Z",
  "stale": false,
  "error": null,
  "platform": "windows-x86_64",
  "asset": {
    "name": "arcad-0.7.1-x86_64-pc-windows-msvc.zip",
    "url": "https://github.com/arca-localhub/ARCA/releases/download/v0.7.1/arcad-0.7.1-x86_64-pc-windows-msvc.zip",
    "size": 12345678,
    "sha256_url": "https://github.com/arca-localhub/ARCA/releases/download/v0.7.1/arcad-0.7.1-x86_64-pc-windows-msvc.zip.sha256"
  },
  "installer": null,
  "sums_url": "https://github.com/arca-localhub/ARCA/releases/download/v0.7.1/SHA256SUMS"
}
```

`asset` is the archive whose name matches the running platform (`windows-x86_64`,
`linux-x86_64`, or `linux-aarch64`); it is null on an unsupported platform.
`installer` is present only on Linux and points at
`arca-install-<version>.tar.gz`. `asset.sha256_url` and `sums_url` point at the
sidecar and `SHA256SUMS`. Release and asset URLs are accepted only from the
project's GitHub release pages. The response is intended for the admin console;
it is not exposed publicly.

### Other admin bodies

| Endpoint | Body |
|---|---|
| `/providers/models` | `{"provider":"ollama"}` |
| `/providers/test` | `{"provider":"ollama","model":"optional-model"}` |
| `/tasks/test` | `{"task":"docs"}`; task is `docs`, `tags`, or `curator`. |
| `/docs/generate` | `{"item_ids":["my-model"]}` or `{"all":true}`. Optional `langs` array (`["en","it"]`) or a single `lang`; defaults to English. |
| `/proposals/{id}/approve` | `{"apply_tags":true,"force":false}`. `force` allows approval of a stale proposal. |
| `/proposals/{id}/reject` | `{"reason":"..."}`; optional. |
| `/fs/list` | `{"path":""}` returns roots; `{"path":"E:\\"}` lists one directory. |
| `/fs/usage` | `{"path":"E:\\downloads\\my-model"}` returns a metadata-only recursive size. |
| `/sources/scan` | `{"path":"E:\\downloads","depth":12,"max_entries":200000}`; the result has `candidates` and, for an Arca archive, `archive_items` (each with `exists`, `has_files`, `has_lock`, `importable`). |
| `/manifest/inspect` | A draft item plus an optional `volume`. |
| `/volumes/check` | `{"id":"cold","root":"E:\\arca-cold","mode":"new","create":true,"read_only":false}`. Read-only dry run. |
| `/volumes` | The same body plus `base_sha256` and an optional `archive_name`. Appends one volume. |
| `/volumes/{id}` | `{"read_only":true,"base_sha256":"..."}`. |
| `/sharing/master` | `{"enabled":true}` or `{"enabled":false}`. |
| `/sharing/settings` | `{"toml":"[sharing]...","base_sha256":"..."}`. Replaces only the `[sharing]` block. |
| `/sharing/download` | `{"magnet":"magnet:?xt=urn:btih:...","id":"demo","target":"01_modelli/demo"}`; `input` is accepted as an alias for `magnet`. |

`/providers/test` and `/tasks/test` wait up to 15 minutes so a cold model load
can finish. Ollama does not expose a load percentage; the admin console shows an
indeterminate progress bar, the model, and the elapsed time instead.

## Status codes

| Status | Meaning |
|---|---|
| `200` | Success. |
| `206` | Partial file response to a Range request. |
| `400` | Invalid JSON, unsafe path, invalid target, or a rejected operation. |
| `401` | Missing or invalid token. |
| `403` | Admin disabled, loopback-only violation, origin mismatch, or path outside a volume. |
| `404` | Item, repository, file, document, job, or proposal not found. |
| `409` | Item not complete, a manifest or configuration base hash is stale, a replacing upsert needs `confirm_replace`, or sharing policy refuses the operation. |
| `500` | Server-side failure; details may be in the server log. |

Error responses use JSON with an `error` string. Validation failures may also
include a `details` array.

## Operational limits

- Public routes are read-only.
- There is no built-in TLS; use a reverse proxy for untrusted networks.
- Admin and runner tokens are independent; both may be required.
- Admin endpoints should not be exposed by a public reverse proxy.
- Query-string tokens are supported but are not the recommended form for
  scripts.
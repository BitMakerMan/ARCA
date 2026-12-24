# Configuration and operations

Arca is configured by one TOML file and a small state directory. The archive
itself is data, not configuration: it can be backed up, moved, or placed on
another disk independently.

After the first start, the admin console **Settings** tab edits the operational
configuration: access tokens, the listener address, Hugging Face access, the
download engine, AI providers, sharing, documentation and advanced runtime
values. The TOML remains the bootstrap and recovery file, because `arcad` reads
the bind address and access tokens before the console exists.

The default configuration file is `arca.toml`. The double-click launcher uses
`config\arca.toml` next to `arcad.exe`.

## First start

With no configuration, the launcher creates:

```text
C:\Arca\
  arcad.exe
  config\
    arca.toml
    state\          created when the server starts
  archivio\
    manifest.json
    00_meta\
```

The content folders `01_modelli\`, `02_dataset\`, and `03_software\` appear
when items are first downloaded or imported. Their names are part of the
layout contract.

No network access is required to start. Arca does not scan for or attach any
other archive automatically; volumes are used only after they are configured or
adopted.

`arcad.exe init` creates the configuration and archive. Running `serve` (or the
no-argument launcher) creates `state\` and starts the server. Editing the TOML
requires a restart.

## Linux and Raspberry Pi layout

The Linux installer uses absolute paths because the service has its own working
directory:

```text
/usr/local/bin/arcad          executable, root-owned
/etc/arca/arca.toml           configuration, root:arca, mode 0640
/etc/arca/arca.env            optional service environment, root:arca, mode 0640
/var/lib/arca/                state, cache, jobs and credentials
/mnt/arca/archivio/           archive root on the data disk
/etc/systemd/system/arcad.service
```

The unit runs as the unprivileged `arca` user with `ProtectSystem=strict`,
`ProtectHome=read-only`, `PrivateTmp`, `NoNewPrivileges` and write access only
to `/var/lib/arca` and the archive root. It also uses
`RequiresMountsFor=` and `ConditionPathIsMountPoint=`. The service therefore
does **not** start if the archive mount point is missing, which prevents writes
to an empty mount directory that a later mount would hide.

The installer writes `state_dir`, `cache` and the volume `root` as absolute
paths. Keep them absolute when editing a service configuration. Relative paths
would be resolved from `/etc/arca` under systemd, not from the archive.

Useful commands:

```console
systemctl status arcad
journalctl -u arcad -f
sudo -u arca /usr/local/bin/arcad --config /etc/arca/arca.toml info
```

See [INSTALL-LINUX.md](INSTALL-LINUX.md) for disk preparation, the mount guard,
TLS exposure, upgrades, backups and uninstall, and [PLATFORMS.md](PLATFORMS.md)
for the support matrix and pending hardware gates.

## Full TOML example

```toml
[server]
bind = "127.0.0.1:8080"
token = ""
refresh_secs = 30
cache = "arca-index.json"

[admin]
token = ""
state_dir = "state"

[engine]
hf_endpoint = "https://huggingface.co"
hf_token = ""
hf_token_env = "HF_TOKEN"
download_jobs = 8
reserve_gb = 50.0

[registry]
blob_store = false
# ollama_registry = "https://registry.ollama.ai"
# ollama_token_env = "OLLAMA_REGISTRY_TOKEN"

[trust]
mode = "local_only"            # local_only | lan_trusted | strict
keys_file = "trust-keys.toml"  # relative to the configuration directory
quarantine = true
require_for_sharing = false
require_for_runner = false
# max_signature_age_secs = 0   # 0/absent = no default cutoff
# require_current_revision = false

[[volumes]]
id = "archivio"
root = 'C:\Arca\archivio'
read_only = false
```

TOML literal strings in single quotes are convenient for Windows paths. On
Linux, a volume root can be written as `root = "/srv/arca/archivio"`.

## [server]

| Key | Type | Default | Description |
|---|---|---|---|
| `bind` | string | `127.0.0.1:8080` | Listen address. Use `0.0.0.0:8080` to accept LAN connections. |
| `token` | string | empty | Runner token. If empty, `ARCA_TOKEN` is used; if that is also empty, public access is open. |
| `refresh_secs` | integer | `30` | Index refresh interval in seconds. `0` disables periodic refresh. |
| `cache` | path | `arca-index.json` | Index snapshot written by `serve` at startup and by `index`. Relative paths are resolved from the configuration directory. |

The public UI, `/health`, `GET /v2` and `GET /v2/` remain reachable without the
runner token. Every other public route, including OCI manifests and blobs,
requires the token when it is enabled. See
[API.md](API.md#authentication).

The launcher can try subsequent ports when the configured port is busy. An
explicit `serve` command fails if its `--bind` address is already in use. Only
one server may use a configuration at a time; Arca holds `state\server.lock`.

## [admin]

| Key | Type | Default | Description |
|---|---|---|---|
| `token` | string | empty | Admin token, sent as `X-Arca-Admin`. If empty, `ARCA_ADMIN_TOKEN` is used; if both are empty, admin is loopback-only. |
| `state_dir` | path | `state` | Admin and job state. Relative paths are resolved from the configuration directory. Created by `serve`. |

Admin is enabled when a token is present or the bind address is loopback. With a
non-loopback bind and no admin token, the admin plane is disabled. Admin and
runner tokens are independent; when both are set, admin requests must send both
headers.

`state_dir` can be on a separate disk from the archive. It contains provider
credentials and job history, so protect it accordingly. It also holds
`update.json`, the cached GitHub release check used by the admin update notice
(24-hour TTL). That file contains only public release metadata.

## [engine]

| Key | Type | Default | Description |
|---|---|---|---|
| `hf_endpoint` | string | `https://huggingface.co` | Hugging Face or compatible mirror endpoint. Must start with `http://` or `https://`. A trailing slash is removed. |
| `hf_token` | string | empty | Hugging Face token for private or gated repositories. |
| `hf_token_env` | string | `HF_TOKEN` | Environment variable checked when `hf_token` is empty. |
| `download_jobs` | integer | `8` | Parallel file downloads per item, clamped to 1-32. |
| `reserve_gb` | number | `50.0` | Free space to leave on the target volume, in decimal GB. Must be non-negative. |

Hugging Face token precedence:

1. The token saved in **Settings > Hugging Face** (`state/control.json`).
2. `engine.hf_token` in the TOML, if non-empty.
3. The environment variable named by `engine.hf_token_env` (default `HF_TOKEN`).
4. `HUGGING_FACE_HUB_TOKEN`.

The console shows only whether a token is set and its source; it never returns
the value to the browser. A new token string replaces the saved one, `***`
keeps it, and an explicit clear removes it. The CLI and the admin console read
the same precedence.

This token is only for upstream Hugging Face access. It is not the runner token
and not the admin token.

`download_jobs` and `reserve_gb` in the TOML are the startup defaults. The admin
console stores the live engine settings in `state/control.json`, initialized
from these values. **Settings > Download engine** edits them, and the CLI reads
the same file unless `--jobs` or `--reserve-gb` overrides it. There is no second
source of truth to keep in sync.

## [registry]

| Key | Type | Default | Description |
|---|---|---|---|
| `blob_store` | boolean | `false` | Store every locked file once under `00_meta/objects/sha256`. |
| `keep_releases` | integer | `0` | Historical releases to snapshot before `--update` or `--force`. Zero keeps only the live target. |
| `retention` | array of tables | empty | Per-artifact `keep` overrides; see below. |
| `ollama_registry` | string | `https://registry.ollama.ai` | Registry used for `ollama://` and bare `name:tag` references. An explicit `http://` base is accepted for a private registry. |
| `ollama_token` | string | empty | Bearer token for private Ollama/OCI repositories. |
| `ollama_token_env` | string | `OLLAMA_REGISTRY_TOKEN` | Environment variable read when `ollama_token` is empty. |
| `allow_private_registry` | boolean | `false` | Permit loopback, private and link-local registry hosts. |
| `registry_hosts` | array of strings | empty | Extra public hostnames accepted by the registry client and its redirect policy. |

### Ollama and OCI registries

An item with `repo = "ollama://library/qwen3"` and `revision = "8b"` archives a
complete Ollama bundle: model weights, template, parameters, system prompt,
licence, config and the exact manifest bytes. Arca talks to the OCI registry
directly; it never runs `ollama` and never pushes to the registry. The download
verifies every layer digest and size, keeps the selected manifest verbatim as
`manifest.json`, and writes the lock last. The lock records `repo_type =
"ollama"`, the selected manifest digest as `commit`, and the bundle facts under
`repo_meta.bundle`. The file list in the lock remains the content authority.

Only `ollama.com`, `registry.ollama.ai` and other `ollama.ai` subdomains are
accepted as item references by default. A private, loopback or link-local
registry also needs `allow_private_registry = true`; any other public reference
host must be listed in `registry_hosts`. Manifest and blob downloads may
redirect to a public HTTPS object store or CDN, as `registry.ollama.ai` does
with Cloudflare R2: those public HTTPS targets are followed even when they are
not listed, while plain HTTP and private targets still follow the allowlist.
The token is never forwarded to a different host and every blob is verified
against its digest. The token is read from `ollama_token` first and then from
the environment variable named by `ollama_token_env`. An OCI bearer challenge is
answered with that token.

The `variant` item field selects a platform from a manifest list. An explicit
`os/arch` or `os/arch/variant` value wins; a full `sha256:` digest selects that
manifest directly. Without a selector Arca prefers `linux/amd64`, then
`linux/arm64`, then the first available entry. The inspect response lists every
variant so the operator can choose before adding the item. A failed layer leaves
no visible release: the descriptor and aliases are written only after the lock.

```toml
[registry]
ollama_registry = "https://registry.ollama.ai"

[[volumes]]
id = "archivio"
root = "/srv/arca/archivio"
read_only = false
```

When `blob_store` is enabled, Arca stores the files of a completed lock in the
content-addressed object store. A hardlink is preferred when the target and the
object are on the same filesystem; otherwise Arca writes a verified copy. Adopted
content and git checkouts are copied rather than hardlinked, so a later edit of
an external file cannot change an object. During a `copy` or `move` import, if
the source preview matches an object already present on the destination volume,
Arca writes the target from that object instead of reading the source again; a
missing or differently sized object falls back to the source. Ingest and
garbage collection are also available as explicit admin actions under
**Settings > Advanced**; automatic ingest never fails a completed download, it
only logs a warning.

With `keep_releases` greater than zero, an update snapshots the current target
under `00_meta/snapshots/<artifact>/<release>` before the download starts.
Model and dataset files are hardlinked when possible; git checkouts are copied.
The previous descriptor points at the snapshot, so it stays available after the
target is replaced. Zero disables new snapshots: the previous descriptor is
marked metadata-only when its target is reused, and its bytes are not preserved.
Retention pruning never runs unless `keep_releases` is greater than zero or the
operator runs it explicitly. Pruning keeps the current release plus the newest
`keep` historical releases, turns older descriptors into metadata-only entries
and removes their snapshot directories. A preview is read-only; apply refuses a
read-only volume. Pinned releases are never pruned and do not consume a
retention slot.

```toml
[registry]
blob_store = true
keep_releases = 1

[[registry.retention]]
artifact = "org/model-name"
keep = 3
```

The object store does not replace the lock. A lock remains the proof that the
item is complete, and release descriptors remain derived metadata. Old archives
without `00_meta/objects` keep working. The store holds one object per SHA-256.
With `blob_store` enabled, a Hugging Face download hardlinks each verified target
into the store, so the target is a link to the object and bytes are not
duplicated; when the object already exists, the target is relinked to it on a
best-effort basis (a target in use stays independent). Admin ingest on an older
archive stores objects but does not relink existing targets, so it does not
reclaim their duplicate bytes.

## Settings in the admin console

The **Settings** tab replaces the old Engines configuration tab. Its sub-pages
are:

| Page | What it owns | Applies |
|---|---|---|
| Access & security | `bind`, runner token, admin token | Restart |
| Hugging Face | endpoint, token, token variable | Immediately, new jobs |
| Download engine | reserve, parallel downloads | Immediately, new jobs |
| AI providers | providers, models, task map | Immediately |
| Sharing | common `[sharing]` keys | Restart |
| Documentation | automatic proposal settings | Immediately |
| Advanced | refresh, cache, raw `[sharing]` TOML, redacted file, backups | Restart |

Access and Advanced edits validate the complete TOML, write a timestamped
backup, use a base SHA-256 to prevent lost updates, and replace the file
atomically. Secrets are write-only: responses expose `*_set` and `*_source`,
and the advanced view redacts `server.token`, `admin.token` and
`engine.hf_token` as `***`.

Rare and dangerous settings are visible in **Advanced**, not hidden. A bind or
token change can still lock the operator out of the console, so keep shell
access and the TOML file. To recover, edit `arca.toml` and restart `arcad`, or
run `arcad init` for a fresh configuration.

The **Overview** tab starts with a setup checklist: volume, optional Hugging
Face token, engine/provider, optional sharing, first import.

## [sharing]

Sharing has an additive, optional `[sharing]` block. It is disabled by default
and is not required to archive or serve models. **It is experimental: do not
enable it until further notice.** Enabling an item and starting a session are
separate explicit actions; no listener or discovery traffic starts before both,
and startup stays inert. A persisted global switch in `state/sharing.json` is a
third permission and is off by default; a schema 1 file upgrades fail-closed.
Keys, discovery, reachability, limits and the licence gate are documented in
[SHARING.md](SHARING.md#configuration). The token and volume rules above still
apply.

Process-wide sharing bounds are additive keys with validated clamps:

| Key | Type | Default | Description |
|---|---|---|---|
| `global_max_connections` | integer | `128` | Cap on concurrent peer connections across all sharing sessions and metadata downloads in the process; clamped `1..=4096`. |
| `global_connection_rate_per_sec` | integer | `64` | Cap on new sharing connection attempts and accepted inbound connections per second across all sessions; clamped `1..=65536`. Per-session `max_connections`, `upload_slots` and byte-rate limits remain. |

Any non-loopback or wide exposure requires the mandatory
reverse-proxy/firewall contract in
[SHARING.md](SHARING.md#exposure-and-reverse-proxyfirewall-contract); Arca
remains plain-HTTP and trusted-LAN by default.


## [trust]

Trust policy is additive. Configuration files without a `[trust]` section load
unchanged with `mode = "local_only"` and safe defaults (`quarantine = true`).

| Key | Type | Default | Description |
|---|---|---|---|
| `mode` | string | `local_only` | `local_only`, `lan_trusted`, or `strict` (case-normalized). `local_only` keeps legacy local/static pilot flows working with unsigned items; `lan_trusted` and `strict` require trusted signatures at consumer boundaries. |
| `keys_file` | path | `trust-keys.toml` | Trusted/revoked publisher records. Relative paths resolve from the configuration directory like `state_dir` and volume `root`; in the portable layout (`config/arca.toml`) the default is `config/trust-keys.toml`. |
| `quarantine` | bool | `true` | On failed verification, atomically rename the item target in place to `<target>.trust-bad-<stamp>` and audit; when disabled, block and audit without moving. |
| `require_for_sharing` | bool | `false` | In `local_only`, also require a trusted signature for seeding. `lan_trusted`/`strict` always require it. The default stays `false` so old configurations keep legacy local/static sharing behavior. |
| `require_for_runner` | bool | `false` | In `local_only`, also require a trusted signature for `runner pull` installs. `lan_trusted`/`strict` always require it. |
| `max_signature_age_secs` | integer | unset | Optional signature freshness cutoff. Absent or `0` means no default age cutoff. |
| `require_current_revision` | boolean | `false` | Also require the signed revision to match the current manifest revision. |

### Trust keys file

`trust-keys.toml` is a separate versioned policy file (`schema = 1`) containing
only public material:

```toml
schema = 1

[[keys]]
key_id = "rsa4096:<sha256-spki-hex>"
public_key = "<base64 SPKI DER public key>"
name = "publisher label"          # optional
scopes = ["seeding", "runner", "import"]
not_after = "2027-01-01T00:00:00Z" # optional RFC3339 retirement time

[[revoked]]
key_id = "rsa4096:<sha256-spki-hex>"
effective = "2026-12-24T00:00:00Z"
reason = "compromised"
```

Each `public_key` is standard base64 SPKI DER and must parse as RSA-4096. The
loader derives `rsa4096:<hex SHA-256(SPKI DER)>` and rejects the file when it
does not equal `key_id`; malformed base64/key material, unsupported schema,
unknown scopes or fields, duplicate entries, invalid `not_after`/`effective`
timestamps and private key material all fail closed. `scopes` lists the purposes
the key is trusted for (`serving` public visibility accepts any non-empty
trusted scope; `seeding`, `runner` and `import` are checked explicitly at their
boundaries).

Multiple `[[keys]]` records are supported and all active keys are accepted.
That is how rotation overlap works: add the new key, re-sign items, then retire
the old one. A key with `not_after <= now` is retired and fails new
verification with structured reason `retired_key`; a `not_after` in the future
is reported as `scheduled_retirement` and remains usable until effective.
Revocation records behave similarly: `effective <= now` means `revoked` and
fails closed with `revoked_key`; a future `effective` is
`scheduled_revocation` and remains usable until then. Retired/revoked keys are
listed with structured state by `arcad trust key list` and admin
`GET /api/admin/trust`; active keys report overlap when more than one key is
currently active. Missing or corrupt keys files fail policy loading when the
mode requires signatures; a corrupt existing file also fails validation.

Use `arcad trust key add/list/revoke/retire` or the additive admin endpoints
`POST /api/admin/trust/keys/{add,revoke,retire}` to manage the file. Mutations
validate the existing content first, preserve existing records, reject invalid
or private-key content without rewriting it, and replace the file atomically
using public material only; lifecycle actions and sign/re-sign operations are
appended to `state/trust-audit.jsonl`. `--keys-file` lets `trust key` operate on
a keys file directly when the configuration cannot load because the keys file
is corrupt. Never put private keys in this file or any config backup.

Streaming verification uses a fixed 64 KiB read buffer per file, so large items
are verified without loading whole files into memory. A persisted cross-process
checkpoint format is not implemented: SHA-256 midstate is not serialized and a
forged checkpoint could bypass verification. Verification is bounded-memory,
idempotent and restartable at item level; the content root and file list still
bind the result.

### Per-item trust status and admin controls

Operators can see trust state per item in `trust verify`/`trust inspect` (alias
`status`), `verify --hash`, the public `GET /api/items/{id}` response,
`GET /api/admin/trust`, and the admin console (Overview and Sharing trust
panels plus item detail). The unified states are `unsigned`, `unverified`,
`verified`, `revoked`, `retired`, `tampered`, and `quarantined`, with publisher
key id, content root, structured reason and mode/scope when known. `verified`
means a valid signature from a trusted, active publisher key matched the lock
and content root; hash integrity alone is never labelled verified.

Timestamps are explicit:

- `checked_at`/`checked_at_source: "live"` is computed when the status is
  evaluated and is not persisted; it means "this response checked the item at
  this time".
- `signed_at` is the persisted timestamp inside the signed sidecar payload.
- `blocked_at` is the persisted timestamp of the quarantine/block record in
  `state/trust-state.json`.

The admin trust view lists **all** indexed items plus persisted blocked items,
including items hidden from public routes in `lan_trusted`/`strict`; it never
returns private keys or tokens. Public `/api/items/{id}` keeps D34 visibility
(visible in `local_only`; hidden `404` in stricter modes when unsigned/untrusted).
Admin actions are audited in `state/trust-audit.jsonl`:
`POST /api/admin/trust/verify` (full disk content-root re-check, optional
`verify_disk`, default true), `POST /api/admin/trust/sign` (server-local private
key path; verifies files/content root and writes only the sidecar, never the
lock or manifest), `POST /api/admin/trust/recover`, and
`POST /api/admin/trust/keys/{add,revoke,retire}`. Key revoke/retire and
quarantine recovery use confirmation in the web console. The admin API never
returns private key material or tokens.

### Policy enforcement

Policy evaluation returns structured reasons (`trusted`, `unsigned`,
`unknown_key`, `revoked_key`, `retired_key`, `signature_mismatch`,
`content_mismatch`, `malformed_descriptor`, `quarantined`, `freshness_stale`,
`revision_mismatch`, `scope_mismatch`). Integrity hashes alone are never
labelled verified.

Enforcement points:

- seeding start (`share start` / admin start) and metadata/direct sharing
  boundaries;
- completed swarm download publication before the lock is written;
- `arcad runner pull` install (verification before writing the Ollama store; the
  report records trust state and publisher key id);
- import/update paths (signed source-archive sidecars can be preserved; a
  changed file list without a new valid signature fails closed);
- public serving and catalog visibility.

Quarantined/revoked items are blocked in every mode. In `lan_trusted` and
`strict`, unsigned or untrusted items are removed from the public catalog and
return `404` on public routes (`/api/catalog`, `/api/items/{id}`, `/files/...`,
`/zip/...`, Hugging Face-compatible resolve/tree/refs routes and OCI routes);
admin endpoints still see the full archive. In `local_only`, legacy unsigned
items remain readable and servable locally.

Failed verification is quarantined with a same-volume atomic rename to
`<target>.trust-bad-<stamp>` (collision suffix `-1`, `-2`, ...) and an
append-only event in `state/trust-audit.jsonl` recording item id, reason, key id,
content root, timestamp and destination. If the volume is read-only or the
rename fails, the audit event is still recorded, the item remains blocked in
`state/trust-state.json`, and files are left in place: Arca never deletes the
source or re-baselines the lock/manifest. Quarantine state persists across
restarts; recovery requires an explicit `arcad trust recover <id>` (or the admin
`POST /api/admin/trust/recover`) action, optionally with `--restore`.

### Launch gate

Defaults keep the gate closed: `sharing.enabled = false`,
`trust.mode = "local_only"`, the persisted master switch off, and no sharing
listener or discovery traffic at startup. While the trust gate is closed,
configuration validation rejects `sharing.mode = "wide"` and public DNS-seed/DHT
discovery when sharing is enabled; static/private `sharing.peers` remain the
supported pilot path. `sharing.mode = "wide"` requires explicit
`trust.mode = "strict"`. The runtime start paths (`share start` and metadata
downloads) repeat the guard, and live discovery endpoints are skipped while the
gate is closed. Explicit config/state opt-in (`sharing.enabled`, an explicit
`lan_trusted`/`strict` trust mode and the persisted switch) is required to open
discovery; nothing auto-starts. DHT announce is wired only for seed sessions
with an allowed verified trust decision, explicit `sharing.mode = "wide"` plus
`trust.mode = "strict"`, and an effective bound listener port; `mode = "lan"`
never announces, and `sharing.discovery.dht.announce_interval_secs` (default
`900`, clamped `60..=86400`) bounds announce frequency. The seed operator
readiness contract is documented in
[DISCOVERY.md](DISCOVERY.md#seed-operator-readiness-contract); a production seed
server/crawler remains a separate future spec. The staged D39 gate decision is
recorded in
[`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md):
`lan_trusted` is open for the explicit trusted static/private LAN pilot after
S004+S005 evidence; `strict`/wide public/untrusted-peer release support remains
closed pending the named external/operational gates in that report, while the
explicit `wide` + `strict` configuration path stays gated and tested and is not
advertised as release-supported. Defaults never change (`sharing.enabled =
false`, `trust.mode = "local_only"`), and sharing stays experimental. Existing
explicit static-LAN tests continue to use static peers only.

## [[volumes]]

| Key | Type | Default | Description |
|---|---|---|---|
| `id` | string | required | Stable volume ID. Use letters, numbers, dot, hyphen, and underscore. Must be unique. |
| `root` | path | required | Volume root. Relative paths are resolved from the configuration directory. |
| `read_only` | boolean | `false` | Serve and index, but refuse downloads, imports, and manifest changes. |

At least one volume is required. Empty IDs, empty roots, and duplicate IDs make
the configuration invalid.

### One item, one volume

An item must live entirely on one volume. Arca does not span an item across
disks, use JBOD, or combine volumes into one logical filesystem. A disk failure
therefore loses only the items stored on that disk. If the same item appears on
multiple volumes, the index prefers the complete copy; ties go to the volume
listed first in `arca.toml`.

Adding a volume:

```toml
[[volumes]]
id = "cold"
root = 'E:\arca-cold'
read_only = true
```

Restart Arca after changing the configuration. If a volume root is unavailable
when the index is rebuilt, it contributes no items to that catalog. If a volume
disappears after indexing, file requests fail until it is reconnected and the
index is rebuilt. Planning, import, manifest and download routes refuse an
unavailable root instead of treating it as an empty archive.

### Read-only volumes

`read_only = true` is an application-level guard, not a filesystem permission.
Arca still indexes, serves, and verifies the volume, but rejects download,
import, and manifest-apply operations. Use operating-system permissions as a
second layer when the data must be protected from other processes.

Adopted archives start read-only. Enable writes only after confirming that no
other tool is writing to the same manifest or files.

## Tokens

Generate long random values and keep them out of source control:

```powershell
[guid]::NewGuid().ToString('N')
```

Set them in `arca.toml`:

```toml
[server]
token = "runner-token-value"

[admin]
token = "admin-token-value"
```

Or provide them for one session:

```powershell
$env:ARCA_TOKEN = "runner-token-value"
$env:ARCA_ADMIN_TOKEN = "admin-token-value"
.\arcad.exe --config .\config\arca.toml serve
```

Precedence:

| Setting | Source order |
|---|---|
| Runner token | `server.token`, then `ARCA_TOKEN`, then open |
| Admin token | `admin.token`, then `ARCA_ADMIN_TOKEN`, then loopback-only |
| HF token | Settings (`state/control.json`), then `engine.hf_token`, then `hf_token_env`, then `HUGGING_FACE_HUB_TOKEN` |

Tokens are read when the configuration is loaded. Restart after changing the
runner or admin token. Hugging Face settings saved in the console apply to new
jobs immediately. The admin token is only accepted in the `X-Arca-Admin` header,
not in the query
string. The runner token accepts `Authorization: Bearer ...` or `?token=...`.

## Paths

- A relative volume `root`, `state_dir`, and `cache` are resolved from the
  directory containing `arca.toml`.
- A relative `--config` path is resolved from the current working directory.
- `--data-dir` is used only when an instance is initialized; it does not
  relocate an existing archive.
- A volume root is a directory, not a drive letter or a filesystem definition.
  Mount points and drive mappings are handled by the operating system.

## Budget and space

The archive budget lives in `manifest.json`, not in `arca.toml`:

```json
{
  "schema": 1,
  "archive": {
    "name": "Arca",
    "default_tier": "core",
    "budget_gb": 1600.0
  }
}
```

- `budget_gb` defaults to 1600 GB and must be greater than zero.
- `default_tier` determines what counts against the budget: `core` counts core
  items, `extended` counts core and extended, and `optional` or `all` count all
  tiers.
- Manifest edits that increase the default-tier total beyond the budget are
  rejected. If the manifest is already over budget, a change that does not make
  it worse is allowed with a warning.
- `plan` reports budget and free-space overruns as warnings.
- `download` enforces free space on the target volume plus `reserve_gb`; it does
  not use `budget_gb` as a hard stop. Use `plan` before a large download.
- Sizes are decimal GB: 1 GB = 1,000,000,000 bytes.
- `reserve_gb` protects the volume from being filled completely during a
  download.

Budget and free space are evaluated per selected volume. An item never spans
volumes, so planning a volume requires enough space on that volume alone.

## Archive data layout

The on-disk layout is a stable contract:

```text
<volume>/
  manifest.json
  00_meta/
    locks/
      <id>.json
    releases/
      <artifact-key>/
        <release-key>.json
    aliases/
      <artifact-key>.json
    snapshots/
      <artifact-key>/
        <release-key>/
    objects/
      sha256/
        <xx>/
          <hex>
    checksums/
      <id>.sha256
    selections/
      <id>.txt
    logs/
    backups/
      manifest-<timestamp>.json
    audit.jsonl
    provenance.jsonl
  01_modelli/
  02_dataset/
  03_software/
```

The folder names `00_meta`, `01_modelli`, `02_dataset`, and `03_software` are
kept unchanged for compatibility with existing archives. Do not rename them.

- `manifest.json` is the plan and the source of truth for item metadata.
- `00_meta/locks/<id>.json` is the completion proof. A lock is written after
  every file is in place and verified.
- `00_meta/releases` holds immutable release descriptors, one per artifact and
  release. `00_meta/aliases` maps mutable names such as `latest` to a release.
  Both are derived sidecars: an archive without them still indexes, and the
  admin backfill can create them. The lock always wins on a mismatch.
- `00_meta/snapshots` holds the previous target of an update when
  `registry.keep_releases` is greater than zero. A snapshot is a hardlink or
  verified copy; the descriptor points at it. Pruning removes the directory and
  turns the descriptor into metadata only.
- `00_meta/objects/sha256` holds content-addressed objects when
  `registry.blob_store` is enabled. Two hex characters are the fan-out
  directory; an object has no extension and its name is its SHA-256. The object
  store is additive and can be collected or repopulated independently.
- `checksums` and `selections` are written alongside a lock when applicable.
- `backups` contains timestamped manifest copies made before admin manifest
  edits.
- `audit.jsonl` is an append-only record of admin manifest edits.
- `provenance.jsonl` is an append-only record of lock creation.
- `00_meta/logs` is part of the reserved layout; job logs live under
  `state\logs`.
- Item targets are stored relative to the volume root.

Because locks store relative paths, moving an entire volume root is safe after
updating `root` in the configuration. Moving individual item directories
without rewriting their locks is not safe.

## Manifest schema

`manifest.json` uses schema 1:

| Field | Description |
|---|---|
| `schema` | Must be `1`. |
| `archive.name` | Archive name. |
| `archive.root` | Recorded archive root. |
| `archive.created`, `archive.updated` | Timestamps. |
| `archive.default_tier` | `core`, `extended`, `optional`, or `all`; controls the budget basis. |
| `archive.budget_gb` | Budget in decimal GB, default 1600. |
| `archive.description` | Optional description. |
| `defaults.model` | Default `allow` / `ignore` glob sets for models. |
| `defaults.dataset` | Default `allow` / `ignore` glob sets for datasets. |
| `defaults.git` | Default `allow` / `ignore` glob sets for git items. |
| `items` | Array of manifest items. |

Item fields:

| Field | Description |
|---|---|
| `id` | Required. Letters, numbers, dot, hyphen, underscore. Unique within the volume. |
| `family`, `category`, `format`, `role`, `notes`, `tags` | Catalog metadata. |
| `kind` | `model`, `dataset`, `git`, or `manual`. |
| `repo` | Hugging Face repository or git URL. Required for non-manual items. |
| `tier` | `core`, `extended`, or `optional`. |
| `size_gb` | Declared size in decimal GB. |
| `license` | Free-form license identifier. |
| `gated`, `redistributable` | Boolean or string flags. |
| `target` | Required. Item directory relative to the volume root. |
| `revision` | Requested revision; defaults to `main`. |
| `allow`, `ignore` | Per-item glob overrides. |
| `select` | Sharded selection rule with `pattern`, `count`, `spread`, and `extra`. |
| `docs` | Documentation references. |
| `download_last` | Sorts the item later in download plans. |

Manifest validation rejects unknown schema versions, duplicate IDs, invalid
targets, non-manual items without a repository, and negative sizes.

## Lock format

Locks are JSON under `00_meta/locks`. They describe the resolved content, not
the request:

| Field | Description |
|---|---|
| `id` | Item ID. |
| `repo` | Source repository. |
| `repo_type` | `model`, `dataset`, or `git`. |
| `commit` | Immutable commit or git HEAD. |
| `revision_requested` | Revision requested in the manifest. |
| `downloaded_at` | Lock creation time. |
| `target` | Item directory relative to the volume root. |
| `total_bytes` | Sum of file sizes. |
| `files` | Array of `path`, `size`, `sha256`. |
| `selection` | Optional selection rule used for the download. |
| `piece_size`, `pieces`, `piece_protocol`, `info_dict` | Optional piece-level metadata for sharing. `share backfill` derives the piece fields for complete locks; the sharing start path also records `info_dict`, the hex-encoded v1 info dictionary. Ordinary downloads and legacy locks omit them. |

Locks are atomic: temporary writes are replaced into place, and the lock is the
last artifact written. A lock present means the files were complete at that
time; `verify` checks them again. Manifest and lock schemas remain compatible
with legacy archives, so an existing archive can be adopted without a rewrite.

Git locks record the commit and target; their file array may be empty.
Verification for git items checks the repository directory rather than hashing
every working-tree file.

## State directory

`state_dir` (default `state\`, relative to the configuration) contains:

```text
state/
  control.json       providers, tasks, HF access, engine settings, docs settings, sources
  jobs.json          persistent job queue
  curation.json      approved curation overlay
  sharing.json       sharing schema 2: global switch, opt-ins, pause and licence acknowledgements
  trust-state.json   persistent trust quarantine/blocked items (schema 1)
  trust-audit.jsonl  append-only trust quarantine/denial audit events
  server.lock        single-instance lock
  logs/              job logs
  zips/
    <item-id>/
      <revision>.zip cached ZIP export of a complete git item
  proposals/
    <id>.json        staged documentation proposals
  docs/
    <item-id>/
      docs.json      approved English document (historical name)
      docs.md        rendered English Markdown
      docs.it.json   approved Italian document
      docs.it.md     rendered Italian Markdown
```

`zips/` is a disposable cache for `GET /zip/{id}`: deleting it only forces the
next request to rebuild the archive. A build that fails leaves no `.zip`, and a
new revision replaces the previous cache entry.

English keeps the historical `docs.json` and `docs.md` names. Other languages
use `docs.<lang>.json` and `docs.<lang>.md`. A document without a `lang` field
is treated as English, so archives created before 0.3.0 remain readable. The
`docs.languages` setting chooses the variants generated automatically; the
admin console can select languages per manual generation and approves each
variant independently.

`control.json` can contain provider API keys and the Hugging Face token. It is
separate from the archive and should be protected and backed up as sensitive
configuration. It is written with mode `0600` on Unix. The admin
`GET /api/admin/control` response masks keys; a `PUT` with `***` preserves the
stored value.

Each provider entry also stores the last discovered model catalog:

```json
{
  "id": "ollama",
  "base_url": "http://127.0.0.1:11434/v1",
  "models": ["qwen3.8:27b"],
  "model_catalog": [
    {"id": "qwen3.8:27b", "context_length": 262144, "capabilities": ["text", "vision", "tools"]}
  ],
  "models_fetched_at": "2026-12-14T08:16:48Z"
}
```

`model_catalog` holds the structured metadata shown in the provider model list
and in the task model dropdowns. `models` remains a plain ID list for older
clients and job code. Both are metadata only: no prompts, responses, or
secrets. The cache survives restarts, is replaced by **Refresh models**
(`POST /api/admin/providers/models`), and is preserved when the provider form is
saved without the cache fields as long as the base URL does not change.

The state directory is not required to serve existing content, but jobs,
providers, proposals, published docs, and curation are lost if it is deleted.
Manifest and locks are enough to reconstruct the catalog itself.

## Operations

### Initialize an instance

```powershell
.\arcad.exe init --config .\config\arca.toml --name "Arca"
.\arcad.exe --config .\config\arca.toml serve
```

`init` creates the configuration, volume directories, and empty manifest.
`serve` creates the state directory and starts the index.

### Adopt an existing archive

```powershell
.\arcad.exe adopt `
  --config .\config\arca.toml `
  --id legacy `
  --root E:\archive
```

The volume starts read-only. Arca reads the manifest and locks and writes
nothing in the adopted root. Restart to load it. Set `read_only = false` (or use
`--writable` during adoption) only when no other process is writing.

### Add another volume

From the console, use **Admin → Volumes → Add volume**:

1. Choose **New volume** for an empty disk or folder, or **Adopt existing
   archive** for a folder that already has `manifest.json`.
2. Browse to an absolute local path or a UNC share, then run **Check folder**.
   The dry run validates the path, rejects duplicates and nested volumes, checks
   write access and, for adoption, validates the manifest.
3. Save. Arca validates the complete candidate through the normal loader, writes
   a timestamped backup of `arca.toml`, replaces the file atomically and guards
   the write with the file SHA-256.
4. Read the restart prompt: the running server keeps its previous configuration.
   Stop and start `arcad`, then reload the page.

A new volume receives `manifest.json` and the `00_meta\` layout and is writable.
An adopted archive starts read-only; confirm that no other process writes to it
before enabling writes from the volume card. To add the block by hand instead:

1. Stop the server.
2. Add a `[[volumes]]` block with a unique `id` and an absolute `root`.
3. Restart the server.
4. Optionally set `read_only = true` for a volume that should only be served.

```toml
[[volumes]]
id = "cold"
root = 'E:\arca-cold'
read_only = true
```

The same rules apply to a NAS or shared folder: use the UNC path
(`\\server\share\arca`), mount it with the operating system account that runs
`arcad`, and do not store SMB credentials in `arca.toml`. Windows verbatim
prefixes (`\\?\` and `\\?\UNC\`) are accepted and stripped from the stored path.

### Move a volume

1. Stop the server and every download or import.
2. Move the entire volume root, preserving `manifest.json`, `00_meta`, and the
   content folders.
3. Update `root` in `arca.toml`.
4. Restart and run `verify`.

Do not move or rename individual item folders while keeping old locks. Locks
refer to relative paths under the volume root.

### Back up

Back up:

- `arca.toml`;
- `state\` (contains jobs, docs, curation, and provider credentials);
- each volume's `manifest.json` and `00_meta\` directory.

On the Linux service layout the same files are `/etc/arca/arca.toml`,
`/var/lib/arca/` and `<volume>/manifest.json` plus `<volume>/00_meta/`. See
[INSTALL-LINUX.md](INSTALL-LINUX.md#8-backup-and-restore) for a consistent
stop-copy-start recipe. The model and dataset files can be re-downloaded or
imported again, but the manifest and locks are what define the archive. Keep
them together.

### Migrate a legacy archive

1. Keep the archive in place; do not rewrite it first.
2. Adopt it as a read-only volume.
3. Restart and inspect the catalog.
4. Run `verify` on the items you care about.
5. Only then consider enabling writes.

The manifest and lock formats are compatible with legacy archives. Do not run a
second writer against the same volume during or after migration. If the legacy
layout contains incomplete markers (`.arca-part`, `.incomplete`), finish or
remove those downloads before importing the affected folders.

### Run more than one instance

Use a separate configuration file and state directory for each instance, and
bind them to different ports. Each instance holds its own server lock. A volume
should have only one writer at a time; serving the same read-only volume from
multiple instances is possible, but writes must be coordinated outside Arca.

### Rotate tokens or change the bind address

Use **Settings > Access & security** in the admin console, or edit `arca.toml`
(or change the environment variables), then restart. The console validates the
complete file, writes a timestamped backup and refuses to bind a non-loopback
address without an admin token. Existing client scripts must use the new runner
token. Changing `bind` also changes the admin loopback decision.

If a bad change locks the console, edit `arca.toml` from the shell and restart,
or run `arcad init` to regenerate a configuration.

### Recover from a missing volume

If a volume root is unavailable, it contributes no items to the index. Reconnect
the disk or restore the root, then restart or rebuild the index. Do not create a
new empty volume at the same path while locks still refer to the old content.

## Trust artifacts and publisher keys

Trust metadata is additive and does not change manifest schema 1 or lock schema
1. **Signed vs not:** publisher signatures cover the canonical lock payload in
the sidecar (item id, repo, commit, requested revision, total bytes, content
root, file list/hashes and `signed_at`) and the `.arcalink` envelope; target
path, publisher display name, manifests, `arca.toml`, SHA-256 hashes alone,
archive bytes and release binaries are not signed by publisher keys. Release
assets have checksums but no maintainer signature. Signatures prove provenance,
not safety or legal redistribution permission; no external security audit is
claimed. The trust CLI described in [CLI.md](CLI.md#trust) uses:

- `00_meta/trust/items/<item-id>.json` on the item's volume root: the signed
  lock sidecar. It is written atomically only on writable volumes; read-only
  volumes refuse signing. It stores the content root, publisher key id and
  signed payload fields (id, repo, commit, requested revision, total bytes,
  content root, timestamp and file list/hashes), excluding the item target.
- a local `.arcalink` JSON file chosen explicitly by the operator: portable
  provenance metadata signed with the `arca.arcalink.v1` domain. It carries the
  source, licence, gated/redistributable labels and file list; it never
  contains content bytes or grants redistribution permission.
- publisher key files stored outside the archive: a PKCS#8 PEM private key
  (mode `0600` on Unix when created by `arcad trust key generate`) and an SPKI
  DER public key derived from it. The key id is
  `rsa4096:<hex SHA-256 of the SPKI DER public key>`.

Private keys are never stored in the archive, `00_meta`, the manifest, locks,
`.arcalink`, logs, metrics or config backups. On Unix, `trust key generate`
creates the private key with mode `0600`; on Windows restrict it with an
operator-managed ACL giving access only to the Arca service account. Back them
up separately with the same restrictive permissions and explicit warning:
private key backups are sensitive material and must never enter an archive,
`.arcalink` or repository. Losing a private key requires generating a new key,
adding it to the keys file and re-signing (see [CLI.md](CLI.md#trust)); there is
no recovery backdoor. Trust policy modes, trusted/revoked/retired key records,
enforcement boundaries and quarantine are configured by the additive `[trust]`
section and `config/trust-keys.toml` described above. `verify --hash` still
reports unsigned/signed/verified/mismatch/invalid status without changing its
integrity behavior. The trust boundary is RSA-4096 key material and its file
permissions; this is not an external security audit.

## Security notes

- Arca serves HTTP without TLS. Use a TLS reverse proxy for any network beyond a
  trusted LAN.
- Do not expose `/api/admin` through a public reverse proxy.
- If both the runner and admin tokens are enabled, send both for admin calls;
  the admin token alone is not sufficient.
- Prefer headers over query-string tokens.
- Protect `state\control.json` and `config\arca.toml`; both can contain secrets.
- `read_only` is enforced by Arca, not by the operating system.
- Model licenses, dataset terms, and gated-repository conditions still apply to
  local copies and LAN distribution. Sharing evaluates the manifest
  `license`, `gated` and `redistributable` fields; see [SHARING.md](SHARING.md)
  for the block and acknowledgement rules.

## See also

- [Command reference](CLI.md)
- [HTTP API](API.md)
- [Metainfo and swarm identity](METAINFO.md)
- [Peer discovery](DISCOVERY.md)
- [Roadmap](../PLAN.md)

# Command reference

Arca is the executable `arcad.exe` on Windows and `arcad` on Linux. All
commands are available from the same binary; there is no separate daemon or
worker process.

```text
arcad.exe [GLOBAL OPTIONS] <COMMAND> [OPTIONS]
arcad     [GLOBAL OPTIONS] <COMMAND> [OPTIONS]
```

The default HTTP address is `http://127.0.0.1:8080`. On a systemd installation
the configuration is `/etc/arca/arca.toml` and the service runs as the `arca`
user; see [INSTALL-LINUX.md](INSTALL-LINUX.md).

## Global options

| Option | Default | Meaning |
|---|---|---|
| `-c, --config <PATH>` | `arca.toml` | Configuration file. The path is resolved against the current directory. |
| `--data-dir <PATH>` | next to the configuration | Archive root to create during initialization. Ignored once a configuration exists. |
| `-h, --help` | | Show help. |
| `-V, --version` | | Show the version. |

### Which configuration is used

- With **no arguments**, `arcad.exe` uses `<directory of arcad.exe>\config\arca.toml`,
  creates an empty instance there if needed, and starts the server.
- With an explicit subcommand and no `--config`, the default is `arca.toml` in
  the current working directory.
- Most commands create an empty configuration and archive if the file is
  missing. `import` requires an existing configuration. `adopt` creates a
  configuration containing the adopted volume when the file is missing.
- Relative paths inside the configuration (`cache`, `state_dir`, volume `root`)
  are resolved relative to the directory containing `arca.toml`.
- The configuration is read at startup. Restart Arca after editing it.

## Commands

| Command | Purpose |
|---|---|
| `init` | Create an empty instance: configuration, volume directories, and empty manifest. |
| `adopt` | Add an existing Arca archive as a volume without copying it. |
| `import` | Import one local folder using adopt-in-place, copy, move, or hardlink. |
| `serve` | Start the public HTTP server and the admin plane. |
| `index` | Rebuild the index from manifests and locks and write the cache. |
| `plan` | Show the selected items, completion state, free space, reserve, and budget. |
| `download` | Download Hugging Face items or Ollama bundles, or clone git items. |
| `verify` | Check lock files for presence and size; optionally re-hash them. |
| `trust` | Generate/export/manage publisher keys (add, list, revoke, retire), sign/re-sign items, verify trust status, inspect sidecars and `.arcalink` descriptors, recover quarantine. |
| `info` | Show configuration, volumes, admin state, and index totals. |
| `share` | Opt items into sharing, run foreground sessions, backfill metainfo and download from an info hash. |

---

## init

```text
arcad.exe init [--name <NAME>] [--force]
```

Creates a new instance. It ensures the archive root and the
`00_meta/{locks,checksums,selections,logs}` directories exist, writes an empty
`manifest.json`, and creates `arca.toml` if it is missing.

| Option | Default | Meaning |
|---|---|---|
| `--name <NAME>` | `Arca` | Archive name stored in the manifest. |
| `--force` | off | Rewrite an existing `arca.toml` after copying it to `arca.toml.bak`. |

`init` never overwrites an existing manifest. `--force` applies only to the TOML
file.

The default archive root is a sibling `archivio\` directory when the
configuration is in a folder named `config`, otherwise `archivio\` next to the
configuration file. Use `--data-dir` to choose another root.

```powershell
.\arcad.exe init --config .\config\arca.toml --name "Lab archive"

.\arcad.exe init `
  --config .\config\arca.toml `
  --data-dir E:\arca-data
```

---

## adopt

```text
arcad.exe adopt --id <VOLUME_ID> --root <PATH> [--writable]
```

Adds an existing Arca archive as a volume. The root must contain a valid
`manifest.json`. `adopt` reads the manifest and locks to report item and lock
counts; it does not copy, move, or rewrite anything in the adopted archive.

| Option | Required | Meaning |
|---|---|---|
| `--id <VOLUME_ID>` | yes | Stable volume ID. Letters, numbers, dot, hyphen, and underscore only. |
| `--root <PATH>` | yes | Existing archive root containing `manifest.json`. |
| `--writable` | no | Disable the default read-only protection immediately. |

Behavior:

- If the configuration does not exist, it is created with only the adopted
  volume.
- If it exists, a `[[volumes]]` block is appended and the previous configuration
  is backed up as `arca.toml.bak-<timestamp>`.
- Duplicate volume IDs and roots already used by another volume are rejected.
- The volume starts with `read_only = true` unless `--writable` is given.
- Restart Arca to load the new volume.

```powershell
.\arcad.exe adopt `
  --config .\config\arca.toml `
  --id legacy `
  --root E:\archive
```

To enable writes later, change `read_only = false` in the volume block and
restart. Do not enable writes while another process is writing to the same
archive. If the folder has no `manifest.json`, use the admin **Sources** scan
and `import` instead.

---

## import

```text
arcad.exe import --source <PATH> --id <ID> [OPTIONS]
```

Imports one local folder. Every file is hashed with SHA-256 before any write.
The default mode is `adopt`, which requires the source folder to already be
inside the target volume.

| Option | Default | Meaning |
|---|---|---|
| `--source <PATH>` | required | Folder to import. |
| `--id <ID>` | required | Item ID in the manifest and lock. |
| `--target <PATH>` | derived for `adopt` | Destination relative to the volume root. Required for `copy`, `move`, and `hardlink`. |
| `--volume <ID>` | first volume | Destination volume. |
| `--mode <MODE>` | `adopt` | `adopt`, `copy`, `move`, or `hardlink` (`link` is accepted as an alias). |
| `--kind <KIND>` | `manual` | `model`, `dataset`, `git`, or `manual`. |
| `--repo <REPO>` | none | Source Hugging Face repository or git URL. Required for non-`manual` kinds. |
| `--tier <TIER>` | existing tier, or `core` for a new item | `core`, `extended`, or `optional`. |
| `--dry-run` | off | Hash and validate, show the plan, write nothing. |
| `--force` | off | Import despite a duplicate lock, and quarantine conflicting destination files. |
| `--yes` | off | Skip the confirmation prompt. |

### Modes

| Mode | Requirements | What happens |
|---|---|---|
| `adopt` | Source is inside the selected volume. | Files stay in place. The target is derived from the source's path relative to the volume. |
| `copy` | Source can be anywhere. | Files are copied, then verified against the SHA-256 computed during the preview. When `registry.blob_store` is enabled and the destination volume already holds an object with the same size, the target is written from that object instead of the source. |
| `move` | Source can be anywhere. | Same-volume moves are rename-based; cross-volume moves copy, verify, and then delete the source. Empty source directories are pruned. A matching object can replace the read of the source before it is deleted. |
| `hardlink` | Source and volume must be on the same filesystem. | Files are hard-linked into the volume, so bytes are not duplicated. |

### Import from the admin console

The **Import** tab uses the same engine and validation. After a source folder is
chosen, the form shows a metadata-only recursive size, capped at 150,000 entries
or about six seconds; it never opens or hashes files. The folder browser
proposes an ID, and the source layout proposes a destination
(`01_modelli/...`, `02_dataset/...`, or the last model folder and format). The
destination remains editable before the preview. The CLI always requires an
explicit `--target` for `copy`, `move`, and `hardlink`.

### Import behavior and safety

1. The source must be a directory and cannot be an Arca archive root
   (a folder containing `manifest.json`); use `adopt` for that.
2. Folders containing `.arca-part` or `.incomplete` files are refused. The same
   markers in the destination also block the import.
3. Each file's SHA-256, size, and modification time are captured. Files whose
   size changes during hashing are rejected.
4. If the complete file set is identical to another lock, the import is skipped
   unless `--force` is used.
5. An existing item with the same ID must have the same target. A lock for the
   same ID with a different target also blocks the operation.
6. Destination files with different content cause an error unless `--force` is
   used. With `--force`, the conflicting file is renamed to
   `<name>.bad-<timestamp>` before the import.
7. The lock is written only after every file has been placed and verified. The
   manifest is then updated with the actual size; a backup is written to
   `00_meta/backups`.
8. The index and cache are rebuilt after a manifest change.

If the source is inside another Arca archive, Arca warns that a `move` would
leave the old archive's locks pointing at missing files. The import also reads
that archive's manifest and lock: an explicit `--repo` wins, otherwise the
source repository is used, and the new lock inherits `commit` and `revision`.
The preview shows the inherited values before anything is written.

`--kind model`, `dataset`, and `git` require `--repo`. Imported `manual` items
are catalog entries; `plan` marks them as manual and `download` does not fetch
them.

### Examples

```powershell
# Already inside the volume: no copy
.\arcad.exe --config .\config\arca.toml import `
  --id mistral-7b `
  --source .\archivio\01_modelli\mistral

# External source: copy and verify
.\arcad.exe --config .\config\arca.toml import `
  --id mistral-7b `
  --source E:\downloads\mistral `
  --target 01_modelli/mistral `
  --mode copy

# Same disk: hardlink, no duplicate bytes
.\arcad.exe --config .\config\arca.toml import `
  --id mistral-7b `
  --source E:\downloads\mistral `
  --target 01_modelli/mistral `
  --mode hardlink

# Move an external folder and free the source
.\arcad.exe --config .\config\arca.toml import `
  --id mistral-7b `
  --source E:\downloads\mistral `
  --target 01_modelli/mistral `
  --mode move

# Preview only
.\arcad.exe --config .\config\arca.toml import `
  --id mistral-7b `
  --source E:\downloads\mistral `
  --target 01_modelli/mistral `
  --mode copy --dry-run
```

Do not import while a download is writing to the same destination.

---

## serve

```text
arcad.exe serve [--bind <ADDR>]
```

Starts the public HTTP server and the admin router. The command:

- builds the index and writes the cache;
- creates the state directory and acquires `state\server.lock`;
- starts index refresh every `server.refresh_secs` seconds (when non-zero);
- loads admin/LLM state from `state\control.json`;
- serves the public UI, API, files, and the admin API.

| Option | Default | Meaning |
|---|---|---|
| `--bind <ADDR>` | `server.bind` | Override the listen address, for example `0.0.0.0:8080`. |

Only one server may use a configuration at a time. A second process is stopped
by the server lock. The automatic "try the next port" behavior belongs to the
double-click launcher; an explicit `serve` command fails if its address is
already in use.

Running `arcad.exe` without a subcommand is the launcher form: it uses the
portable `config\arca.toml` path, initializes an empty instance if needed, and
starts the server.

Arca serves plain HTTP. Use a TLS-terminating reverse proxy for any deployment
beyond a trusted LAN.

```powershell
.\arcad.exe --config .\config\arca.toml serve

.\arcad.exe --config .\config\arca.toml serve --bind 0.0.0.0:8080
```

---

## index

```text
arcad.exe index [--output <PATH>]
```

Rebuilds the catalog from all configured volumes' `manifest.json` and
`00_meta/locks`. Items with locks outside the manifest are included. The index
does not modify the archive.

| Option | Default | Meaning |
|---|---|---|
| `--output <PATH>` | `server.cache` | Write the index JSON to another path. |

```powershell
.\arcad.exe --config .\config\arca.toml index

.\arcad.exe --config .\config\arca.toml index --output .\arca-index.json
```

---

## plan

```text
arcad.exe plan [SELECTION OPTIONS]
```

Shows the selected items, expected size, completion state, free space, reserve,
and manifest budget. `plan` does not write to the archive.

### Selection options

| Option | Default | Meaning |
|---|---|---|
| `--tier <TIER>` | `core` | Maximum cumulative tier: `core`, `extended`, `optional`, or `all`. |
| `--only <ID,...>` | none | Explicit ID list. Unknown IDs are an error. Skips the tier filter. |
| `--kind <KIND,...>` | none | Filter by `model`, `dataset`, `git`, or `manual`; comma-separated values allowed. |
| `--category <CAT,...>` | none | Filter by manifest category; comma-separated values allowed. |
| `--include-optional` | off | With `--tier extended`, also include `optional` items. |
| `--volume <ID>` | first volume | Volume whose manifest is planned. |

Tiers are cumulative:

| Tier | Includes |
|---|---|
| `core` | core |
| `extended` | core and extended |
| `optional` | core, extended, and optional |
| `all` | all items |

`--only` bypasses only the tier filter. `--kind` and `--category` still apply.

Status values:

| Status | Meaning |
|---|---|
| `OK` | A lock exists and its files are present with the expected sizes. |
| `PLANNED` | The item is missing, incomplete, or a git item waiting to be cloned. |
| `MANUAL` | A manual item; it must be populated by import. |

Expected size comes from the lock when one exists, otherwise from the item's
declared `size_gb`. A plan that exceeds the manifest budget or the available
space (including reserve) prints a warning; it does not fail.

```powershell
.\arcad.exe --config .\config\arca.toml plan

.\arcad.exe --config .\config\arca.toml plan --tier extended

.\arcad.exe --config .\config\arca.toml plan `
  --only qwen-model,embedding-model

.\arcad.exe --config .\config\arca.toml plan `
  --tier all --kind model --category llm
```

---

## download

```text
arcad.exe download [SELECTION OPTIONS] [DOWNLOAD OPTIONS]
```

Selects items with the same rules as `plan` and downloads Hugging Face items or
Ollama bundles, clones git items, or skips manual items.

### Download options

| Option | Default | Meaning |
|---|---|---|
| `--dry-run` | off | Print the plan instead of downloading. |
| `-y, --yes` | off | Do not ask for confirmation. |
| `--jobs <N>` | `engine.download_jobs` | Parallel file downloads per item, clamped to 1-32. |
| `--reserve-gb <N>` | `engine.reserve_gb` | Free space to leave on the volume. |
| `--force` | off | Ignore locks and free-space checks; replace mismatched files. |
| `--update` | off | Resolve a new upstream revision instead of reusing the lock. |
| `--volume <ID>` | first volume | Target volume. |

Selection options (`--tier`, `--only`, `--kind`, `--category`,
`--include-optional`) are the same as for `plan`.

### Native Hugging Face downloads

For each item, Arca:

1. resolves the requested revision to an immutable commit;
2. reads the repository tree and applies the item's `allow` / `ignore` /
   `select` rules, or the manifest defaults;
3. downloads files with HTTP Range and resumes from `<file>.arca-part`;
4. validates `Content-Range`, retries transient errors, and computes SHA-256
   while writing;
5. renames a file into place only after its hash matches;
6. writes `checksums`, `selections`, and provenance, then the lock as the final
   step.

A lock records a completed download. On a second run, items with a lock and
intact files are skipped. `--update` resolves the configured revision again;
`--force` ignores existing locks and space checks.

Before downloading, Arca verifies that the volume is writable and that the
selected items fit in free space after subtracting the reserve. The manifest
budget is reported by `plan` and enforced when editing the manifest, not by
`download`; run `plan` first when budget matters. Gated Hugging Face
repositories require a token from **Settings > Hugging Face**,
`engine.hf_token`, or an environment token. The CLI reads
`state/control.json`, so console and CLI use the same endpoint, token, jobs and
reserve settings.

Git items are cloned with the `git` executable from `PATH`. If Git is not
installed, only git items fail. Manual items are skipped.

### Ollama bundles

An item with `repo = "ollama://library/qwen3"` and `revision = "8b"` downloads
the complete OCI bundle: weights, template, parameters, system prompt, licence,
config and the exact manifest bytes. The lock records `repo_type = "ollama"`,
the selected manifest digest as `commit`, and the bundle facts under
`repo_meta.bundle`. `variant = "linux/arm64"` (or `os/arch`, a variant suffix, or
a full digest) selects a manifest list entry; otherwise Arca prefers
`linux/amd64`, then `linux/arm64`, then the first entry. Every layer digest and
size is verified before the lock is written. Registry hosts follow
`[registry]`; see [CONFIGURATION.md](CONFIGURATION.md#ollama-and-oci-registries)
for the allowlist and token rules. Use the admin **Add & download** review to
inspect a link before adding the item.

```powershell
# Confirm the selection first
.\arcad.exe --config .\config\arca.toml download --tier core --dry-run

# Download the core tier with four parallel files
.\arcad.exe --config .\config\arca.toml download --tier core --jobs 4

# One item, no prompt
.\arcad.exe --config .\config\arca.toml download `
  --only my-model --yes

# Refresh to a new upstream revision
.\arcad.exe --config .\config\arca.toml download `
  --only my-model --update
```

---

## verify

```text
arcad.exe verify [--id <ID,...>] [--volume <ID>] [--hash] [--trust-public-key <PATH>]
```

Checks items against their locks. By default it verifies that every locked file
exists and has the expected size. With `--hash`, it also recomputes SHA-256 and
prints an additional trust status line for each item.

| Option | Default | Meaning |
|---|---|---|
| `--id <ID,...>` | all | Verify only these IDs. The option can be repeated; commas are accepted. |
| `--volume <ID>` | first volume | Volume to verify. |
| `--hash` | off | Recompute SHA-256. This rereads every byte and is slow on large items. |
| `--trust-public-key <PATH>` | none | Public key (SPKI DER) used for the additive trust status in `--hash` output. |

Behavior:

- Locks that exist without a manifest entry are verified too.
- Manual items without locks are skipped.
- Git items are checked for a `.git` directory; their files are not hashed.
- The summary reports files, bytes, and errors. Any error gives a non-zero exit
  status. The additive trust status line does not change integrity errors or
  the exit status.
- With `--hash`, the trust line reports `unsigned`, `signed`, `verified`,
  `mismatch`, or `invalid`. `signed` means the sidecar payload matches the lock
  and files but no public key was supplied to verify the signature;
  `verified` requires `--trust-public-key`. The line also shows the publisher
  key id when known and a live `checked ...` timestamp that is not persisted.

Run `--hash` with downloads stopped. Size-only verification is fast and catches
truncated or missing files; hashing detects silent corruption.

```powershell
.\arcad.exe --config .\config\arca.toml verify

.\arcad.exe --config .\config\arca.toml verify --id my-model

.\arcad.exe --config .\config\arca.toml verify `
  --id my-model --volume archivio --hash

.\arcad.exe --config .\config\arca.toml verify --id my-model --hash `
  --trust-public-key .\keys\publisher.spki
```

---

## trust

```text
arcad.exe trust key generate --output <PRIVATE_KEY> [--public-output <SPKI>] [--force]
arcad.exe trust key export-public --key <PRIVATE_KEY> --output <SPKI>
arcad.exe trust key list [--keys-file <PATH>]
arcad.exe trust key add --public-key <SPKI> --scopes <SCOPES> [--name <LABEL>] [--not-after <RFC3339>] [--keys-file <PATH>]
arcad.exe trust key revoke <KEY_ID> --reason <REASON> [--effective <RFC3339>] [--keys-file <PATH>]
arcad.exe trust key retire <KEY_ID> [--effective <RFC3339>] [--keys-file <PATH>]
arcad.exe trust sign <ID> --key <PRIVATE_KEY> [--volume <ID>] [--name <LABEL>] [--signed-at <RFC3339>]
arcad.exe trust verify <ID> [--public-key <SPKI>] [--volume <ID>]
arcad.exe trust inspect <ID> [--volume <ID>]
arcad.exe trust arcalink create <ID> --key <PRIVATE_KEY> --output <FILE> [--volume <ID>] [--name <LABEL>] [--signed-at <RFC3339>]
arcad.exe trust arcalink verify <FILE> --public-key <SPKI> [--id <ID>] [--volume <ID>]
arcad.exe trust arcalink inspect <FILE>
arcad.exe trust quarantine list
arcad.exe trust recover <ID> [--restore]
```

Publisher keys are RSA-4096 keys; signatures use RSA-PSS/SHA-256. The key id is
`rsa4096:<hex SHA-256 of the SPKI DER public key>`. Private keys are PKCS#8 PEM
files written with mode `0600` on Unix by `key generate`. Never place a private
key in an archive, config backup, log or repository. `trust key generate` /
`export-public` and `trust arcalink inspect/verify` without `--id` do not need a
configuration file; `trust key list/add/revoke/retire` use the configured keys
file or an explicit `--keys-file`.

`trust key list/add/revoke/retire` manage `config/trust-keys.toml` (or the
`--keys-file` path). Writes are atomic and public-only: the file is validated
before and after mutation, existing records are preserved, malformed or
private-key-containing content is rejected without rewriting the file, and no
private key is ever written. `--keys-file` also lets an operator inspect or
repair a keys file when the main configuration cannot load because the policy
file is corrupt. Lifecycle changes are appended to `state/trust-audit.jsonl`
(`key_add`, `key_revoke`, `key_retire`); signing and re-signing append `sign` /
`resign`. With a valid configuration the audit goes to the configured state
directory; with only `--keys-file` it uses `<config-dir>/state`.

Keys are listed with lifecycle state `active`, `scheduled_retirement`, `retired`,
`scheduled_revocation`, or `revoked`. Multiple active keys are all accepted;
`Overlap: yes` marks keys that currently overlap so items can be re-signed
before the old key retires. A key with `not_after <= now` or an active
revocation fails closed with structured reasons `retired_key` / `revoked_key`;
future `not_after` / revocation timestamps keep the key usable until effective.

`trust sign` loads the configuration and volume, verifies every item file and
the content root against the lock, and writes the sidecar atomically to
`00_meta/trust/items/<id>.json` on a writable volume. It never modifies the
lock, manifest or item files, and read-only volumes refuse the write. The
signed payload binds item id, repo, commit, requested revision, total bytes,
content root, timestamp and file list/hashes; the target path is excluded so
moving or restoring an item does not invalidate the signature. The optional
publisher `--name` is informational and is not signed.

| Subcommand | Behavior |
|---|---|
| `key generate` | Create an RSA-4096 key pair. Prints the key id and private/public paths. Public output defaults to `<output>.spki`. |
| `key export-public` | Derive and write the SPKI DER public key from a private key. |
| `key list` | List trusted keys and revocation-only records with lifecycle state, overlap flag, scopes, retirement time and revocation metadata. Never prints private material. |
| `key add` | Validate an SPKI DER public key (RSA-4096), derive its key id, and add a public-only `[[keys]]` record atomically. `--scopes` accepts `seeding`, `runner`, `import`. |
| `key revoke <KEY_ID>` | Add a `[[revoked]]` record with required `--reason` and optional `--effective` RFC3339 time (default now). |
| `key retire <KEY_ID>` | Set the key's `not_after` retirement timestamp (default now); the key must already be in the keys file. |
| `sign` | Verify a complete item and write its signed lock sidecar. Re-running it with a new key re-signs the sidecar atomically (audited as `resign`); the lock and item files are never changed. |
| `verify` | Print sidecar, policy and unified per-item trust status lines for an item; verifies files/content root. A signed sidecar requires `--public-key` to reach `verified` on the sidecar line, while policy evaluation uses the configured keys file/mode. Policy denials such as `revoked_key`, `retired_key`, `quarantined` or strict-mode `unknown_key` fail closed with a structured reason even if the supplied key matches. |
| `inspect` (alias `status`) | Show sidecar metadata, format validation, key lifecycle state and the unified per-item trust status without printing any private material. This is a metadata/policy check without re-hashing the item files; use `verify` or admin re-verify for full disk content-root verification. |
| `arcalink create` (alias `produce`) | Build and atomically write a signed `.arcalink` JSON descriptor for a complete verified item. |
| `arcalink verify` | Verify a local `.arcalink` signature and structure; with `--id`, also match the local item files/content root. |
| `arcalink inspect` | Show local `.arcalink` metadata and structural validation. |
| `quarantine list` | List persisted trust quarantine/blocked items from `state/trust-state.json`. |
| `recover <ID>` | Explicitly clear a quarantine block (audited); `--restore` also moves the `<target>.trust-bad-*` directory back when recorded. |

An `.arcalink` descriptor is portable provenance metadata. It never grants
redistribution permission, never contains content bytes, and is ingested only
as a local file/CLI/JSON object; Arca does not fetch descriptors over the
network. Unknown fields in a descriptor are ignored; malformed fields,
mismatched content root/file lists, wrong keys and bad signatures fail closed.
Sidecar payloads contain no target path, private key material or machine-local
paths.

Trust policy is configured in `[trust]` and the versioned `trust-keys.toml`
file (see [CONFIGURATION.md](CONFIGURATION.md#trust)). With the default
`mode = "local_only"`, legacy unsigned local/static flows and serving remain
compatible. `lan_trusted` and `strict` require a trusted signature at seeding
start, completed swarm download publication, import/update, runner install and
public serving; unsigned/untrusted items are hidden on public routes in those
modes while admin endpoints still see them. Quarantined/revoked items are
blocked in every mode and public routes return `404`. Failed verification is
recorded in `state/trust-audit.jsonl` and `state/trust-state.json`; recovery is
only explicit (`trust recover` or admin `POST /api/admin/trust/recover`).
`require_for_sharing` and `require_for_runner` default to `false` so a
configuration without `[trust]` keeps working; setting either to `true` requires
the corresponding signature even in `local_only`.

Per-item trust status (`trust verify`/`inspect`, `verify --hash`, admin
`GET /api/admin/trust` and `/api/items/{id}`) reports the unified states
`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered` and
`quarantined`, plus publisher key id and content root when known. `checked_at`
is computed live for that evaluation and is not persisted; the persisted
timestamps are the signed sidecar `signed_at` and the quarantine `blocked_at`.
Hash integrity alone is never reported as `verified`. Admin controls
`POST /api/admin/trust/verify` (full disk content-root check) and
`POST /api/admin/trust/sign` (verifies files/content root and writes only the
sidecar, never lock/manifest) mirror the CLI and append audit events; they
never return private keys or tokens. `arcad info` prints the trust mode, key
count, blocked count and keys-file path. The staged gate decision and accepted
risks are recorded in
[`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md).

```powershell
.\arcad.exe trust key generate --output .\keys\publisher.pkey
.\arcad.exe trust sign demo --key .\keys\publisher.pkey --name "Lab publisher"
.\arcad.exe --config .\config\arca.toml trust verify demo --public-key .\keys\publisher.pkey.spki
.\arcad.exe --config .\config\arca.toml trust inspect demo
.\arcad.exe --config .\config\arca.toml trust arcalink create demo `
  --key .\keys\publisher.pkey --output .\demo.arcalink
.\arcad.exe trust arcalink verify .\demo.arcalink `
  --public-key .\keys\publisher.pkey.spki --id demo `
  --config .\config\arca.toml
```

### Key lifecycle, rotation and recovery runbook

The trust boundary is RSA-4096 key material and file permissions; there is no
OS keyring, HSM or passphrase vault, and an `.arcalink` or signed sidecar
contains only public provenance. This is not an external security audit.

- **Rotation with overlap.** Generate the new key (`trust key generate`), add
  its public key with `trust key add --public-key new.spki --scopes ...`, then
  re-sign each item with `trust sign <id> --key new.pkey` while the old key is
  still active. Both keys verify during the overlap window. Once every item is
  re-signed and verified, retire the old key with
  `trust key retire <old-key-id> --effective <RFC3339>`. Old-key signatures
  fail closed with `retired_key` once effective.
- **Re-sign flow.** If an item is blocked/quarantined, inspect it with
  `trust quarantine list`, restore the directory explicitly with
  `trust recover <id> --restore`, re-sign with the new private key, then run
  `trust verify <id> --public-key new.spki`. `trust sign` overwrites only the
  sidecar and is audited as `resign`; it never rewrites the lock or manifest.
- **Lost key.** Private keys cannot be recovered. Generate a new key, add it
  to the keys file, re-sign items that must remain trusted, and retire or
  revoke the lost key id explicitly. Items signed by the old key remain
  verifiable only while the old key is still trusted; there is no key-recovery
  backdoor.
- **Compromised key.** Revoke immediately with
  `trust key revoke <key-id> --reason compromised [--effective <RFC3339>]`
  (a past/absent `--effective` fails closed now; a future time schedules it).
  Revoked signatures fail new verification with `revoked_key`, are surfaced in
  `trust verify`/`trust inspect` and admin trust status, and are blocked or
  quarantined at enforcement boundaries. Add a replacement key, re-sign,
  restore only explicitly recovered items, and record the incident.
- **Quarantine recovery.** `trust quarantine list` shows blocked items,
  destinations and audit reasons; `trust recover <id> --restore` clears the
  block and moves the `<target>.trust-bad-*` directory back when recorded (or
  use admin `POST /api/admin/trust/recover`). Recovery is explicit and audited;
  Arca never silently re-baselines or deletes the source.
- **Backups.** Back up private keys separately with mode `0600` (Unix) or
  equivalent OS ACLs on Windows (see CONFIGURATION.md). Never put private keys
  in archive files, `.arcalink`, config backups, logs, metrics or git.
  `state/trust-state.json` and `state/trust-audit.jsonl` can be backed up with
  the configuration; losing them loses trust decisions, not archive content.

```powershell
# Overlap: add new public key, re-sign, then retire old key
.\arcad.exe --config .\config\arca.toml trust key add `
  --public-key .\keys\publisher-2027.spki --scopes seeding,runner,import `
  --name "Publisher 2027" --not-after 2028-01-01T00:00:00Z
.\arcad.exe --config .\config\arca.toml trust sign demo --key .\keys\publisher-2027.pkey
.\arcad.exe --config .\config\arca.toml trust verify demo --public-key .\keys\publisher-2027.spki
.\arcad.exe --config .\config\arca.toml trust key retire `
  rsa4096:<old-key-sha256> --effective 2027-01-01T00:00:00Z
# Compromise: revoke now (default effective), list state, recover explicitly
.\arcad.exe --config .\config\arca.toml trust key revoke `
  rsa4096:<compromised-key-sha256> --reason compromised
.\arcad.exe --config .\config\arca.toml trust key list
.\arcad.exe --config .\config\arca.toml trust quarantine list
.\arcad.exe --config .\config\arca.toml trust recover demo --restore
```

### Runner trust behavior

`arcad runner pull` loads the configuration file when one exists at the global
`--config` path and applies its `[trust]` policy to the item's signed lock
sidecar before writing the Ollama store. With no configuration the legacy
`local_only` behavior is used. `lan_trusted`/`strict` refuse unsigned or
invalid items before blob installation; the JSON/text report records the trust
state, reason and publisher key id. Quarantined items blocked in the configured
state directory are refused too. Verification is local and offline: the runner
does not fetch `.arcalink` descriptors over the network.

---

## info

```text
arcad.exe info
```

Prints the Arca version, configuration path, bind address, whether the runner
and admin tokens are active, the state directory, each volume's path and
status, index totals, and additive trust summary lines (mode, trusted key
count, persisted trust-block count and keys-file path). It does not write to the
archive.

```powershell
.\arcad.exe --config .\config\arca.toml info
```

---

## share

```text
arcad.exe share on
arcad.exe share off
arcad.exe share enable <ID> [--mode auto|seed|download] [--accept-license-risk]
arcad.exe share disable <ID>
arcad.exe share status
arcad.exe share start [--id <ID,...>]
arcad.exe share stop
arcad.exe share backfill [--id <ID,...>]
arcad.exe share reprobe [--id <ID,...>]
arcad.exe share cleanup [--id <ID,...>]
arcad.exe share download <INFO_HASH|MAGNET> --id <ID> --target <PATH>
```

Sharing is opt-in, per item and disabled by default. Two permissions are
required: the persisted global switch (`share on`) and a per-item opt-in
(`share enable`). `enable` only records the choice in `state/sharing.json`; it
does not start a listener, discovery or any network traffic. A foreground
`start` owns the sessions until `Ctrl+C` or `share stop`. The public server
remains read-only and sharing never starts with it. Configuration and protocol
details are in [SHARING.md](SHARING.md).

| Command | Meaning |
|---|---|
| `on` | Persist the global sharing switch on for the next process or foreground session. This is a permission only: it starts nothing. |
| `off` | Persist the global switch off, then ask a foreground `share start` to stop. Opt-ins and partial data stay. |
| `enable` | Persist an opt-in. `--mode auto` (default) seeds when a complete lock exists and downloads otherwise; `seed` and `download` force one direction. |
| `disable` | Remove the opt-in and stop that item's runtime session. |
| `status` | Show persisted opt-ins and counts-only runtime state. |
| `start` | Run opted-in sessions in the foreground; `--id` restricts the set. |
| `stop` | Ask a foreground `start` to stop within a second. |
| `backfill` | Derive and persist v1 piece metainfo for complete locks. |
| `reprobe` | Ask a foreground `start` to re-probe reachability. |
| `cleanup` | Ask a foreground `start` to delete active reachability mappings. |
| `download` | Fetch metadata for a v1 info hash or magnet, verify it and download; this explicit command is the opt-in. |

`--id` on `start`, `backfill`, `reprobe` and `cleanup` accepts a comma-separated
list or repeated flags. `share start` exits non-zero when no session starts or
when the global switch is off; `share backfill` exits non-zero when an item
reports an error. A schema 1 state file upgrades fail-closed, so run `share on`
once after upgrading before starting sessions. While `arcad serve` is running,
change the switch in the Sharing tab or with `POST /api/admin/sharing/master`;
the CLI and the server keep separate in-memory state.

### Licence and redistribution gate

`enable` and the admin route evaluate the manifest fields `license`, `gated` and
`redistributable`. `redistributable = false` is a hard block with no override.
Gated, conditional, unknown or undeclared items require a per-item
acknowledgement on a LAN:

```powershell
.\arcad.exe share enable demo --mode seed --accept-license-risk
```

Wide mode blocks those items. The acknowledgement is bound to a fingerprint of
the policy facts, so a licence or redistribution change invalidates it and the
next start refuses to seed. Download-only opt-in is never refused; `auto` is
treated as seeding only when a lock and all files are already present. Pickle
formats add an advisory warning but do not change the decision. The full
contract, including `409 license_ack_required` and `409 sharing_blocked`, is in
[SHARING.md](SHARING.md#license-and-redistribution-policy).

```powershell
.\arcad.exe --config .\config\arca.toml share on
.\arcad.exe --config .\config\arca.toml share enable demo --mode auto
.\arcad.exe --config .\config\arca.toml share start

# Another terminal asks the foreground session to stop.
.\arcad.exe --config .\config\arca.toml share stop
```

---

## Common workflows

### New archive, then download

```powershell
.\arcad.exe init --config .\config\arca.toml --name "Arca"

# Add items through the admin Manifest tab, or preview and run a tier in Plan & operations.

.\arcad.exe --config .\config\arca.toml plan --tier core
.\arcad.exe --config .\config\arca.toml download --tier core --jobs 8
.\arcad.exe --config .\config\arca.toml verify
.\arcad.exe --config .\config\arca.toml serve
```

### Import existing downloads

```powershell
.\arcad.exe --config .\config\arca.toml import `
  --id local-model `
  --source E:\downloads\local-model `
  --target 01_modelli/local-model `
  --mode copy --dry-run

.\arcad.exe --config .\config\arca.toml import `
  --id local-model `
  --source E:\downloads\local-model `
  --target 01_modelli/local-model `
  --mode copy --yes
```

### Adopt a legacy archive read-only

```powershell
.\arcad.exe adopt `
  --config .\config\arca.toml `
  --id legacy `
  --root E:\archive

.\arcad.exe --config .\config\arca.toml index
.\arcad.exe --config .\config\arca.toml serve
```

The adopted volume is served immediately after restart. Enable writes only
after confirming that no other tool is modifying it.

### After moving a volume

Stop the server and every download, move the entire volume root, update
`root` in `arca.toml`, then verify:

```powershell
.\arcad.exe --config .\config\arca.toml info
.\arcad.exe --config .\config\arca.toml verify
```

Locks store paths relative to the volume root, so moving the whole root is
safe. Do not move individual item folders without updating their locks.

## Exit status

| Status | Meaning |
|---|---|
| `0` | Success, including a plan that only warns. |
| `1` | Runtime error, failed downloads, or verification errors. |
| `2` | Invalid command-line usage. |

## See also

- [API reference](API.md)
- [Configuration reference](CONFIGURATION.md)
- [Roadmap](../PLAN.md)
- [Changelog](../CHANGELOG.md)

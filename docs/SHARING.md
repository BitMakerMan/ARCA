# Sharing operations

> [!WARNING]
> **Experimental: off by default.** P2P sharing is still experimental and not
> release-supported for untrusted peers. The trust layer and the explicit
> `lan_trusted` trusted static/private LAN pilot are implemented, but `strict`
> and wide/untrusted-peer support remain closed pending the named gates in
> [`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md).
> Keep the global switch and item opt-ins off unless you are deliberately
> running a trusted pilot. The local catalog and `/files/` serving work without
> it.

Sharing is **opt-in and disabled by default**. The runtime does not start at
startup, does not bind a port and does not make any network access until an
operator turns on the global switch, opts an item in and starts a session.

## Configuration

Add an additive `[sharing]` block to `arca.toml`:

```toml
[sharing]
enabled = true                 # required for live DNS/DHT discovery
mode = "lan"
protocol = "tcp+utp"           # tcp, utp or tcp+utp
encryption = "prefer"          # disable, prefer or require
listen = "0.0.0.0:6881"        # empty disables the inbound listener
peers = ["192.0.2.10:6881"]    # optional static peers (manual/bootstrap)
max_sessions = 4
max_connections = 64
upload_slots = 8
global_max_connections = 128       # process-wide cap across all sharing sessions
global_connection_rate_per_sec = 64 # new sharing connection attempts/accepts per second
# download_rate_bytes = 1048576
# upload_rate_bytes = 1048576

[sharing.discovery.dns_seed]
enabled = false                # set a host if you enable the DNS seed

[sharing.discovery.dht]
enabled = false
# announce_interval_secs = 900   # 60..86400; min interval between DHT announces

[sharing.discovery.pex]
enabled = false
```

`require` fails closed: Arca never downgrades to plaintext. MSE/PE is
obfuscation, **not** authentication or anonymity.

`[sharing] enabled` is the configuration flag for live DNS/DHT/PEX discovery. It
is separate from the persisted global switch in `state/sharing.json`: both must
allow an action before discovery or a session can run.

The admin console edits this block from **Settings > Sharing** (structured
common fields) and **Settings > Advanced** (the raw `[sharing]` TOML, including
discovery and reachability). The structured form changes only the common keys
and keeps the sub-tables; the raw editor loads only the `[sharing]` table and
its sub-tables. Both validate the complete configuration with the normal startup
loader, write a timestamped backup, and replace the file after validation.
Comments and every other section stay untouched; a hash guard refuses a save
when the file changed on disk. Restart `arcad` to apply the new values. The
**Sharing** tab remains the operational view for live sessions and per-item
opt-ins.

Wide-network reachability (UPnP-IGD, NAT-PMP, PCP) is a separate opt-in under
`[sharing.reachability]`; see [nat-traversal.md](nat-traversal.md).


## Trust policy and the launch gate

Sharing is still experimental and gated. The additive `[trust]` configuration
and `config/trust-keys.toml` policy (see
[CONFIGURATION.md](CONFIGURATION.md#trust)) now enforce publisher trust at the
sharing boundaries:

- **`local_only` (default).** Legacy local and explicit static/private LAN pilot
  flows continue to work with unsigned items. `sharing.mode = "wide"` and public
  DNS-seed/DHT discovery are rejected when sharing is enabled; configure static
  `peers` only or opt into an explicit trust mode. `require_for_sharing` and
  `require_for_runner` default to `false` for compatibility; setting either to
  `true` requires a trusted signature for that boundary even in `local_only`.
- **`lan_trusted` / `strict`.** Trusted signatures are required before seeding
  start, completed swarm download publication, import/update, runner install and
  public serving. Unsigned or untrusted items are removed from the public
  catalog and return `404` on public routes; admin endpoints still see them.
- **Quarantined / revoked items are blocked in every mode.** Failed verification
  is moved on the same volume to `<target>.trust-bad-<stamp>` with an audit
  event in `state/trust-audit.jsonl`, and the block persists in
  `state/trust-state.json` across restarts. On read-only/full volumes or when
  the rename fails, the item is still audited and blocked while files stay in
  place; Arca never deletes the source or silently re-baselines a lock or
  manifest. Recovery is explicit only (`arcad trust recover <id> [--restore]`
  or admin `POST /api/admin/trust/recover`).
- **Launch gate.** The default state stays closed: `sharing.enabled = false`,
  `trust.mode = "local_only"`, the global switch in `state/sharing.json` off, and
  no listener, discovery query or sharing network access at startup.
  Configuration validation rejects `sharing.mode = "wide"` unless
  `trust.mode = "strict"` and rejects public DNS-seed/DHT discovery while
  `local_only`; explicit static/private `sharing.peers` remain the pilot path.
  The runtime start paths (`share start` and metadata downloads) repeat the
  guard, and live discovery endpoints are skipped while the gate is closed.
  Opening discovery or wider modes requires explicit config/state opt-in
  (`sharing.enabled`, an explicit `lan_trusted`/`strict` trust mode and the
  persisted master switch); nothing auto-starts. The staged D39 gate decision
  is recorded in
  [`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md):
  `lan_trusted` opens for the explicit trusted static/private LAN pilot after
  S004 trust/tamper and S005 dependency/exposure evidence; `strict`/wide
  public/untrusted-peer release support remains **closed** pending the named
  external/operational gates there (no production seed/operator service, no
  external audit, Windows CI unobserved, git hardening outside this program,
  and time-boxed dependency exceptions). The explicit `wide` + `strict`
  configuration path stays gated and tested for controlled pilots but is not
  advertised as release-supported. Defaults never change: sharing stays off
  and experimental. This configuration enforcement is not a claim that those
  final gates have passed.

### DHT announce and seed operator readiness

The live provider now uses a session-aware announce input and can announce to
the DHT only when every gate allows it:

- the session is a **seed** session (download-only sessions, metadata lookups
  and startup never announce);
- the item has an allowed, **verified** trust decision (unsigned, untrusted,
  unverified, quarantined, revoked and trust-denied items never announce);
- the configuration is explicit **`sharing.mode = "wide"`** with
  **`trust.mode = "strict"`** (`mode = "lan"` never announces to the public DHT,
  and the launch gate still rejects wide without strict);
- the **effective listener port** comes from the actual bound listener, and an
  empty listener, `None` listener or port `0` never announces.

Announce frequency is bounded by additive
`sharing.discovery.dht.announce_interval_secs` (default `900`, clamped
`60..=86400`; set on a seed session). The cooldown is consumed before the
network result, so failures and denials do not hot-loop on the 60 s discovery
refresh. Announce decisions are counted in `announce_allowed`/`announce_refused`
and logged only with static outcome/reason labels; no peer addresses, item ids,
swarm keys, hashes or secrets are logged.

The seed side is a contract, not an implementation in this tree. A production
seed server, crawler, liveness automation and hosting runbook remain a separate
future spec (`specs/peer-discovery` D20), and no seed-server or crawler code is
added here. Operators who run a seed must provide authoritative DNS with
`A`/`AAAA`/TXT `v1`, low-TTL refresh rotation, liveness removal, a clear
global-vs-private scope, and no swarm-key/credential/token/extra leakage. The
private LAN/closed-community seed is the pilot path; wide mode is an explicit
opt-in with the exposure contract below. A seed is only a bootstrap hint:
failures fall back to static `sharing.peers`, then `dht.bootstrap`, then an
empty peer set, and PEX runs only after the first extension-capable connection.
See [DISCOVERY.md](DISCOVERY.md#seed-operator-readiness-contract) for the full
operator readiness contract and client configuration examples.

Policy outcomes use structured reasons (`unsigned`, `unknown_key`,
`revoked_key`, `retired_key`, `signature_mismatch`, `content_mismatch`,
`malformed_descriptor`, `quarantined`, `freshness_stale`, `revision_mismatch`,
`scope_mismatch`, `trusted`). Hash integrity alone is never reported as
verified.

### Key rotation, revocation and recovery

Trusted keys live in `config/trust-keys.toml` (`schema = 1`); multiple active
keys overlap during rotation. Add the new public key with
`arcad trust key add --public-key new.spki --scopes seeding,runner,import`,
re-sign items with `arcad trust sign <id> --key new.pkey` while both keys are
active, verify both during the overlap window, then schedule retirement with
`arcad trust key retire <old-key-id> --effective <RFC3339>` (or the optional
`not_after` field on the key record). Retired signatures fail closed with
`retired_key`; revoked signatures fail closed with `revoked_key`.

`arcad trust key revoke <key-id> --reason compromised [--effective <RFC3339>]`
adds a revocation record. Revoked/retired signatures fail new verification in
every mode, are surfaced in `trust verify`, `trust inspect` and admin trust
status with structured reasons, and are blocked/quarantined at sharing
boundaries. The runbook in [CLI.md](CLI.md#trust) covers rotation overlap,
re-sign, lost key, compromised key and quarantine restore; the same key
lifecycle state and mutations are available through admin
`GET /api/admin/trust` and `POST /api/admin/trust/keys/{add,revoke,retire}`.
Lifecycle, sign/re-sign and recovery actions are appended to
`state/trust-audit.jsonl`. Private keys are never written to the keys file,
archive, `.arcalink`, logs, metrics or config backups; backups are the
operator's responsibility with restrictive permissions. The boundary is
RSA-4096 key material and its file permissions (mode `0600` on Unix when
generated by Arca, explicit OS ACL on Windows), not an external audit.

### Trust status and admin controls

Operators can inspect per-item trust without reading logs or sidecars:

- `arcad trust verify`/`trust inspect` (alias `status`), `arcad verify --hash`
  (with a trust line), `arcad info` (trust summary), public
  `GET /api/items/{id}`, admin `GET /api/admin/trust`, and the admin console
  (Overview trust summary, Sharing tab trust panels, and the item detail Trust
  status panel) report the unified states `unsigned`, `unverified`, `verified`,
  `revoked`, `retired`, `tampered`, and `quarantined`, with publisher key id,
  content root and reason when known. `verified` requires a trusted publisher
  signature; hash integrity alone is never labelled verified. The admin trust
  view lists all indexed and blocked items, including items hidden from public
  routes in stricter modes.
- `checked_at`/`checked_at_source: "live"` is computed per response and is not
  persisted. `signed_at` (sidecar payload) and `blocked_at` (quarantine state)
  are the persisted timestamps. The public item endpoint and admin list evaluate
  policy without re-hashing every file on each request; `trust verify`,
  `verify --hash`, admin re-verify and enforcement boundaries perform full
  on-disk content-root verification.
- Admin commands mirror the CLI and are audited in
  `state/trust-audit.jsonl`: key list/lifecycle/revocation/retirement
  (`GET /api/admin/trust`, `POST /api/admin/trust/keys/{add,revoke,retire}`),
  full re-verify (`POST /api/admin/trust/verify`), sign/re-sign
  (`POST /api/admin/trust/sign`, which verifies files/content root and writes
  only the sidecar, never the lock or manifest), and explicit quarantine
  inspect/recovery (`POST /api/admin/trust/recover`, optionally restoring a
  quarantined directory). Key revoke/retire and recovery require confirmation
  in the web console. Responses never include private keys or tokens; the
  private key path used by admin sign is server-local and never returned.
- The web UI additions are additive: trust badges/warnings on item detail and
  trust summary/controls in the admin console. They do not change the Sharing
  experimental/off posture or enable any sharing mode by default.
- **What is signed:** the lock sidecar payload (item id, repo, commit, requested
  revision, total bytes, content root, file list/hashes and `signed_at`) and the
  `.arcalink` envelope. Target path, publisher display name, manifests,
  `arca.toml`, hashes alone, archive bytes and release binaries are not signed
  by publisher keys. Signatures prove provenance, not safety or legal
  redistribution permission; no external audit is claimed.

## Global switch

The persisted master switch lives in `state/sharing.json` and is **off by
default**. It is a permission, not an auto-start: turning it on does not start a
session, opt an item in or bind a socket. With it off, Arca refuses to start or
resume sessions, fetch magnet/info-hash metadata, start discovery or probe
reachability.

```console
arcad share on        # allow P2P actions; nothing starts yet
arcad share off       # persist off, then ask a foreground start to stop
```

The CLI and the HTTP server are separate processes. While `arcad serve` is
running, use the admin **Sharing** tab or `POST /api/admin/sharing/master`: that
path changes the server's in-memory state immediately, stops its live sessions
with a bounded wait and preserves item opt-ins, pause state and resumable partial
data. A session that is starting concurrently is stopped and reported as an
error rather than left running. The header shows a **P2P** chip only while the
switch is on.

### Upgrade from schema 1

`state/sharing.json` is now schema 2. A schema 1 file keeps its item opt-ins but
upgrades **fail-closed** with the master switch off. This is deliberate: the old
sticky `enabled` flag was not a trustworthy global permission. After an upgrade,
turn sharing on explicitly with `arcad share on` or the admin switch before
starting sessions.

## Per-item opt-in

Opt-in lives in the same `state/sharing.json` (schema 2, written atomically) and
never in the manifest:

```console
arcad share on
arcad share enable demo --mode auto      # auto = seed if files exist, else download
arcad share enable demo --mode seed
arcad share enable demo --mode download
arcad share disable demo
arcad share status
```

The same controls are additive admin routes:

```text
GET  /api/admin/sharing/status
GET  /api/admin/sharing/metrics
POST /api/admin/sharing/master      {"enabled":true|false}
GET  /api/admin/sharing/settings
PUT  /api/admin/sharing/settings   {"toml":"[sharing]...","base_sha256":"..."}
PUT  /api/admin/settings/sharing   {"settings":{"mode":"lan",...},"base_sha256":"..."}
GET  /api/admin/settings            access, HF, sharing, advanced and engine views
POST /api/admin/sharing/enable      {"id":"demo","mode":"auto","accept_license_risk":false}
POST /api/admin/sharing/disable     {"id":"demo"}
POST /api/admin/sharing/start       {"id":"demo"} or {}
POST /api/admin/sharing/stop        {"id":"demo"} or {}
POST /api/admin/sharing/pause       {"id":"demo"} or {}
POST /api/admin/sharing/cancel      {"id":"demo"} or {}
POST /api/admin/sharing/resume      {"id":"demo"} or {}
POST /api/admin/sharing/backfill    {"ids":["demo"]} or {}
POST /api/admin/sharing/download    {"magnet":"...","id":"demo","target":"01_modelli/demo"}
```

### License and redistribution policy

Opting in is not redistribution permission. Before an item is written to
`state/sharing.json`, Arca evaluates `license`, `gated` and `redistributable`
from the manifest, then falls back to the repository facts stored in the lock:

- `license`: the manifest value wins when it is a declared licence; otherwise
  the licence read from the model card at download time is used. The status
  reports `license_source` as `manifest` or `repository`.
- `gated`: the flag is gated when either the manifest or the lock says so, so a
  hand-edited manifest cannot hide gating.
- `license_files`: README, LICENSE, LICENCE, COPYING, NOTICE, AUTHORS and
  THIRD_PARTY files archived with the item. Root-level files are always kept
  during download even when `allow`/`ignore` select only weights; `docs` adds
  explicit paths or globs. The list comes from the lock, or from the file list
  when the lock predates this field.
- `redistributable`: manifest-only. A lock without a manifest entry is treated
  as unknown, so it needs an acknowledgement on a LAN and is blocked in wide
  mode.

| State | LAN (`mode = "lan"`) | Wide (`mode = "wide"`) |
|---|---|---|
| `redistributable = false` | blocked, no override | blocked |
| gated, conditional, unknown or undeclared licence | requires a recorded acknowledgement | blocked |
| no archived README or licence file | allowed with a warning | blocked |
| non-gated, declared licence, `redistributable = true`, documentation present | allowed | allowed |

```console
arcad share enable demo --mode seed --accept-license-risk
```

The acknowledgement is stored per item in `state/sharing.json` with a
fingerprint of the evaluated facts. If the licence, its source, the gated flag,
the redistributable value, the presence of archived documentation or the policy
version changes, the acknowledgement no longer matches and the next start
refuses to seed until it is accepted again. `redistributable = false` is never
overridable. An item without a manifest entry (for example one received with
`share download`) is treated as unknown: receiving is allowed, seeding requires
the acknowledgement on a LAN and is blocked in wide mode.

The admin equivalent is `{"id":"demo","mode":"seed",
"accept_license_risk":true}`. Without the flag the route answers `409` with
`{"error":"license_ack_required","item":{...}}`; a policy block answers `409`
with `{"error":"sharing_blocked","item":{...}}`. The item object carries the
licence, `license_source`, `license_files`, gated flag, redistribution
classification and advisory warnings. The web console shows the licence origin
and archived documentation in the sharing table and in the confirmation dialog,
and retries with the flag only after the operator accepts.

The start path re-evaluates the policy, so editing the manifest after opt-in
takes effect at the next start. The gate applies only to seeding; receiving an
item from peers is not redistribution. Download-only opt-in (`--mode download`)
is never refused by this policy, and `--mode auto` is evaluated as seeding only
when a lock with complete files is already present. Start output and status also show
advisory warnings for pickle-based formats (`.pt`, `.pth`, `.bin`, `.pkl`,
`.pickle`, `.ckpt`, `.joblib`, `.npy`, `.npz`): loading such files can execute
code, so prefer `safetensors` and trusted sources. A warning never changes the
decision, and the acknowledgement records operator intent; it is not a legal
permission and Arca cannot verify that the operator has the right to
redistribute the item.

A swarm download consumed an existing lock with v1 piece metainfo. Use
`arcad share backfill` on a complete item to derive and persist that metainfo.
A session is refused when a conflicting download, verify or import job (same
item or import target) is active, and jobs are refused while a sharing session
for the item/target is active. One item lives on one volume; a read-only
volume can seed but cannot receive a download or write a lock.

## Downloading a fresh item from metadata

An item that is not present locally can be started from its BitTorrent v1 info
hash. Supply a 40-hex info hash or a magnet URI carrying `xt=urn:btih:` (hex or
32-character base32), plus an explicit item id and target:

```console
arcad share download 0123456789abcdef0123456789abcdef01234567 --id demo --target 01_modelli/demo
arcad share download "magnet:?xt=urn:btih:...&dn=demo" --id demo --target 01_modelli/demo
```

- The id must be a safe item id and must not already exist as a lock; the target
  must be a safe relative path on the first writable volume and must not be used
  by another lock or active session. Duplicates are refused before any item file
  is written.
- The global switch must be on (`arcad share on` or the admin switch); otherwise
  the command refuses before any network access.
- This explicit action is the opt-in: it persists the item in
  `state/sharing.json` with `mode = download` and starts one session in the
  foreground. Constructing the server or `SharingManager` never starts metadata
  exchange or sharing by itself; startup stays inert.
- Arca discovers bounded peers for the info hash, fetches the metadata over
  `ut_metadata`, verifies SHA-1 against the info hash, parses the v1 info
  dictionary with strict path checks, then runs the normal runtime download:
  verified pieces, per-file SHA-256, and the lock written last.
- A seed session advertises and serves the item's verified v1 info dictionary
  over `ut_metadata` (16 KiB pieces) only after its SHA-1 matches the prepared
  swarm key, so other clients can obtain metadata from Arca.

The command prints the metadata byte count, parsed piece count and endpoint
count, then the live session status. A failed fetch or parse stops before any
piece is written and leaves no lock, and `Ctrl+C` or `arcad share stop` ends the
foreground session. `arcad share status` reports counts-only metadata counters
(fetches started/succeeded/failed, metadata bytes, parsed pieces, parse
rejections) alongside the existing runtime counters.

Retrying is safe: rerun the same command. Pieces already written are reused from
the persisted resume bitmap and only missing pieces are requested; a valid lock
appears only after every file verifies.

The admin **Sharing** tab exposes the same action under **Download from a
magnet**: paste a magnet link or 40-character info hash, choose the new item id
and target, and Arca fetches the metadata (up to 75 seconds) before starting the
session on the first writable volume. The id and target rules above still apply,
and the action is the same explicit opt-in recorded in `state/sharing.json`.

## Running and stopping

```console
arcad share on                    # global permission, persisted
arcad share start                 # all opted-in items, foreground
arcad share start --id demo       # only one item
arcad share stop                  # asks a foreground start to stop
```

`share start` exits non-zero with "global sharing is off" when the master switch
is off; `share stop` does not change the master switch. `Ctrl+C` also stops the
foreground process. Stopping never moves or rewrites
files. Pausing or cancelling leaves the versioned resume bitmap and the
`.incomplete` marker in place; the first partial run never writes a lock. A
paused item is recorded as `paused = true` in `state/sharing.json`, so the admin
console still shows **paused** after the session leaves the live list and after
an `arcad` restart; resume starts a fresh session and clears the flag.

The admin **Sharing** tab shows live peer and endpoint detail for each session
(bounded to 32 entries of each kind) alongside the counts-only metrics. Per-item
**Backfill** derives missing v1 piece metainfo without starting a session.

## Limits and resource bounds

The runtime enforces, per session and process:

- max sessions, connections and upload slots from `[sharing]`;
- **process-wide global connection controls** shared across every session and
  metadata download: `global_max_connections` (default `128`, clamped
  `1..=4096`) caps concurrent active peer connections in the process, and
  `global_connection_rate_per_sec` (default `64`, clamped `1..=65536`) caps new
  connection attempts and accepted inbound connections per second. Connections
  above either bound are rejected/closed at the gate; slots are released on
  disconnect or session stop. Per-session `max_connections` still applies, so
  the effective bound is the tighter of the per-session and global limits;
- optional download/upload byte rates (per-block pacing, not bursty batches);
- optional disk budget and free-space checks before a download;
- bounded peer I/O tasks, outbound channels, request pipeline and pending
  request queue;
- bounded discovery refresh in a separate task, so a slow lookup cannot delay
  pause/stop or peer I/O;
- peer timeouts, 3-strike/10-minute bans, hash mismatch penalties and
  disconnect-storm handling.

These in-process limits bound the sharing runtime but are not a substitute for
the exposure contract below. The HTTP public/admin planes remain trusted-LAN
surfaces without a process-wide HTTP request limiter.

One live session can own the `sharing.listen` address at a time. Starting a
second item while a session is active fails with a bind error; stop the active
session first, or run another `arcad` instance with a different listen address.
Stopping now releases both the TCP and uTP sockets before the stop returns, so a
following session can reuse the same address without restarting the process.

## Observability

`arcad share status` prints aggregate counts and a per-item state line:
sessions started/stopped, peers by state, pieces present/missing/failed,
download/upload rates, timeouts, cancellations, verification failures,
bitmap saves, backoff/connect/receive errors and lock write outcomes. The admin
endpoint `/api/admin/sharing/status` returns the same counts plus
`master_enabled`, `config_enabled`, `sessions_active`, and, for each live
session, up to 32 peer details (address, state, quality, verified blocks,
timeouts and choking flags) and up to 32 known endpoints (address and source) for
the admin console. It also includes counts-only `discovery` totals (shared
across live discovery instances), `global_limits` connection counters/limits and
an `exposure` summary (`listen_loopback`,
`reverse_proxy_or_firewall_required`, `wide`, `reachability_enabled`).
`enabled` mirrors `master_enabled` for older clients. Those detail lists are
admin-only and bounded; normal logs never include peer lists, addresses or file
contents.

The CLI status process reads the persisted opt-ins and its own (usually empty)
runtime; when the HTTP server is running, use `/api/admin/sharing/status` for
the live in-process sessions. A foreground `arcad share start` prints its own
live status when it stops.

### Admin OpenMetrics endpoint

`GET /api/admin/sharing/metrics` returns Prometheus/OpenMetrics text with
`Content-Type: application/openmetrics-text; version=1.0.0; charset=utf-8`.
The body has one `# HELP`/`# TYPE` pair per signal and ends with `# EOF`.

The export is a fixed set of **26 count-only signals**:

| Signal | Type | Labels |
|---|---|---|
| `arca_sharing_enabled` | gauge | none (0/1) |
| `arca_sharing_items_active` | gauge | none |
| `arca_sharing_sessions` | gauge | `state` = `idle`, `starting`, `running`, `complete`, `paused`, `cancelled`, `stopped`, `failed`, `other` |
| `arca_sharing_peers` | gauge | `state` = `connecting`, `connected`, `choked`, `interested`, `requesting`, `banned` |
| `arca_sharing_pieces_present` | gauge | none |
| `arca_sharing_pieces_verified_total` | counter | none |
| `arca_sharing_pieces_failed_total` | counter | none |
| `arca_sharing_bytes_downloaded_total` | counter | none |
| `arca_sharing_bytes_uploaded_total` | counter | none |
| `arca_sharing_metadata_fetches_total` | counter | `outcome` = `started`, `succeeded`, `failed` |
| `arca_sharing_reachability_outcomes_total` | counter | `outcome` = `mapped`, `direct`, `unreachable`, `skipped`, `gateway_missing` |
| `arca_sharing_mapping_outcomes_total` | counter | `outcome` = `add_ok`, `add_fail`, `renew_ok`, `renew_fail`, `delete_ok`, `delete_fail`, `conflict` |
| `arca_sharing_discovery_lookups_total` | counter | none |
| `arca_sharing_discovery_endpoints_total` | counter | `source` = `dns_seed`, `dht`, `pex` |
| `arca_sharing_discovery_failures_total` | counter | `source` = `dns_seed`, `dht` |
| `arca_sharing_discovery_pex_dropped_total` | counter | none |
| `arca_sharing_discovery_dht_fallbacks_total` | counter | none |
| `arca_sharing_discovery_stage_timeouts_total` | counter | none |
| `arca_sharing_discovery_caps_hit_total` | counter | none |
| `arca_sharing_discovery_announces_total` | counter | `outcome` = `allowed`, `refused` |
| `arca_sharing_discovery_duration_microseconds_total` | counter | none |
| `arca_sharing_global_connections` | gauge | none |
| `arca_sharing_global_connections_max` | gauge | none |
| `arca_sharing_global_connection_rate_limit` | gauge | none |
| `arca_sharing_global_connection_attempts_total` | counter | none |
| `arca_sharing_global_connection_rejections_total` | counter | `reason` = `concurrency`, `rate` |

Label values come only from fixed whitelists. A session state outside the
whitelist is exported as `other`; the renderer never echoes an arbitrary state
string. The renderer enforces a hard **100-series cap**, so a malformed or
unexpected value cannot grow the scrape cardinality.

The metrics contract is **counts-only**: no peer addresses, item ids, info
hashes, file names, file contents or secrets. The separate
`GET /api/admin/sharing/status` JSON is an operator surface, not a metrics
source: it retains item and session ids, optional external reachability endpoint
addresses, and (since 0.3.0) bounded peer and endpoint detail lists. It never
includes file contents or secrets, but it does expose peer addresses, so treat
it as sensitive and keep it off public proxies.

## Exposure and reverse-proxy/firewall contract

Arca remains **plain HTTP and trusted-LAN by default**. The HTTP server defaults
to `127.0.0.1:8080`, the admin plane is loopback-only or token-protected, and
sharing starts only after the config, persisted master switch and item/session
opt-ins. The default sharing listener (`0.0.0.0:6881`) is non-loopback and
firewall-gated: nothing binds it until a session starts.

Any non-loopback or wide exposure requires this contract:

1. Keep the admin plane on loopback or behind an admin token; never expose
   `/api/admin/*` (including status JSON and metrics) to untrusted networks
   without a firewall/authenticating proxy.
2. Terminate TLS and authenticate at a reverse proxy or network firewall. Arca
   has no TLS or proxy code and does not speak HTTPS itself; do not publish
   plain HTTP to the Internet.
3. Firewall the sharing listener port to the intended LAN/peer set. In-process
   global connection and rate limits are defense in depth, not a substitute for
   firewall or proxy controls.
4. Keep discovery/reachability off unless explicitly needed; `wide` and public
   DHT/seed discovery stay behind the launch gate and trust policy.
5. Treat the admin status JSON as sensitive because it contains bounded peer
   and endpoint addresses; the OpenMetrics export remains counts-only.

The configuration exposes `exposure.listen_loopback` and
`exposure.reverse_proxy_or_firewall_required` in status JSON so operators can
verify when the contract applies.

## Safe retry

1. `arcad share stop` or `arcad share pause`.
2. Fix the cause (peer offline, disk full, read-only volume, corrupt block).
3. Optionally `arcad verify --hash` the affected item.
4. `arcad share start` again. Completed pieces are reused from the resume
   bitmap; only missing pieces are requested. A lock is written only after
   every file verifies.

If `share status` reports verification failures, retry is safe: mismatched
blocks are discarded and never written. If disk errors persist, the session
fails without a lock.

## Metadata exchange failure handling and hardening

Metadata is untrusted until the assembled bytes match the requested info hash.
The phase fails closed: a failed fetch, parse, path check or hash comparison
never writes item files and never writes a lock. The opt-in persisted by
`share download` remains so the same command can be retried.

Failure classes and behaviour:

- No peers or no `ut_metadata` peer: the fetch ends with an error before any
  item file or lock is created.
- Reject/timeout storms: each piece gets one initial request plus up to three
  retries, at most eight pieces are in flight, at most three peers are tried,
  and the whole phase has a 60 s deadline. A peer that rejects or stalls is
  abandoned and the next peer is tried; if none succeeds the phase fails closed.
- Oversized advertisement: a `metadata_size` above 16 MiB or a piece count above
  1024 is rejected without allocating or parsing the metadata.
- Malformed or inconsistent data: wrong `total_size`, wrong piece length,
  duplicate pieces, invalid bencode or an assembled SHA-1 mismatch discard the
  peer's assembly; pieces from different peers are never merged.
- Unsafe or invalid info dictionary: absolute, parent-traversing, empty,
  duplicate or case-colliding paths (and inconsistent file/piece sizes) reject
  the whole metadata before any path is used.
- Post-metadata failures: the provisional item and resume bitmap are kept and
  no early lock is written; retry downloads only the missing pieces.

Retrying is safe: rerun `arcad share download` or `arcad share start`. Counts-only
`Metadata:` counters (started/succeeded/failed, bytes, parsed pieces, parse
rejections) show the outcome without exposing addresses or contents.

## qBittorrent interoperability

The required gate passed in **both directions for both the transport and the
`ut_metadata` exchange** with qBittorrent-nox **v5.3.1** (image
`qbittorrentofficial/qbittorrent-nox:latest`) over `tcp+utp` with
`encryption = prefer`. Reproduce it with:

```console
cargo build
interop/run_qbittorrent.sh
```

The script starts qBittorrent with host networking and runs four phases:

- **A1 transport:** qBittorrent adds the `.torrent` (it already has metadata)
  and downloads an Arca-shared item.
- **A2 metadata:** qBittorrent adds only
  `magnet:?xt=urn:btih:<hash>` (no local metadata), connects to Arca as the only
  static peer, obtains the info dictionary over `ut_metadata`, then downloads
  and verifies the content.
- **B1 transport:** qBittorrent seeds the fixture; Arca starts from a prepared
  lock and downloads.
- **B2 metadata:** qBittorrent seeds; Arca has no lock and runs
  `arcad share download <info-hash> --id demo --target 01_modelli/demo`, fetches
  the metadata from qBittorrent, downloads, and writes the lock last with
  per-file SHA-256.

Observed behaviour and quirks:

- qBittorrent sends `ut_metadata` requests on the id Arca advertises and expects
  responses on the id it advertised in its own extension handshake. Arca records
  that id per peer and answers there.
- Metadata is exchanged in BEP 9 16 KiB pieces regardless of the item piece size:
  the fixture has one 256 KiB content piece but a 139-byte (one-piece) info
  dictionary.
- A magnet/info hash plus a static peer is enough for the metadata phase; no
  tracker or DHT is required.
- Arca's seed log can report connect/receive errors when qBittorrent disconnects
  after downloading; these do not affect completion.
- Docker, the image or host networking being unavailable makes the script exit
  `2` (blocked). The cargo test suite stays offline and never depends on Docker.
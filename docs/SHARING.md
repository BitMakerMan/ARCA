# Sharing operations

Sharing is **opt-in and disabled by default**. The runtime does not start at
startup, does not bind a port and does not make any network access until an
operator explicitly enables an item and starts a session.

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
# download_rate_bytes = 1048576
# upload_rate_bytes = 1048576

[sharing.discovery.dns_seed]
enabled = false                # set a host if you enable the DNS seed

[sharing.discovery.dht]
enabled = false

[sharing.discovery.pex]
enabled = false
```

`require` fails closed: Arca never downgrades to plaintext. MSE/PE is
obfuscation, **not** authentication or anonymity.

## Per-item opt-in

Opt-in lives in `state/sharing.json` (versioned schema 1, written atomically)
and never in the manifest:

```console
arcad share enable demo --mode auto      # auto = seed if files exist, else download
arcad share enable demo --mode seed
arcad share enable demo --mode download
arcad share disable demo
arcad share status
```

The same controls are additive admin routes:

```text
GET  /api/admin/sharing/status
POST /api/admin/sharing/enable      {"id":"demo","mode":"auto"}
POST /api/admin/sharing/disable     {"id":"demo"}
POST /api/admin/sharing/start       {"id":"demo"} or {}
POST /api/admin/sharing/stop        {"id":"demo"} or {}
POST /api/admin/sharing/pause       {"id":"demo"} or {}
POST /api/admin/sharing/cancel      {"id":"demo"} or {}
POST /api/admin/sharing/resume      {"id":"demo"} or {}
POST /api/admin/sharing/backfill    {"ids":["demo"]} or {}
```

A swarm download consumed an existing lock with v1 piece metainfo. Use
`arcad share backfill` on a complete item to derive and persist that metainfo.
A session is refused when a conflicting download, verify or import job (same
item or import target) is active, and jobs are refused while a sharing session
for the item/target is active. One item lives on one volume; a read-only
volume can seed but cannot receive a download or write a lock.

## Running and stopping

```console
arcad share start                 # all opted-in items, foreground
arcad share start --id demo       # only one item
arcad share stop                  # asks a foreground start to stop
```

`Ctrl+C` also stops the foreground process. Stopping never moves or rewrites
files. Pausing or cancelling leaves the versioned resume bitmap and the
`.incomplete` marker in place; the first partial run never writes a lock.

## Limits and resource bounds

The runtime enforces, per session and process:

- max sessions, connections and upload slots from `[sharing]`;
- optional download/upload byte rates (per-block pacing, not bursty batches);
- optional disk budget and free-space checks before a download;
- bounded peer I/O tasks, outbound channels, request pipeline and pending
  request queue;
- bounded discovery refresh in a separate task, so a slow lookup cannot delay
  pause/stop or peer I/O;
- peer timeouts, 3-strike/10-minute bans, hash mismatch penalties and
  disconnect-storm handling.

## Counts-only observability

`arcad share status` and `/api/admin/sharing/status` expose aggregate counts
only: sessions started/stopped, peers by state, pieces present/missing/failed,
download/upload rates, timeouts, cancellations, verification failures,
bitmap saves, backoff/connect/receive errors and lock write outcomes. Normal
logs never include peer lists, addresses or file contents.

The CLI status process reads the persisted opt-ins and its own (usually empty)
runtime; when the HTTP server is running, use `/api/admin/sharing/status` for
the live in-process sessions. A foreground `arcad share start` prints its own
live status when it stops.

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

## qBittorrent interoperability

The required both-directions gate passed with qBittorrent-nox 5.3.1 (image
`qbittorrentofficial/qbittorrent-nox:latest`) over `tcp+utp` with
`encryption = prefer`. Reproduce it with:

```console
cargo build
interop/run_qbittorrent.sh
```

The script starts qBittorrent with host networking, adds Arca as a peer with
`/api/v2/torrents/addPeers`, proves qBittorrent downloads an Arca-shared item,
then proves Arca downloads an item seeded by qBittorrent. It verifies file
SHA-256 and the lock-last completion order. Docker is required; the cargo test
suite remains offline and never depends on Docker.
# Peer discovery

Peer discovery finds candidate endpoints for an item. It is separate from
transfers: discovery produces advisory `ip:port` peers and never moves pieces or
touches the archive. Every peer still has to be verified by the transport.

Discovery is opt-in. With no `[sharing]` block, or with `sharing.enabled =
false`, no DNS query, DHT lookup or PEX exchange runs. The HTTP server does not
start discovery on its own; an explicit `arcad share start` session may start the
enabled sources, and startup remains inert.

## Configure a seed and resolver

```toml
[sharing]
enabled = true
mode = "lan"                       # lan | wide

[sharing.discovery.dns_seed]
enabled = true
server = "192.0.2.53:53"           # empty uses the system resolver
host = "seed.example"
record = "auto"                    # auto | a | aaaa | txt
refresh_secs = 300
max_endpoints = 64
default_port = 6881

[sharing.discovery.dht]
enabled = true
bootstrap = ["router.bittorrent.com:6881"]

[sharing.discovery.pex]
enabled = true
max_peers = 256
```

- `server` is an IP literal with an optional port. Do not put a URL or a secret
  in it. An empty `server` uses the host's configured resolver.
- `host` is required when sharing and the DNS seed are both enabled.
- `record = auto` queries A, then AAAA, then TXT. `a`, `aaaa` and `txt` restrict
  the answer set.
- A/AAAA answers use `default_port`. TXT answers use the `v1` grammar
  (`endpoint=host:port`) or a bare whitespace/comma-separated list.
- `mode = "lan"` is the default. `wide` is an explicit opt-in for wider
  announcing and network exposure.
- Changing these values requires a restart.

## Seed-server contract

Arca does not ship a seed server. If you operate one, the client only requires
this data contract (see the peer-discovery spec, target architecture §12):

- The seed name is served by an authoritative DNS server that the configured
  `server` resolver can reach. The client asks for the configured `host` only;
  it sends no swarm key, credentials, tokens or other secret.
- `A` and `AAAA` records point at live endpoints. They carry no port, so the
  client applies `default_port`.
- `TXT` records use the line-oriented `v1` grammar, or a bare
  whitespace/comma-separated list:

  ```text
  v1
  endpoint=203.0.113.10:6881
  endpoint=seed-node.example:6881
  ```

  Unknown keys are ignored. Bare lists such as
  `203.0.113.10 203.0.113.11:7000` are accepted for simple seeds.
- Publish low TTLs and rotate answers so dead nodes age out quickly. The client
  refreshes no earlier than `max(TTL, refresh_secs)`, so a low TTL does not make
  it hammer the server.
- Do not keep returning known-dead endpoints indefinitely. Maintain the list by
  crawling, health checks or volunteer reports; the mechanism is the operator's
  choice.
- A seed is a public entry point. DNS already reveals which name a client asked
  for; do not add logging or payloads that expose more than that.

A production seed server, hosting runbook and crawler are a separate future spec
(D20); the client-side contract is validated against an offline loopback fixture
in the test suite.

## Sources and ordering

One lookup runs the stages in order: DNS seed, DHT bootstrap/lookup, then PEX
from the first reachable candidates. Each source is validated, deduplicated and
capped before it enters one in-memory peer set.

- Seed endpoints are normalized and capped at `max_endpoints`. Loopback,
  unspecified, multicast and broadcast seed answers are rejected.
- The DHT bootstrap list is the seed endpoints first, followed by the configured
  `dht.bootstrap` nodes. The configured list is therefore still tried when a
  seed answer is present but unreachable. This is a deliberate deviation from the
  earlier strict replacement rule.
- DHT and PEX peers are validated, normalized, deduplicated and tagged with
  their source. PEX is capped at `max_peers`; only a bounded number of
  candidates are queried in one round.
- Peers are never persisted. Provenance, attempts and backoff live in memory.

The total lookup budget is about 30 seconds, shared by all stages. Each stage
also has its own timeout. A stalled source cannot keep the lookup alive past the
deadline.

## Read the counters

The discovery module exposes `DiscoveryStats`, with a copyable
`DiscoveryStats::snapshot()`. The sharing manager owns one shared instance and
passes it into every live discovery session, so counters are process-wide and
cumulative across sessions. They are exposed counts-only through:

- admin status JSON at `GET /api/admin/sharing/status` under `sharing.discovery`;
- the counts-only OpenMetrics export at `GET /api/admin/sharing/metrics` as
  `arca_sharing_discovery_*` signals (`lookups`, `endpoints` by bounded
  `source`, `failures` by bounded `source`, `pex_dropped`,
  `dht_fallbacks`, `stage_timeouts`, `caps_hit`, `announces` by bounded
  `outcome`, and accumulated `duration_microseconds`).

There are no peer addresses, item ids, info hashes, file names or secrets in
these counters or metrics, and label values come only from fixed whitelists
with the OpenMetrics renderer's 100-series cap. The counters are:

| Counter | Meaning |
|---|---|
| `lookups` | Lookup invocations started. |
| `seed_endpoints` | Endpoints accepted from the DNS seed. |
| `seed_failures` | Resolver errors, including timeouts. |
| `seed_latency` | Accumulated seed-stage time. |
| `dht_endpoints` | Endpoints accepted from the DHT. |
| `dht_failures` | Bootstrap/lookup errors, including timeouts. |
| `dht_latency` | Accumulated DHT-stage time. |
| `dht_fallbacks` | Lookups that used `dht.bootstrap` because the seed was empty. |
| `pex_accepted` | PEX endpoints accepted after validation and capping. |
| `pex_dropped` | PEX endpoints discarded by validation, dedupe or the cap. |
| `caps_hit` | Stage results that reached an endpoint or PEX cap. |
| `announce_allowed` | Lookups where the announce gate was open. |
| `announce_refused` | Lookups where the gate stayed closed. |
| `stage_timeouts` | Stage deadlines that expired. |
| `total_duration` | Accumulated end-to-end lookup time. |

Normal logs are INFO-level summaries (`seed_found`, `dht_found`, `pex_found`,
total peers, whether an announce happened). Peer lists are not logged at normal
verbosity. Higher verbosity adds per-stage diagnostics and failure reasons.

## Failures, retries and backoff

Discovery treats every source as best-effort and untrusted:

- A dead resolver or malformed seed answer is logged and dropped. The DHT stage
  still runs with `dht.bootstrap`.
- An unreachable DHT returns the endpoints already collected; an empty peer set
  is a valid outcome.
- A peer that ignores the extension handshake or does not advertise `ut_pex` is
  skipped without an error.
- PEX messages are size-checked. Malformed or oversized lists are truncated or
  dropped, never trusted.
- Resolver failures back off exponentially from 30 seconds to 15 minutes. Retrying
  a lookup earlier than the next refresh or backoff is safe but pointless.
- Per-peer connection failures use the same 30 second to 15 minute backoff and
  eventually stop retrying dead endpoints.
- Do not hot-loop lookups: use the configured refresh interval, and treat an
  empty result as normal degradation.

## Privacy and security

- Nothing runs before `sharing.enabled` is true; startup binds no listener and
  makes no discovery network call. There is no mandatory network call at startup.
- The launch gate stays closed by default (`trust.mode = "local_only"`): public
  DNS-seed and DHT discovery are rejected in configuration and at runtime start
  paths, and live discovery endpoints are skipped while the gate is closed.
  Static/private `sharing.peers` remain the pilot path; opening discovery needs
  an explicit trust-mode opt-in and the persisted sharing switch.
- No credentials or tokens are sent to seeds, DHT nodes or PEX peers.
- Seed answers are hints only, never trusted; piece hashes remain the integrity
  root.
- In this cut the live provider uses lookup-only discovery (`AnnounceInput::lookup()`);
  no DHT announce is wired. The announce counters remain counts-only and will
  be exercised when announce wiring lands in a later session.
- `mode = "wide"` broadens the network scope, requires explicit
  `trust.mode = "strict"`, and requires the reverse-proxy/firewall contract
  documented in [SHARING.md](SHARING.md#exposure-and-reverse-proxyfirewall-contract)
  for any non-loopback exposure. Arca stays plain-HTTP/trusted-LAN by default.
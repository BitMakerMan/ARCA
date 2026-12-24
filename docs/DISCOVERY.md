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
announce_interval_secs = 900        # 60..86400; min time between announces per seed session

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
  announcing and network exposure; it requires `trust.mode = "strict"`.
- `announce_interval_secs` bounds how often one seed session may announce to
  the DHT. It defaults to `900` and is clamped to `60..=86400` at load. The
  60 s discovery refresh still looks up peers, but it cannot re-announce until
  the cooldown elapses.
- Changing these values requires a restart.

## Seed operator readiness contract

Arca does not ship, host, crawl or operate a seed server. It adds no seed-server
or crawler code here. Producing a production seed server, crawler, liveness
automation and hosting runbook remains a separate future spec (peer-discovery
D20); this section only states the contract an operator must satisfy if they
run a seed, and the client-side contract is validated by the offline loopback
authoritative-DNS fixture in the test suite.

An operator readiness runbook:

- **Authoritative DNS.** Serve the seed name from an authoritative DNS server
  reachable through the client's configured `sharing.discovery.dns_seed.server`
  (or the system resolver when `server` is empty). The client queries only the
  configured `host`; it sends no swarm key, item id, credentials, tokens or
  other secret.
- **Records.** Publish `A` and/or `AAAA` records pointing at live endpoints;
  address records carry no port, so the client applies
  `sharing.discovery.dns_seed.default_port` (default `6881`). Publish `TXT`
  records with the line-oriented `v1` grammar, or a bare
  whitespace/comma-separated list:

  ```text
  v1
  endpoint=203.0.113.10:6881
  endpoint=seed-node.example:6881
  ```

  Unknown keys are ignored. Bare lists such as
  `203.0.113.10 203.0.113.11:7000` are accepted for simple seeds.
- **TTL and rotation.** Publish low TTLs and rotate answers so dead nodes age
  out quickly. The client refreshes no earlier than `max(TTL, refresh_secs)`,
  so a low TTL does not make it hammer the server.
- **Liveness removal.** Do not keep returning known-dead endpoints
  indefinitely. Maintain the list with crawling, health checks or volunteer
  reports; the mechanism is the operator's choice.
- **Global vs private scope.** A global seed is a public bootstrap hint and
  lists only endpoints intended for wide/public discovery. A private seed for
  a LAN or closed community should be authoritative only on an internal
  resolver/LAN (for example a private/VPN DNS view) and must not be published
  as a public global answer. The private LAN/closed-community seed is the
  pilot path; wide mode is a separate explicit opt-in that also requires
  `trust.mode = "strict"` and the exposure contract in
  [SHARING.md](SHARING.md#exposure-and-reverse-proxyfirewall-contract).
- **No extra leakage.** DNS already reveals which seed name a client asked
  for; do not log or return more than that. Do not put tokens, credentials,
  private keys, swarm keys, item ids or per-client payloads in the hostname,
  resolver config or TXT records. A seed is a public entry point and every
  answer is treated as untrusted hint data; piece hashes and publisher
  signatures remain the integrity/trust roots.
- **Client configuration.** For a private LAN seed pilot, configure an explicit
  trust mode and keep DHT/reachability off unless needed:

  ```toml
  [sharing]
  enabled = true
  mode = "lan"
  peers = ["192.0.2.10:6881"]   # static fallback / explicit pilot peer

  [sharing.discovery.dns_seed]
  enabled = true
  server = "192.0.2.53:53"      # private authoritative resolver
  host = "seed.internal.example"
  record = "auto"
  refresh_secs = 300
  max_endpoints = 64
  default_port = 6881

  [sharing.discovery.dht]
  enabled = false

  [sharing.discovery.pex]
  enabled = true

  [sharing.reachability]
  enabled = false

  [trust]
  mode = "lan_trusted"
  ```

  For an explicit wide pilot, use `mode = "wide"` with `trust.mode = "strict"`,
  enable the DNS seed and DHT with bounded `announce_interval_secs`, and apply
  the reverse-proxy/firewall contract. Wide mode remains experimental until the
  release-gate evidence is recorded; configuration support is not a release
  claim. Operators then opt items in and start sessions with the normal client
  commands:

  ```console
  arcad share on
  arcad share enable demo --mode seed
  arcad share start --id demo
  ```
- **Failure fallback.** A dead resolver, empty seed answer or malformed record
  is logged and dropped. The DHT stage falls back to static
  `sharing.discovery.dht.bootstrap` nodes when the seed yields nothing, and an
  empty peer set is a valid degraded outcome. Explicit `sharing.peers` static
  peers are always returned first so an operator can bootstrap even when live
  discovery is unavailable. PEX only runs after the first connected peer
  completes the extension handshake and advertises `ut_pex`; it cannot
  cold-start discovery. No bootstrap failure blocks startup or the public
  plane.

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

## DHT announce

Live discovery in an explicit session uses a session-aware announce input
instead of lookup-only mode. An announce is passed to the DHT only when every
gate allows it:

- **Seed session only.** `share enable --mode seed` (or `--mode auto` with a
  complete item) may announce; download-only sessions never advertise.
- **Trust/verification.** Only an item with an allowed, verified trust decision
  (trusted publisher key and matching content root) may announce. Unsigned,
  unknown/untrusted, unverified, quarantined, revoked and trust-denied items
  never announce, and a denied start creates no session. Per-item trust status
  (`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`,
  `quarantined`) is exposed additively in the item API/admin trust view; hash
  integrity alone is never labelled verified.
- **Explicit wide mode.** `sharing.mode = "wide"` with
  `trust.mode = "strict"` is required. `mode = "lan"` never announces to the
  public DHT, and the launch gate rejects wide mode without strict trust.
- **Effective listener port.** The port comes from the actual bound listener,
  not the configured string. An empty `sharing.listen`, a `None` listener or a
  port of `0` never announces; an ephemeral `:0` bind uses the resolved bound
  port.
- **Inert paths.** Startup, metadata-only lookups and download-only sessions
  never announce.
- **Cooldown.** `announce_interval_secs` (default `900`, clamped `60..=86400`)
  limits announces per seed session. The first allowed attempt consumes the
  cooldown before the network result is known, so failures and denials cannot
  hot-loop on every 60 s discovery refresh.

Announce decisions are counted as `announce_allowed`/`announce_refused` (also in
the admin metrics) and logged only with static outcome/reason labels
(`not_seed`, `not_verified`, `mode_not_wide`, `no_listener_port`, `cooldown`,
`all_gates`). Logs and counters carry no peer addresses, item ids, swarm keys,
info hashes, file names or secrets.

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
  an explicit trust-mode opt-in and the persisted sharing switch. The staged
  D39 gate decision in
  [`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md)
  opens `lan_trusted` for the explicit trusted static/private LAN pilot, while
  `strict`/wide public/untrusted-peer release support remains closed pending the
  named external/operational gates (production seed/operator service, external
  audit, Windows CI observation, git hardening outside this program and
  time-boxed dependency exceptions). The announce wiring and tests remain
  available under the explicit `wide` + `strict` gates for controlled pilots;
  sharing stays experimental and off by default.
- No credentials or tokens are sent to seeds, DHT nodes or PEX peers.
- Seed answers are hints only, never trusted; piece hashes remain the integrity
  root.
- Announce is wired only through the session-aware gates above; `mode = "lan"`,
  download-only sessions, startup and metadata lookups stay lookup-only. The
  announce counters and debug decision logs are counts-only.
- `mode = "wide"` broadens the network scope, requires explicit
  `trust.mode = "strict"`, and requires the reverse-proxy/firewall contract
  documented in [SHARING.md](SHARING.md#exposure-and-reverse-proxyfirewall-contract)
  for any non-loopback exposure. Arca stays plain-HTTP/trusted-LAN by default.
  Wide/strict public and untrusted-peer support is not claimed release-supported
  by this program; see the staged gate decision and accepted risks in
  [`specs/trust-layer/release-gate.md`](../specs/trust-layer/release-gate.md).
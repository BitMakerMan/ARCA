# NAT traversal and reachability

NAT traversal lets an opted-in sharing session request a router mapping so a
peer outside the LAN can reach the Arca listener. It is **opt-in and disabled by
default**. No mapping is created at startup, and a session that is not opted in
is never mapped.

The external address reported by a gateway is **observed for reachability only**.
It is not an identity, an authentication token or a trust anchor. Arca does not
add relays, TURN, trackers, a STUN service or an anonymity transport.

## Enabling traversal

Reachability needs an enabled, wide-mode sharing session:

```toml
[sharing]
enabled = true
mode = "wide"                 # lan | wide

[sharing.reachability]
enabled = true                # explicit opt-in
protocols = ["upnp", "natpmp", "pcp"]
ipv6 = "prefer"               # prefer | only | disable
lease_secs = 3600
renew_secs = 1800
refresh_secs = 600
```

An existing configuration without `[sharing.reachability]` loads with traversal
disabled. `hole_punching` is reserved and deferred; enabling it is rejected by
configuration validation.

Mapping requires all of the following:

- `sharing.enabled = true` and an opted-in item;
- `sharing.mode = "wide"`;
- `sharing.reachability.enabled = true`;
- `ipv6 != "only"` and at least one mapping protocol.

In `mode = "lan"`, with reachability disabled, or with `ipv6 = "only"`, Arca
reports a reason (`lan`, `disabled`, `ipv6_only`) and does not call the mapping
builder or send gateway traffic.

## LAN vs wide and exposure

LAN sharing does not need a mapping. Wide sharing is the only mode that maps a
port, and it requires explicit consent. When a wide mapping becomes active, Arca
logs one warning:

```text
sharing reachability: wide port mapping is active; the sharing listener is exposed on the network
```

A mapping makes the sharing listener reachable from the network for the lease
duration. Enable wide mode only when that exposure is intended.

## What Arca does

- Starts reachability only after an opted-in sharing session has started; stops
  it on stop, cancel, completion or failure.
- Maps the primary listener. TCP is preferred when both TCP and uTP listen. A
  wildcard IPv4 listener is resolved to a local interface address without
  sending packets.
- Tries the configured adapters in order (default UPnP-IGD, NAT-PMP, PCP) and
  stops at the first success. Gateway discovery and each protocol exchange are
  bounded.
- Uses a finite lease (default 3600 s), renews at `renew_secs` (default 1800 s)
  and refreshes reachability at `refresh_secs` (default 600 s).
- Deletes the mapping on stop, explicit cleanup and expiry. If the process
  crashes, the finite lease expires on the gateway; a permanent mapping is never
  requested.
- Prefers direct IPv6 when a usable address exists and **never maps IPv6**.
- Reports unreachable as a valid state. Outbound-only sharing keeps working.

Mapping attempts are rate limited (default 8 per 60 s per session mapping and per
family re-probe). Renewal failure, lease loss or an external-address change
demotes the family and triggers a bounded re-probe rather than a hot loop.

## Reading reachability

CLI status is counts and presence only:

```console
arcad share status
```

The output includes a `Reach:` line (`enabled`, `wide`, `ipv6` mode and the
policy reason), one line per active session with the IPv4/IPv6 state and whether
an external endpoint is present, and mapping counters (add/renew/delete
successes and failures, conflicts). The endpoint value is not printed at info
level.

The admin plane exposes the same data:

```text
GET /api/admin/sharing/status
```

The `sharing.reachability` object contains `enabled`, `wide`, `ipv6`, `reason`,
per-session `sessions` views, aggregate `stats` and `mapping` counters. A
per-session view has an `endpoint` value for operators and an
`endpoint_present` flag; logs and CLI status stay presence-only.

States per address family are `unknown`, `direct`, `mapped` and `unreachable`.
`hole-punched` is reserved for the deferred phase and is never produced.

## Re-probe and cleanup

CLI actions are additive and target the foreground `share start` process through
signal files, like `share stop`:

```console
arcad share reprobe                 # all active sessions
arcad share reprobe --id demo
arcad share cleanup                 # delete mappings without stopping sessions
arcad share cleanup --id demo
```

Admin routes accept `{}`, `{"id":"demo"}` or `{"ids":["demo"]}`:

```text
POST /api/admin/sharing/reachability/reprobe
POST /api/admin/sharing/reachability/cleanup
```

Re-probe is bounded by the per-family attempt limiter. Cleanup deletes active
mappings; a later re-probe can map again while the session remains active.

## Troubleshooting

- **No gateway / `unreachable`**: the router may not offer UPnP-IGD, NAT-PMP or
  PCP, or the gateway APIs may be disabled. Check the router, keep `mode = "wide"`
  only if exposure is intended, and prefer IPv6 where available. Arca keeps
  operating outbound-only.
- **Discovered but refused or conflict**: another service may own the external
  port, or the gateway may reject the request. Arca reports a conflict and does
  not overwrite another service's mapping. Choose another listener port or fix
  the router rule.
- **CGNAT or symmetric NAT**: mapping may fail even with the protocols enabled.
  This is reported as `unreachable`; there is no relay fallback.
- **External address changed**: renewal notices the change, deletes the old
  mapping and re-probes within the bounds above.
- **Mapping disappears after a crash**: the lease is finite and expires on the
  gateway. Start the session again to request a fresh mapping; a stale rule does
  not remain permanently.
- **IPv6**: direct IPv6 is used when the listener has a usable non-loopback,
  non-multicast address. IPv6 is never mapped; use `ipv6 = "disable"` to ignore
  it or `ipv6 = "only"` to skip IPv4 mapping.

## Validation

Offline reachability tests are deterministic and cover adapters, state
transitions, renewal failure, external-address change, conflicts, malformed
gateway responses, rate bounds and cleanup. The external-network gate uses
Docker bridge networking, a qBittorrent container and a fixture NAT-PMP gateway:

```console
cargo build
interop/run_nat_traversal.sh
```

The gate proves a mapped endpoint is reachable from a separate container, a
transfer completes through it, and cleanup removes the mapping so the external
port stops accepting connections. The fixture gateway is a test helper, not a
production router.
# SESSION-006 — Bootstrap exposure: DHT announce and seed readiness

**Status:** Done — 2026-12-24

## Handoff for next session

- Read `../progress.md`, `../README.md`, `../context.md`, `../target-architecture.md` §7/§8/§11/§12,
  `../plan.md` Session 007 and this note before changing anything.
- Session 006 wired session-aware DHT announce in the live provider (seed-only, allowed verified
  trust decision, explicit `wide` + `strict`, effective bound listener port, bounded
  `announce_interval_secs` cooldown, lookup-only startup/download/metadata/lan paths, counts-only
  logs/counters) and documented the seed operator readiness contract. No production seed server,
  crawler, tracker, relay, hole punching, v2/hybrid or anonymity transport was added.
- Session 007 is next: additive trust UX/admin status and controls, docs sweep including the
  `RELEASE.md` RSA-4096 wording, release-gate evidence assembly and staged gate opening (D39). Do not
  claim gates opened or final release evidence before it is assembled and recorded.
- Keep the launch gate closed by default (`sharing.enabled=false`, `trust.mode="local_only"`); do not
  implement a seed server in Session 007. Re-run `cargo fmt --all`, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets` (and `cargo deny --locked
  check` if available), then update progress/plan/prompt/note. Do not commit unless asked.

## Objective

Execute plan Session 006: prepare wide/bootstrap exposure so it cannot run ahead of trust and
verification without implementing a production seed server — replace the live provider's
`AnnounceInput::lookup()` with session-aware announce gating, bound announce frequency, test every
gate branch and privacy, and document the seed operator readiness contract per `peer-discovery` D20.

## Plan tasks attempted

- [x] Replace `AnnounceInput::lookup()` in the live provider with session-aware announce input:
      shared intent (seed vs download) + verified (trust) decision + mode permission + effective
      listener port.
- [x] Announce only from seed sessions for trusted/verified items; download-only lookups and startup
      never announce; bound frequency and avoid announce-on-every-refresh hot loops.
- [x] Add tests for each gate branch (shared/unshared, verified/unverified, lan/wide, port zero,
      trust denied), cooldown behavior with injected time and counts/log privacy.
- [x] Document the seed operator readiness contract per `peer-discovery` D20: authoritative DNS,
      A/AAAA/TXT `v1`, TTL/refresh rotation, liveness removal, global/private scope, no
      swarm-key/credential/token/extra leakage, `arcad share` client config, private LAN seed pilot vs
      wide mode, fallback and PEX ordering.
- [x] Confirm production seed server/crawler remains a separate future spec; no implementation here.
- [x] Update operator docs and progress/plan/prompt/note.

## Changes

- `src/config.rs` — added bounded additive `sharing.discovery.dht.announce_interval_secs` (default
  `900`, clamped `60..=86400`) with `DhtConfig::announce_interval()` and default/clamp tests.
- `src/discovery/dht.rs` — documented `AnnounceInput` fields (shared intent seed vs download,
  verified trust decision, mode permission, effective listener port) and added
  `AnnounceInput::for_session` plus session-input tests.
- `src/sharing/transport/mod.rs` — added `Listeners::effective_port()` from actual bound TCP/uTP
  sockets (TCP preferred on distinct ephemeral `:0` ports, uTP fallback, port 0 never) with a bind
  test proving resolved ports are used.
- `src/sharing/runtime/provider.rs` — added `SessionAnnounce`, static `AnnounceRefusal`/
  `AnnounceDecision`, and per-session `AnnounceThrottle` cooldown; live `EndpointSource` now uses the
  session-aware decision instead of `AnnounceInput::lookup()`; decisions are debug-logged with static
  outcome/reason labels only; added all-gate, refusal, startup/download lookup, cooldown/injected-time,
  failure hot-loop and privacy tests.
- `src/sharing/runtime/mod.rs` — re-exported the session announce types.
- `src/sharing/manager.rs` — captured the existing seed `enforce_lock` outcome
  (`allowed && verified && !blocked`), added `session_announce` requiring seed intent + verified +
  `wide` + `strict` + listener port, wired it with `Listeners::effective_port()` after binding, kept
  metadata/default endpoint lookups lookup-only, and added manager gate/trust/startup-inert tests.
- `src/discovery/pipeline.rs` — added a recording-DHT fixture test proving the announce input is
  forwarded only when every gate allows (counts `announce_allowed`/`announce_refused` accordingly).
- `docs/DISCOVERY.md` — added the seed operator readiness contract/runbook (authoritative DNS,
  A/AAAA/TXT `v1`, low TTL/refresh rotation, liveness removal, global/private scope, no leakage,
  private LAN pilot vs wide config, `arcad share` flow, static/`dht.bootstrap`/empty fallback, PEX
  after first connection), the DHT announce gate/cooldown/privacy section, and removed the obsolete
  "announce is not wired" note.
- `docs/SHARING.md`, `docs/CONFIGURATION.md`, `SECURITY.md`, `README.md` — documented live
  session-gated announce, `announce_interval_secs`, seed readiness contract and explicit no-seed-
  server boundary.
- `CHANGELOG.md`, `docs/RELEASE-NOTES.md` — added Session 006 entries limited to implemented announce
  wiring and seed readiness docs (no final release-gate claims).
- `specs/trust-layer/{plan.md,progress.md,NEXT-SESSION-PROMPT.md,README.md}` and this note —
  Session 006 bookkeeping and Session 007 handoff.

## Verification

- `cargo fmt --all` → success (exit 0).
- `cargo fmt --all -- --check` → success (exit 0).
- `cargo clippy --all-targets -- -D warnings` → success (exit 0, no warnings).
- `cargo test --all-targets` → success (exit 0): lib unittests 776 passed, 0 failed, 0 ignored
  (22.16 s); main unittests 779 passed, 0 failed, 0 ignored (16.73 s); offline; 11 new tests
  (dht session input, provider announce/cooldown/privacy, pipeline announce fixture, transport
  effective port, manager announce/trust/startup gate, config default/clamp assertions).
- `/tmp/arca-tools/bin/cargo-deny --locked check` → success (exit 0; `advisories ok, bans ok,
  licenses ok, sources ok`; existing ringbuf/chrono accepted risks unchanged; no dependency change).

## Decisions and deviations

- **Cooldown config key:** added additive `sharing.discovery.dht.announce_interval_secs` under the
  existing DHT discovery table, default `900` s, clamped `60..=86400`. `SessionAnnounce` also clamps
  its runtime interval to at least 1 s. The cooldown is per session (`LiveEndpoints`) and consumed
  when an announce is allowed, before the network result, so failed attempts and denials cannot
  hot-loop on the 60 s refresh.
- **Effective port selection:** `Listeners::effective_port()` reads the actual bound socket
  addresses, not `sharing.listen`. If both TCP and uTP are bound on different ephemeral `:0` ports,
  TCP is preferred and uTP is the fallback; a missing listener or port 0 yields no announce.
- **Defense in depth on mode:** manager mode permission requires explicit `sharing.mode = "wide"`
  AND `trust.mode = "strict"`, even though the launch gate already rejects wide without strict.
  `lan` never announces.
- **Trust decision source:** announce verification reuses the existing `enforce_lock` seeding
  `PolicyOutcome` (`allowed && verified && !blocked`). Legacy `local_only` unsigned items remain
  allowed to seed statically but are unverified and therefore never announce; unsigned/untrusted/
  quarantined/tampered items in strict modes fail start before a session/listener exists.
- **Counts/logging:** reused the existing counts-only `DiscoveryStats` `announce_allowed`/
  `announce_refused` counters (no new metric families/series). Provider debug logs carry only static
  outcome/reason labels (`not_seed`, `not_verified`, `mode_not_wide`, `no_listener_port`, `cooldown`,
  `all_gates`) and never peer addresses, item ids, swarm keys, hashes or secrets.
- **No seed implementation:** the readiness contract is documentation only; no seed server, crawler,
  hosting automation or new protocol feature was added.

## Blockers / failures

- None.

## Open questions

- None blocking Session 007. Session 007 should decide/record final gate evidence and whether any
  accepted risks remain before opening `strict`/wide.

## Compatibility check

- Manifest schema 1 or lock schema 1 changed in a breaking way: no — `src/archive.rs` untouched.
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  no — only existing `AnnounceInput`/DHT gate wiring and cooldown config; no seed server/crawler.
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: no — defaults stay
  `sharing.enabled=false`, `trust.mode=local_only`; announce additionally requires seed + verified +
  `wide` + `strict` + bound port, and the wide/strict launch gate is unchanged.
- Private key, secret, peer address, file content or unbounded identifier leaked into logs, metrics,
  status, `.arcalink` or artifacts: no — announce logs use static labels only; counters are
  counts-only with existing whitelist/cap; no new identifiers.
- Verification happened after seeding/downloading/serving/installing instead of before use: no —
  announce reuses the pre-start seeding trust enforcement result; trust boundaries unchanged.
- A failed verification was silently re-baselined or deleted the only source: no — quarantine/lock/
  manifest behavior unchanged.
- A heavy or flaky test was added to the fast PR CI loop: no — new tests are offline/deterministic
  (injected `Instant` cooldown, in-memory fixtures, loopback ephemeral binds).
- An interop or network claim was made without a recorded version/artifact/command: no — no network/
  interop claim; all tests offline and verification commands recorded.
- A finding was left untriaged: no — no new dependency/advisory; `cargo deny --locked check` passes.
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: no —
  additive config/status/provider wiring; default lookups and public plane unchanged.

## Next task

Session 007, task 1: add additive per-item trust status to CLI/admin status and item API
(unsigned/trusted/verified/revoked/tampered/quarantined, publisher key id, last verification time;
never label hash-only integrity as verified).

## Session metadata

- Branch: `feat/trust-layer`
- Commit: none (uncommitted working tree as requested)
- Date: 2026-12-24
- Session note created by: opencode (Session 006 implementation)

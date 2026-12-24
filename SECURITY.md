# Security policy

## Supported versions

Arca is pre-1.0. Security fixes land on the latest release line.

| Version | Supported |
| --- | --- |
| 0.7.x | Yes |
| Earlier | No |

Supported platforms and their validation status are listed in
[docs/PLATFORMS.md](docs/PLATFORMS.md). A platform marked as packaging-supported
but not hardware-validated is not covered by a hardware security claim.

## Reporting a vulnerability

Please do not open a public issue for a vulnerability. Use GitHub's private
security advisory flow:

1. Open the repository's **Security** tab.
2. Choose **Report a vulnerability**.
3. Include the affected version, the configuration, the steps to reproduce and,
   if possible, a minimal proof of concept.

You will get an acknowledgement as soon as the report has been reviewed. Please
allow time for a fix before any public disclosure.

## Security model

Arca is designed for a trusted local network and a single administrator.

- **Public plane.** The server, catalog, file routes and Hugging Face-compatible
  endpoints are read-only. They never write to a volume.
- **Admin plane.** Administration lives behind a separate token
  (`[admin] token` or `ARCA_ADMIN_TOKEN`). A runner token does not grant admin
  access; when both tokens are configured, admin routes require both. When no
  admin token is configured, admin routes are available only from loopback and
  only with a loopback `Host`, so a DNS-rebinding page cannot reach them.
- **Tokens.** The runner token is optional. It is accepted as
  `Authorization: Bearer ...` or `?token=...`. Tokens are compared in constant
  time, are never logged, and the query form is a convenience for media players:
  URLs can leak through history, logs and copied links.
- **Browser hardening.** The UI is served with a nonce-based
  `Content-Security-Policy`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` and
  `Permissions-Policy`. Files from the archive are served under a sandbox CSP in
  `serve_item_path()`, so every file route, including the Hugging
  Face-compatible `/resolve/` forms, prevents an archived HTML or SVG document
  from running script in the Arca origin.
- **No telemetry.** Arca does not call home. The UI loads no external assets.
- **Downloads.** Remote content is fetched from the configured Hugging Face
  endpoint over TLS, verified by SHA256 and published atomically. Partial files
  are never served.
- **Local content.** Import verifies every file before writing a lock. Move
  removes the source only after verification. Adoption registers files in place
  and does not move or modify the content files.

## Deployment guidance

- Keep the default bind on `127.0.0.1:8080` unless you deliberately expose the
  server to a LAN.
- When exposing Arca, set a runner token and a distinct admin token.
- Terminate TLS in a reverse proxy. Arca itself speaks plain HTTP and has no
  built-in TLS/proxy code. The default bind is loopback (`127.0.0.1:8080`).
- **Exposure contract for sharing.** The sharing listener is off and unbound
  until an explicit session starts; its default `0.0.0.0:6881` is non-loopback
  and firewall-gated. Any non-loopback or wide exposure requires a
  TLS-terminating/authenticating reverse proxy or firewall in front, a firewall
  limited to the intended peer set, the admin plane kept on loopback or behind
  an admin token, and `/api/admin/*` (including status JSON and metrics) never
  exposed to untrusted networks. In-process global connection/rate bounds are
  defense in depth, not a replacement for the proxy/firewall contract. See
  `docs/SHARING.md#exposure-and-reverse-proxyfirewall-contract`.
- Run the process as a dedicated user with read access to the volumes and write
  access only to the configuration directory.
- On Linux, use the provided systemd unit. It runs as the unprivileged `arca`
  user with `ProtectSystem=strict`, `ProtectHome=read-only`, `PrivateTmp`,
  `NoNewPrivileges` and write access limited to the state directory and the
  archive root. Do not run `arcad` as root to avoid permission problems.
- Keep the mount guard enabled. The unit must not start when the archive disk is
  absent; otherwise writes can land on the root filesystem and be hidden by the
  later mount. `ARCA_ALLOW_UNMOUNTED=1` is a test-only installer option.
- Protect `/etc/arca/arca.toml`, `/etc/arca/arca.env` and `/var/lib/arca/`.
  They can contain runner, admin and Hugging Face tokens, job history and
  provider credentials.
- Back up the configuration and the manifests before migrations.
- Verify release assets against the published SHA-256 before installing or
  upgrading. The release workflow creates a draft for review, but the artifacts
  are not yet cryptographically signed by a maintainer key.
- **Peer-to-peer sharing is experimental.** Keep it off until further notice.
  It is opt-in and inert at startup: it binds no port and makes no network
  request until config, the persisted switch, an item opt-in and a session are
  all set. The info hash is the swarm capability; MSE/PE encryption is not peer
  authentication. Keep discovery and wide-network reachability off unless you
  need them. Do not share with untrusted peers until the Trust release gates
  pass. Discovery counts are exposed counts-only through the admin plane
  (status JSON and OpenMetrics) with fixed labels, a 100-series cap and no
  peer addresses, item ids, info hashes or secrets. Live DHT announce is
  restricted to seed sessions for trusted/verified items in explicit
  `wide` + `strict` mode with a real bound listener port and a bounded
  `announce_interval_secs` cooldown; `lan`, download-only sessions, startup,
  metadata lookups, unsigned/untrusted/quarantined items and missing/zero ports
  never announce, and announce logs/counters carry only static reason labels.
- **Trust policy and key lifecycle.** The additive `[trust]` section with
  default `mode = "local_only"` preserves legacy local/static pilot behavior
  while blocking wide/public discovery and rejecting `sharing.mode = "wide"`
  unless explicit `trust.mode = "strict"` is configured. The launch gate is
  enforced in configuration validation and again in sharing start/metadata
  paths; startup stays inert (no listener or discovery traffic) until config,
  persisted-switch and item/session opt-ins. `lan_trusted` and
  `strict` require a valid RSA-4096 signature from a trusted, non-revoked,
  non-retired key in `config/trust-keys.toml` before seeding, completed swarm
  download publication, import/update, runner install and public serving.
  Multiple active keys overlap during rotation; an explicit `not_after` or
  revocation `effective` timestamp retires/revokes a key once effective, and
  old signatures fail closed with structured `retired_key` / `revoked_key`
  outcomes surfaced by `trust verify`, `trust inspect` and admin trust status.
  Unsigned/untrusted items are hidden from public routes in `lan_trusted` and
  `strict` (admin still sees them); quarantined/revoked/retired items are
  blocked in every mode. Failed verification is audited in
  `state/trust-audit.jsonl` and blocked persistently in
  `state/trust-state.json`; quarantine renames the item target on the same
  volume when possible and otherwise leaves files in place while denying use,
  never deleting the source or re-baselining locks/manifests. Recovery and
  key add/revoke/retire/re-sign actions are explicit and audited; there is no
  automatic re-baseline or key-recovery backdoor. Trust policy files contain
  public keys only; lifecycle writes are atomic and public-only. Private keys
  are PKCS#8 PEM files outside the archive, created mode `0600` on Unix
  (operator ACL on Windows); backups stay operator responsibility with
  restrictive permissions and must never enter archives, `.arcalink`, logs,
  metrics, config backups or git. The trust boundary is RSA-4096 key material
  and its file permissions, not an external security audit; hash integrity
  alone is never labelled verified.
- Sharing refuses items marked `redistributable = false`, blocks gated,
  conditional or undeclared-licence items in wide mode, and requires a recorded
  per-item acknowledgement for those items on a LAN. The acknowledgement is
  fingerprinted to the manifest facts and re-checked at every start. This is a
  safety guardrail, not legal advice: a wrong or stale manifest can still
  misclassify an item, and the operator remains responsible for the licence and
  access terms.

## Residual risks

No system can be guaranteed 100% secure. The current known residual risks are:

- Arca speaks plain HTTP. On a LAN, traffic can be read or modified unless it is
  behind a TLS-terminating reverse proxy.
- The admin token is kept in browser `sessionStorage`. A successful script
  injection in the Arca origin could read it; the CSP and the nonce-based UI
  reduce that surface but do not make it impossible.
- The `?token=` form of the runner token can leak through browser history,
  proxy logs and copied links. Use the `Authorization` header for scripts.
- Dependency advisory triage (RustSec/cargo-audit 0.23.0, 1691 advisories,
  2026-12-24; `cargo deny --locked check` passes):
  - RUSTSEC-2023-0071 (rsa 0.9.10 Marvin timing sidechannel) was **fixed** by
    upgrading `rsa` to 0.10.0 and adapting the trust signing/verification code.
  - `ringbuf 0.4.8` carries RUSTSEC-2026-0293 (double-free/use-after-free when a
    consumed element's `Drop` panics). It is used through `librqbit-utp 0.7.0`
    (the latest release, which requires `ringbuf ^0.4.7`) with `u8` elements,
    whose `Drop` cannot panic, so the vulnerable path is not reachable here.
    `deny.toml` records owner role, evidence and expiry `2027-03-24`; remove the
    exception once a fixed `librqbit-utp` release is available.
  - `chrono 0.4.46` is unmaintained (RUSTSEC-2026-0543) with no fixed upgrade;
    the dependency predates the sharing stack and migration to jiff/time is
    tracked separately. `deny.toml` records owner role, evidence and expiry
    `2027-03-24`.
- Sharing has process-wide in-process bounds (`global_max_connections` and
  `global_connection_rate_per_sec`) across all sessions and metadata downloads,
  in addition to per-session limits. The HTTP public/admin planes have no
  process-wide request rate limiter: a trusted-LAN deployment is assumed; do
  not expose Arca directly to the Internet and use the reverse-proxy/firewall
  exposure contract for any non-loopback/wide deployment.
- BitTorrent MSE/PE encryption obfuscates traffic but does not authenticate
  peers. The info hash acts as the swarm capability.
- Release artifacts carry SHA-256 checksums but are not signed with a maintainer
  key. A compromise of the GitHub account or the release workflow could replace
  both an asset and its checksum. Protected `main`, SHA-pinned CI actions, a
  draft review and a second maintainer reduce but do not eliminate this risk.
  Every action in `.github/workflows/` is pinned to a full commit SHA with the
  human-readable version in a trailing comment; a test fails when a tag or
  branch is used.
- The Linux installer verifies a downloaded binary against the release
  `.sha256` file. If `ARCA_SHA256` is not supplied for a local binary, the
  installer trusts the local file; build from a reviewed checkout.
- Real Raspberry Pi hardware validation, power-loss testing and restore testing
  are release gates in `RELEASE.md`. Until the release issue records them, a
  Raspberry Pi deployment is packaging-supported but not hardware-validated;
  keep tested backups.

## Out of scope

- Denial of service from an administrator who can already write the
  configuration.
- Attacks that require an already-compromised host or administrator token.
- Vulnerabilities in third-party model files served as opaque bytes.
- Executing pickle-based checkpoints (`.pt`, `.pth`, `.bin`, `.pkl`, `.pickle`,
  `.ckpt`, `.joblib`, `.npy`, `.npz`) outside Arca. Arca warns when it serves
  such files but never deserializes them itself; hashes prove integrity, not
  safety. Use `safetensors` and trusted sources where possible.

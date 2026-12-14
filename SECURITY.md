# Security policy

## Supported versions

Arca is pre-1.0. Security fixes land on the latest release line.

| Version | Supported |
| --- | --- |
| 0.2.x | Yes |
| Earlier | No |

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
  access. When no admin token is configured, admin routes are available only
  from loopback.
- **Tokens.** The runner token is optional. It is accepted as
  `Authorization: Bearer ...` or `?token=...`. Tokens are compared exactly and
  are never logged.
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
- Terminate TLS in a reverse proxy. Arca itself speaks plain HTTP.
- Run the process as a dedicated user with read access to the volumes and write
  access only to the configuration directory.
- Back up `config/` and the manifests before migrations.
- Torrent sharing is not implemented. When it arrives it will be opt-in,
  per-item and LAN-first.

## Out of scope

- Denial of service from an administrator who can already write the
  configuration.
- Attacks that require an already-compromised host or administrator token.
- Vulnerabilities in third-party model files served as opaque bytes.
# Changelog

All notable changes to Arca are documented here. The project uses semantic
versioning.

> **Historical note (2026-12-24).** This changelog is kept as the project record.
> GitHub releases, assets and tags before 0.7.0 were withdrawn; pre-0.7.0
> binaries are no longer distributed. 0.7.0 is the latest published release
> before 0.7.1.

## 0.7.1 - 2026-12-24

### Changed

- **Repository move.** The project moved from `BitMakerMan/ARCA` to
  `arca-localhub/ARCA`. Documentation, the Linux installer default, the systemd
  unit and the update-check target now use the new repository and site
  addresses. No functional changes.

### Fixed

- **Update check after the move.** 0.7.0 hardcodes the old repository address,
  so its update check can fail or report a stale result after the transfer.
  0.7.1 uses `arca-localhub/ARCA`. Because 0.7.0 cannot be relied on to find the
  new release, install 0.7.1 manually, verify its checksum and restart the
  service; later upgrade checks work again.

The 0.7.0 release, its tag and its assets are unchanged.

## Unreleased — trust-layer hardening (Sessions 001–007)

### Security

- **Launch gate hardened and tested**: default `sharing.enabled = false` and
  `trust.mode = "local_only"`, inert startup, and config + runtime rejection of
  wide/public DNS-seed/DHT discovery while the gate is closed; explicit
  static/private LAN peers remain the pilot path. Negative tests cover inert
  startup and blocked start/metadata paths.
- **Global sharing bounds**: additive `sharing.global_max_connections` (default
  `128`) and `sharing.global_connection_rate_per_sec` (default `64`) cap
  concurrent connections and connection attempts/accepts across all sessions
  and metadata downloads in the process; per-session limits stay intact.
- **Exposure posture**: plain-HTTP/trusted-LAN remains the default; the
  mandatory reverse-proxy/firewall contract for any non-loopback or wide
  exposure is documented in `docs/SHARING.md` and `SECURITY.md`, with an
  `exposure` summary in admin sharing status.
- **Dependency advisory triage** (`cargo-audit 0.23.0`, RustSec advisory database
  1691 advisories, 2026-12-24): RUSTSEC-2023-0071 in `rsa 0.9.10` is fixed by
  upgrading to `rsa 0.10.0`; `RUSTSEC-2026-0293` (`ringbuf 0.4.8` via
  `librqbit-utp 0.7.0`) and the unmaintained `chrono 0.4.46` warning remain
  time-boxed accepted risks in `deny.toml` with owner/evidence/expiry
  `2027-03-24`. `cargo deny --locked check` passes.

### Added

- **Per-item trust status and admin controls**: additive unified states
  (`unsigned`, `unverified`, `verified`, `revoked`, `retired`, `tampered`,
  `quarantined`) with publisher key id, content root and live `checked_at`
  timestamp (not persisted; `signed_at`/`blocked_at` are persisted). Exposed in
  `trust verify`/`inspect`, `verify --hash`, `arcad info`, `GET /api/items/{id}`,
  `GET /api/admin/trust` (admin sees all items and counts), and the web UI
  (item detail trust panel plus admin Overview/Sharing trust summaries and
  controls, EN/IT). Added audited admin `POST /api/admin/trust/verify` and
  `POST /api/admin/trust/sign` (sign verifies files/content root and writes only
  the sidecar, never lock/manifest; private keys are never returned). Sharing
  remains experimental/off by default; hash integrity is never labelled
  verified. Release-gate evidence and the staged D39 decision are recorded in
  `specs/trust-layer/release-gate.md`: `lan_trusted` static/private LAN pilot
  opened; strict/wide release support stays closed pending named gates.
- **RSA-4096 release-plan wording and docs sweep**: `RELEASE.md` Phase 2 now
  names RSA-4096 RSA-PSS/SHA-256 (D5/D25) instead of Ed25519 and honestly tracks
  remaining release conditions; updated `README.md`, `SECURITY.md`,
  `docs/{SHARING,DISCOVERY,CONFIGURATION,CLI,API}.md` and release notes for the
  implemented trust layer, timestamps, controls, residual risks and no
  external-audit claim.
- **Session-gated DHT announce**: live discovery now passes a session-aware
  announce input instead of lookup-only mode. Only seed sessions with an
  allowed verified trust decision, explicit `sharing.mode = "wide"` plus
  `trust.mode = "strict"`, and an effective bound listener port announce;
  download-only sessions, startup, metadata lookups, `lan`, missing/zero ports
  and unsigned/untrusted/unverified/quarantined/trust-denied items never
  announce. Additive `sharing.discovery.dht.announce_interval_secs` (default
  `900`, clamped `60..=86400`) bounds announce frequency; decisions are counted
  and debug-logged with static reason labels only.
- **Seed operator readiness contract**: documented the authoritative-DNS
  `A`/`AAAA`/TXT `v1`, TTL/rotation, liveness, global/private scope, privacy,
  client configuration, failure fallback and PEX ordering contract for seed
  operators in `docs/DISCOVERY.md`/`docs/SHARING.md`. No seed server, crawler
  or hosting implementation was added; production seed work remains a separate
  future spec.
- **Counts-only discovery observability**: admin sharing status JSON now exposes
  the shared cumulative `discovery` snapshot and `global_limits`;
  `GET /api/admin/sharing/metrics` grew from 12 to 26 fixed, whitelisted
  count-only signals covering discovery lookups/endpoints/failures/timeouts/
  fallbacks/caps/PEX/announce/duration and global connection bounds. No peer
  addresses, item ids, hashes or secrets; 100-series cap retained.

## 0.7.0 - 2026-12-24

### Added

- **Read-only OCI `/v2` endpoint**: complete Ollama bundles are served to stock
  OCI clients for the current release. `GET /v2/` is anonymous; manifest
  `GET`/`HEAD` by tag or digest returns the exact archived bytes with
  `Docker-Content-Digest`, and blob `GET`/`HEAD` supports `Range`/`206` and only
  files referenced by the manifest. A configured runner token still protects
  manifests and blobs. Ollama 0.40.25 has no documented static-token option, so
  token-protected instances need `arcad runner pull` or a reverse proxy. Verified
  with `ollama pull --insecure` and `qwen2.5-coder:1.5b`; see `docs/OCI.md`.
- **Runner pull client**: `arcad runner pull arca://<item>[:<tag>]` materializes
  an archived Ollama bundle in a local Ollama store. The client reads the public
  read-only API, verifies the exact manifest and every config/layer SHA-256
  against the lock, writes blobs first and the manifest last, reuses blobs that
  are already present and resumes a partial blob with a `Range` request.
  `--dry-run` prints the plan without writing, `--json` prints a
  machine-readable report, `--verify` re-hashes existing blobs and
  `--models-dir`/`--name`/`--tag` control the destination. Only the current
  release is pullable. See `docs/RUNNER.md` and the recorded test in
  `docs/VALIDATION.md`.
- **Manual update check**: the admin console asks the server for the latest
  published GitHub release, compares it semantically with the running `arcad`,
  and shows an admin-only banner plus an **Updates** card under
  **Settings > Advanced** when a newer version exists. The card links to the release page, the archive for the
  running platform, its SHA-256 sidecar and `SHA256SUMS`, and documents the
  manual upgrade steps. Results are cached for 24 hours in `state/update.json`
  with ETag support; an offline check keeps the last known result. Arca does not
  download, replace or run the binary: release assets are checksummed but
  unsigned.

### Fixed

- **Archived file responses**: every route that serves archived bytes now applies
  the sandbox CSP in `serve_item_path()`, including the Hugging Face-compatible
  `/{repo}/resolve/...` and `/datasets/{repo}/resolve/...` forms. GET, HEAD and
  Range keep their status, bytes and headers for HTML, SVG and PDF.
- **Italian singular status**: one completed item shows "Completato"; the plural
  filter label stays "Completi".

### Security

- **Pinned CI actions**: every step in `.github/workflows/` uses a full commit
  SHA with the version in a comment, and a regression test rejects tags or
  branches.

## 0.6.0 WIP re-release - 2026-12-24

Rebuild of the withdrawn 0.6.0 release from `main` at `91ca232`. The `v0.6.0`
tag and all assets were replaced; manifest, lock and job formats are unchanged.

### Added

- **Git ZIP export**: complete `kind = "git"` items expose `GET /zip/{id}` and a
  **ZIP** action on the catalog card and detail panel. The archive is built from
  the lock's file list, each member is checked against the locked size, and it
  is cached under `state/zips/<id>/<revision>.zip`. Other item kinds keep
  file-by-file downloads.
- **Read PDFs in place**: PDF files are served with
  `Content-Disposition: inline` and open in the browser viewer from the file
  list, without a save dialog or a copy in the downloads folder.
- **Search descriptions and topics**: catalog search now accepts multiple words
  (all must match), ignores accents, and covers the item kind, revision and
  published documentation hardware in addition to the existing summary,
  description, tags, highlights and use cases. Search remains client-side over
  the catalog metadata; it does not read archive file contents.
- **WIP status**: a persistent banner and README/RELEASE warnings mark Arca as
  work in progress. The Sharing tab and documentation mark peer-to-peer
  sharing as experimental and ask operators to keep it off until further
  notice; sharing remains disabled by default.
- **Documentation in the catalog**: published documentation now enriches
  catalog cards and the item detail panel with summary, description, tags, a
  language badge, highlights, use cases, hardware and warnings. The catalog and
  item endpoints accept `lang`, expose only compact metadata and keep the full
  markdown card on `/api/docs/{id}`. Documentation fields participate in search,
  and switching the interface language reloads the catalog.

### Fixed

- **Documentation with reasoning models**: when the provider catalog marks a
  model with the `reasoning` capability, chat requests set
  `reasoning_effort: "none"`. Ollama ignores `think: false` on its
  OpenAI-compatible endpoint, so hidden reasoning could consume the whole
  `max_tokens` budget and return empty content. Plain and unknown models keep
  the previous request body.
- **Live catalog**: catalog cards and completion status refresh automatically
  while the catalog is visible, including when a download, import or
  documentation job finishes. Polls are skipped when the page is hidden and the
  DOM is not replaced when the server data is unchanged, so filters, search and
  scroll keep working. A failed or external manifest change no longer needs a
  manual refresh.
- **Documentation language badge**: a card shown in the other published
  language is labelled `fallback`, making it clear why it does not change with
  the interface language. While the language-specific catalog is loading, cards
  and the detail panel hide metadata written for the previous language instead
  of showing a wrong badge for a moment. The admin caption now describes the
  actual fallback order instead of claiming that every reader gets English.
- **Documentation fields from small models**: optional fields returned as
  `null` (`category`, `role`, `family`, `hardware` and list fields) are treated
  as missing instead of invalidating the whole card. `summary` and
  `description` stay strict, so an empty narrative is still retried.
- **Partial documentation jobs**: a job that generates some proposals and hits
  per-item errors stays `Done` but reports both counts instead of hiding the
  errors.
- **Job follow-up**: retrying a job now returns the newly queued job in the
  action response, so clients can follow its progress instead of the finished
  source job.
- **Download refresh**: a complete item can be refreshed from the admin job API
  with `params.update`, matching the documented option and the CLI. The
  already-complete guard now accepts `force` or `update`.
- **Job logs and progress**: index, source-scan and documentation jobs write
  their own log file. Documentation jobs report per-language progress and stop
  at the next variant boundary after a pause or cancel.
- **Live engine reserve**: plan previews, manifest summaries, the CLI plan and
  queued download jobs now read `reserve_gb` from the live control document.
  Changing Settings > Download engine takes effect immediately instead of
  showing the startup reserve in previews while jobs used the new value.
- **Documentation fallback**: when the selected provider fails, docs generation
  tries the task fallback list, then every other enabled provider; context
  length errors retry with smaller fact packs first. The Docs tab now tracks the
  latest job and shows queued, running, paused, completed and failed states.
- **Ollama context**: the effective `serving_context_length` reported by
  `ollama show` is used instead of the architectural maximum.
- **Licence evidence for sharing**: downloads keep the model-card licence,
  gated flag and archived README/licence/notice files in the lock. The sharing
  policy falls back to those facts when the manifest has no licence, cannot be
  un-gated by the manifest, and blocks wide-mode seeding when no documentation
  is archived. The catalog and Sharing table show the licence source and files.

## 0.6.0 - 2026-12-20 (withdrawn)

These notes describe the original publication. Its assets were withdrawn and
rebuilt on 2026-12-24; see the WIP re-release section above.

Configuration moves into one **Settings** area in the admin console. Secrets are
write-only, the CLI and console share one engine/Hugging Face configuration, and
rare settings stay visible in an Advanced section. Manifest, lock, job and public
wire contracts do not change.

### Added

- **Settings area**: Access & security, Hugging Face, Download engine, AI
  providers, Sharing, Documentation and Advanced, replacing the Engines
  configuration tab. **Sharing** remains the live-session view and **Engines**
  links land on AI providers.
- **Access & security**: edit `bind`, the runner token and the admin token with
  full TOML validation, a timestamped backup, a base SHA-256 guard and an atomic
  replace. Non-loopback binds require an admin token. Recovery stays file/CLI
  based.
- **Hugging Face access**: endpoint, token and token variable in
  `state/control.json`, a connection test that resolves a public repo, and a
  read-only source indicator. Tokens are masked as `***` in every response.
- **Structured sharing**: common `[sharing]` keys in a form; the raw block,
  discovery and reachability remain under Advanced with the same backup and hash
  guard.
- **Setup checklist** on Overview: volume, optional Hugging Face token,
  engine/provider, optional sharing and first import.
- **Advanced**: refresh interval, cache path, redacted `arca.toml`, recent
  backups and the raw sharing editor.

### Changed

- The CLI reads `state/control.json` for download jobs, reserve and Hugging Face
  endpoint/token unless explicit flags override them. Admin plan previews use the
  same endpoint and token.
- Engine defaults come from `arca.toml` on first console start instead of fixed
  values.
- Provider, task, documentation and engine saves preserve settings owned by
  other pages.
- The admin tabs replace Engines with Settings; English and Italian strings
  cover the new pages.

## 0.5.0 - 2026-12-20

The admin console now follows the archive workflow. **Volumes** becomes a
capacity and composition view with management actions, sources and scans move
into **Import**, and **Jobs** gains a status filter. The manifest, lock and
public wire contracts do not change.

### Added

- **Workflow navigation**: the admin tabs are ordered as Overview → Volumes →
  Add & download → Import → Plan & operations → Jobs, then Sharing, Engines and
  Manifest editor, with Docs & proposals as the reference section. The old
  `sources` tab is folded into **Import**, so local material is discovered and
  imported in one place.
- **Volume analytics**: every volume reports the logical size of complete items,
  the planned size of incomplete items, and a per-kind split. The UI renders
  storage totals from the index, a global composition doughnut, a stacked
  capacity bar and a per-volume doughnut with a legend. Volumes that share a
  filesystem report their own capacity instead of being summed.
- **Volume management**: detail dialog with capacity, composition and largest
  items, plus actions to browse the volume in the public catalog, plan for it,
  add an item, or switch between writable and read-only. Every configuration
  change still asks for confirmation and a restart.
- **Catalog volume filter**: the public catalog can be filtered by volume, and
  each volume card opens the matching items.
- **Job status filter**: All, Running, Queued, Paused, Done, Failed and
  Cancelled, each with a live count and a dedicated empty state.

### Changed

- Sources, source management and the read-only local scan now live in
  **Import**, linked from the import preview and the overview shortcuts.
- The admin overview exposes the workflow directly and links to every new
  surface.
- English and Italian strings cover the new navigation, charts, dialogs and
  filters.

### Tests

- New unit test for volume aggregates: complete and planned bytes, items and
  per-kind totals.

## 0.4.0 - 2026-12-20

A safer admin experience: a global sharing switch, volume management from the
console, a review-first Add & download flow, and consistent confirmation and
toast feedback. The manifest, lock and public wire contracts do not change.
Sharing state moves to schema 2 and starts **off** after an upgrade.

### Added

- **Global sharing switch**: a persisted master permission in
  `state/sharing.json` (schema 2), off by default. It gates starting and
  resuming sessions, magnet metadata fetches, discovery, reachability probes and
  session start-up races. Turning it off persists first, stops live sessions with
  a bounded wait and preserves opt-ins and resumable partial data. The header
  shows a **P2P** chip only while it is on. `arcad share on` and `arcad share
  off` persist the switch for scripts and foreground runs;
  `POST /api/admin/sharing/master` applies it to the running server.
- **Fail-closed migration**: a schema 1 state file keeps its item opt-ins but
  upgrades with the master switch off. Running sessions are not resumed by the
  upgrade; an operator must turn sharing on again.
- **Volume management**: the **Volumes & sources** tab lists every configured
  volume with availability, manifest, item counts and free space. **Add volume**
  browses the disk, runs a read-only check, then appends a validated
  `[[volumes]]` block. New volumes are created writable with an empty
  `manifest.json` and `00_meta`; adopted archives start read-only. Writes use a
  base SHA-256 guard, a timestamped backup and an atomic replace. A styled
  restart prompt and banner explain that the running `arcad` keeps its previous
  configuration.
- **Read-only toggle**: switch a volume between writable and read-only from its
  card. The change edits only that `[[volumes]]` block, keeps other configuration
  text and comments, and still requires a restart.
- **Availability guards**: planning, manifest preview/apply and download start
  refuse a configured root that is not a directory instead of treating it as an
  empty archive.
- **Review-first Add & download**: deterministic item id from the repository
  tail, deterministic target from kind and category, category dropdown with a
  custom option, explicit replacement confirmation when the id already exists,
  and clearer inspect/review outcomes. No LLM is involved in naming or placement.
- **Admin UX cleanup**: ten consolidated tabs, every native `confirm()` replaced
  by the styled dialog (async callers now await it), success and error feedback
  through toasts, a merged restart banner, and Italian coverage for the new
  volume, sharing and review strings.
- **Tests**: volume check/add/adopt/read-only and hash guards; sharing schema 2,
  master independence, fail-closed migration, gating and kill-switch behaviour;
  manifest replace confirmation; unavailable-root guards; and browser checks for
  the master switch, P2P chip, add-volume dialog, restart prompt, read-only
  toggle, deterministic targets and the Italian audit.

### Changed

- `POST /api/admin/manifest/apply` returns `409 replace_required` when an upsert
  would replace an existing item and `confirm_replace` is not set.
- `GET /api/admin/sharing/status` reports `master_enabled`, `config_enabled` and
  `sessions_active`; `enabled` now mirrors the master switch.
- Volume and configuration changes are never hot-reloaded. The response reports
  `restart_required: true`, and the console asks whether to restart now or later.
- The vendored web assets remain compiled into `arcad`; no runtime or build step
  was added.

### Fixed

- Composed strings that mixed English and Italian in the Plan & operations,
  Download and volume dialogs are translated, including counted rows and the
  verify button.
- Confirmation handlers no longer race the dialog: download, import, sharing and
  documentation actions wait for the answer before continuing.

## 0.3.0 - 2026-12-20

Bilingual Italian/English interface and generated documentation, completed
sharing administration, and a guided **Add & download** flow. The manifest and
lock contracts do not change. The public documentation route gains an
optional language query and an additive response envelope; English-only archives
remain valid and readable.

### Added

- **Add & download wizard**: the admin console accepts a Hugging Face model or
  dataset link (or an `org/model` shorthand, `/tree/<revision>`, `hf.co` links)
  or a git remote, normalises it, inspects the commit, licence, gated flag and
  size, shows the manifest diff and budget impact, then applies the change and
  optionally queues a normal download job. Read-only volumes disable the apply
  step. The existing JSON manifest editor remains for bulk imports, and the
  wizard uses the same manifest, lock, hash, budget, licence, backup and audit
  paths. The manifest form also normalises pasted repository URLs.
- **Sharing configuration editor**: the Sharing tab edits the raw `[sharing]`
  TOML block, validates the complete candidate with the startup loader, keeps
  comments and unrelated sections, writes a timestamped backup, preserves the
  configuration and backup file permissions, replaces the file after validation
  and guards the save with the file SHA-256. A restart applies the change.
- **Sharing download and per-item actions**: fetch metadata from a magnet link
  or info hash and start a download session from the UI; per-item **Backfill**;
  persisted **paused** state that survives the session leaving the live list
  and an `arcad` restart; live peer and endpoint detail (bounded), shown in a
  new session detail column.
- **Interface language switch**: English and Italian in the public interface and
  the admin console, with English as the default. The reader's choice is stored
  in the browser and applied to the document title, description, dates and
  numbers. The translation catalog is compiled into `arcad`; no translation
  service, external runtime or CDN is used.
- **Bilingual documentation pipeline**: English and Italian variants are
  generated from the same deterministic fact pack, stored as separate proposals
  and approved independently. The fact pack contains no wall-clock field, so
  numbers, hashes, licences and provenance are identical across languages.
- **Per-language admin workflow**: choose the languages per manual generation,
  show published, pending, stale and missing variants per item, open each
  variant, and configure the languages used by automatic documentation.
- **Language-aware reader API**: `GET /api/docs/{id}?lang=en|it` returns the
  served variant in `lang`, the request in `lang_requested`, `lang_fallback`
  when the requested variant is unavailable, and `available_langs`. Readers try
  the requested language, then English, then any other published variant.
- **Compatible storage**: English keeps `docs.json` / `docs.md`; other languages
  use `docs.<lang>.json` / `docs.<lang>.md`. A document without a `lang` field is
  treated as English. The docs job accepts `params.langs`, and
  `/api/admin/docs/generate` accepts `langs` or a single `lang`.
- **Tests**: language aliases, deduplication, legacy proposal compatibility,
  localized Markdown labels, reader fallback, English-only archives, per-language
  admin status, and fact-pack determinism; sharing settings extraction,
  validation, backup and stale-hash conflicts; paused-state persistence; and
  browser checks for the wizard, sharing panels, language switch and mobile
  layout.

### Fixed

- **Listener release after a sharing session**: stopping a session now cancels
  the uTP dispatcher and waits for the accept task to drop, so TCP and uTP
  listeners are released before the stop is reported complete. A following
  session can bind `sharing.listen` without restarting `arcad`. A regression
  test drops a transport and rebinds the same UDP port.

## 0.2.6 - 2026-12-19

Sharing hardening for the delivered swarm stack, plus Linux and Raspberry Pi
systemd packaging: fuzzing, a pinned external client matrix, bounded soak/scale
evidence, crash/restart recovery, security review, an operator metrics surface,
an installer, a hardened unit and release automation. There is no manifest
schema change, no public-plane route change and no new protocol feature. The
bilingual interface remains planned for 0.3.0.

### Added

- **License and redistribution guardrails**: `share enable` and the admin route
  evaluate the manifest `license`, `gated` and `redistributable` fields before
  opting in. Items marked `redistributable = false` are blocked, gated,
  conditional, unknown or undeclared items require a fingerprinted per-item
  acknowledgement on a LAN and are blocked in wide mode, and seeding re-checks
  the policy at every start. Download-only opt-in stays allowed; the gate is
  re-applied whenever the item may seed. `--accept-license-risk` records the
  acknowledgement in `state/sharing.json` without a schema change. Admin
  responses use structured `409 license_ack_required` and `409 sharing_blocked`
  errors, the web console confirms and retries, and pickle-based formats produce
  advisory warnings. See `docs/SHARING.md`.
- **Admin OpenMetrics endpoint**: `GET /api/admin/sharing/metrics` exports a
  fixed 12-signal, counts-only OpenMetrics document with bounded labels and a
  100-series cap. See `docs/SHARING.md`.
- **Fuzz harnesses**: five cargo-fuzz targets cover the v1 wire,
  bencode/`ut_metadata`, UPnP XML/SOAP, NAT-PMP/PCP and path normalization, with
  a bounded PR job and a longer nightly run.
- **Pinned interop matrix**: qBittorrent and Transmission images are pinned by
  digest and exercised across tcp/uTP, encryption modes, metadata exchange and
  NAT/reachability; the required matrix is 16/16.
- **Bounded soak/scale harness**: a recorded 30-minute run on the hardening
  line at ~128 connections and 16 sessions held the RSS, FD, CPU and growth
  ceilings; 0.2.6 repeats the shorter soak smoke in CI.
- **Crash/restart harness**: six canonical kill points verify mapping cleanup,
  lock-last completion, bitmap/partial resume, file/piece verification and path
  safety.
- **Release evidence**: `specs/sharing-hardening/release-gate.md` assembles the
  parser, interop, soak, crash, security, observability and docs gates.
- **Linux and Raspberry Pi packaging**: `packaging/linux/install.sh` and
  `uninstall.sh`, a hardened `arcad.service` unit, an absolute-path
  configuration example, and `docs/INSTALL-LINUX.md` covering ext4, `nofail`,
  the mount guard, LAN/TLS exposure, upgrades, backups and uninstall.
- **Release workflow**: tag-driven CI builds for Linux x86_64, Linux aarch64
  and Windows x86_64, an installer bundle, per-asset SHA-256 files, a combined
  `SHA256SUMS`, and a draft GitHub release for two-person review. Linux builds
  are checked against a glibc 2.36 ceiling so Debian 12 and Raspberry Pi OS
  Bookworm stay supported, and the x86_64 job builds on Ubuntu 22.04 rather
  than linking against a newer glibc.
- **Release plan**: `RELEASE.md` defines the Arca Local, Trust, Share and Public
  phases, gates, test matrix, risk register and sign-off checklist.
- **aarch64 CI check**: pull requests cross-build the Raspberry Pi target,
  verify the resulting ELF architecture, and run `--version` on a native arm64
  runner.
- **Platform support matrix**: `docs/PLATFORMS.md` defines the supported
  Windows, Linux and Raspberry Pi combinations, the status and evidence for
  each, the single-version/single-branch policy and the requirements for adding
  a platform.
- **Windows packaging notes**: `packaging/windows/README.md` documents the
  portable executable as the supported Windows path and the requirements for a
  future service installer.
- **Validation record**: `docs/VALIDATION.md` records the 2026-12-19 checks on
  Windows 11, Ubuntu 24.04.1 under WSL2, the installer lifecycle, the aarch64 CI
  build and the sharing stack, including the Raspberry Pi hardware, power-loss,
  restore and long-soak gaps that remain open.
- **Sharing CLI reference**: `docs/CLI.md` documents every `share` subcommand,
  `--accept-license-risk`, and the boundary between download-only opt-in and
  seeding.

### Changed

- `arcad share enable` accepts `--accept-license-risk`; the admin enable body
  accepts `accept_license_risk`. Sharing status now reports the licence, gated
  and redistribution facts plus warnings for opted-in items.
- `build.ps1` now uses `cargo build --locked`, matching `build.sh` and the
  committed `Cargo.lock`.
- `README.md`, `PLAN.md`, `docs/PLATFORMS.md`, `docs/INSTALL-LINUX.md`,
  `docs/CONFIGURATION.md`, `docs/RELEASE-NOTES.md` and the Windows packaging
  notes now share the same validation date and distinguish packaging support
  from physical Raspberry Pi validation.

### Fixed

- Reject bencode integer and string-length tokens that would overflow the
  dependency parser, with regression tests for the retained fuzz repros.
- Clear both scheduler and peer in-flight requests after a piece verifies, so
  multi-piece downloads no longer fail after the first piece.
- Wait for session and reachability cleanup on foreground shutdown, and handle
  SIGTERM like Ctrl+C on Unix, so a stop does not leave a port mapping behind.

### Security

- Add a per-response nonce-based Content Security Policy, baseline security
  headers and a CSP sandbox for archived files, so an archived HTML or SVG
  document cannot execute script in the Arca origin.
- Reject tokenless admin requests whose `Host` is not loopback, closing the
  DNS-rebinding gap on the local admin console.
- Compare runner and admin tokens in constant time, including the query-string
  token form.
- Harden archive path validation against Windows alternate data streams,
  reserved device names (including superscript forms), trailing dots/spaces and
  control characters.
- Enforce `unsafe_code` denial in the library and binary; the only exception is
  the two Win32 console code-page calls on Windows.
- Pin GitHub Actions by commit SHA and pin `cargo-fuzz` in CI, reducing the
  supply-chain surface of the release and fuzz jobs.

### Known limitations

- The foreground CLI does not export live per-session request-queue depth. The
  soak gate bounds request pressure at the synthetic peer and records this as an
  accepted risk.
- Admin status JSON retains item/session ids and optional external reachability
  endpoint addresses for operator display. The metrics endpoint does not.
- The interop matrix runs on Linux with Docker; Windows behaviour is covered by
  the unit/CI matrix, not by the containerized clients.
- qBittorrent with client-forced encryption was observed to stall against Arca
  `require` in an exploratory run. It is outside the 16 required cells, where
  the Arca encryption mode is the required axis.
- A Windows service installer and Docker images remain out of scope. The
  portable executable is the only supported Windows path; the future service
  requirements are in `packaging/windows/README.md`.
- Real Raspberry Pi hardware validation with a 10 TB HDD, a power-loss test and
  a restore test is a release gate in `RELEASE.md`, not a completed claim. The
  installer and unit are tested on Linux x86_64 and the aarch64 binary is
  cross-built in CI.
- Sharing with untrusted peers is not supported until the Trust layer lands.
  The runtime is opt-in, per-item and disabled by default.

## 0.2.5 - 2026-12-15

### Added

- **Browse for local paths**: the Local scan path and the Add source path have
  a Browse button that reuses the folder browser; the scan keeps the chosen
  folder in the field.

### Fixed

- A manifest item whose folder exists but contains no files is no longer
  importable: the console shows it as `empty` instead of queueing a job that
  fails during hashing. Items without a lock are still importable when the
  folder has files.

## 0.2.4 - 2026-12-15

Bulk import from a read-only folder scan, with inherited provenance.

### Added

- **Bulk import from Sources**: a scan now lists every item in an Arca archive
  (kind, repository, target, revision, lock, folder present) and every model,
  dataset, or git folder found on disk. Checkboxes, select all, volume, and mode
  queue one verified import job per item instead of importing one folder at a
  time. Items without a repository are imported as manual drafts.
- **Provenance inheritance**: importing a folder that sits inside another Arca
  archive reads that archive's manifest and lock. The new lock inherits `repo`
  when no explicit repository is given, plus `commit` and `revision`; the
  preview, CLI, and UI show the inherited values.

### Fixed

- The admin console did not poll the Sources tab, so a finished scan never
  appeared until another tab was opened.
- Windows extended paths (`\\?\C:\...`) are shown without the prefix and no
  longer break same-volume detection, so hardlink is suggested correctly.
- On a same-volume scan the mode now defaults to `hardlink`; `move` remains the
  fallback for another volume.
- A folder deeper than the scan limit no longer aborts the whole scan: only that
  branch is skipped and the siblings are still visited.
- The scan defaults to depth 12, keeps polling the Sources tab while a job runs,
  shows a failure toast, and states when only the largest 120 folders are shown.

## 0.2.3 - 2026-12-14

Live progress for model tests.

### Added

- **Live test progress**: the Test buttons in Engines now show the tested model,
  an indeterminate progress bar, the elapsed time, and a phase line while the
  runner loads the model or runs the completion. The hint explains that the
  runner does not expose a load percentage and that a cold model appears in VRAM
  only near the end.

### Changed

- Provider and task tests now wait up to 15 minutes for a cold model load
  instead of timing out after 180 seconds.
- Task tests request between 128 and 512 tokens, so reasoning models have room
  to return the JSON probe.
- Provider tests ignore embedding-only models when they pick a fallback model.

### Fixed

- A provider test that returned no text is reported as reachable with a "no
  text reply" note instead of looking like a failure.
- A task test that replies with invalid JSON is shown as a warning with the
  reason, not as a success.

## 0.2.2 - 2026-12-14

Task-level model tests and clearer provider tests.

### Added

- **Task Test in Engines**: the Test button in each task row now saves the task
  map, runs the configured task model through `/api/admin/tasks/test`, and shows
  the model and latency next to the button. The first call can take time while
  the runner loads the model.

### Changed

- **Provider Test chooses the model Arca uses**: it prefers an enabled task
  model assigned to that provider, then any configured task model, then the
  smallest catalog model. The result names the model that was tested instead of
  only showing the latency.

### Fixed

- The task Test button was rendered without a click handler and did nothing.
- The embedded manual now documents `/api/catalog?full=true`; the previous
  `?full=1` example was rejected by the server.

## 0.2.1 - 2026-12-14

Provider model discovery and selectable task models.

### Added

- **Provider model discovery**: saving, testing, or connecting a provider now
  fetches its model list. An explicit **Refresh models** action is always
  available. Arca reads OpenAI-compatible `/v1/models` metadata and, on local or
  Ollama hosts, the native `/api/tags` and `/api/show` endpoints in parallel.
- **Structured model catalog**: per-model context window, max output, input and
  output modalities, tools, reasoning, JSON, embeddings, parameter size,
  quantization, family, and size when the provider exposes them. The catalog is
  cached in `control.json` with `models_fetched_at` and survives restarts.
- **Model picker in Engines**: task model rows are dropdowns populated from the
  selected provider, with capability badges and metadata under each row.
  Connecting or testing a provider saves the form first. A configured model
  that is missing from the current list stays visible as
  `(not in current list)`.
- `/api/admin/providers/models` returns structured `catalog` entries alongside
  the compatible `models` string array, plus `source`, `fetched_at`, and
  `warnings`.

### Changed

- The Engines form no longer requires typing model IDs by hand for docs, tags,
  or curator. An empty model still means the first model exposed by the
  provider.
- The embedded UI is served with `Cache-Control: no-store` so an upgraded
  executable is not masked by a stale browser cache.

### Fixed

- A failed model refresh leaves the saved configuration and the editor
  consistent, keeps the previous list visible until a successful refresh, and
  restores the Connect button without requiring a reload.

## 0.2.0 - 2026-12-14

Admin console, native engine foundations, and the empty archive.

### Added

- **First start and portable layout**: `init` creates `config\arca.toml` and an
  empty `archivio\manifest.json`; `config\state` is created on the first
  `serve`. If the configuration is missing, most commands create it
  automatically. Three-folder layout: `arcad.exe`, `config\`, `archivio\`.
  Without a subcommand, `arcad.exe` starts the server, creates the empty
  instance if needed, and prints the URL, bind address, volumes, and status to
  the console. If the port is busy it tries the next one; a second instance on
  the same configuration is stopped by the `config\state\server.lock` lock.
- **Self-contained executable**: static CRT included, no Visual C++
  Redistributable and no external runtimes. A single `arcad.exe` in an empty
  folder creates `config\` and `archivio\` and starts with an empty catalog; the
  initial screen offers **Import from your disks** and **Plan models and
  datasets**.
- **Disk browser in import**: in **Import from local archives**, the **Browse…**
  button opens a folder picker with Windows drives (or Linux roots), navigation,
  a manually typed path, and visible files to recognize the model. The import
  still applies to the folder that contains them. The browser and the source
  field show a capped, metadata-only total size (files, bytes, and an
  empty-folder warning), and selecting a source proposes the destination from
  its layout and category; the field remains editable.
- **Shared contracts**: `manifest.json` and lock schema 1 in Rust. The schemas
  remain compatible with legacy archives, which can be adopted without a
  rewrite. Locks accept `selection` and the optional `piece_size` / `pieces`
  fields reserved for future sharing.
- **Native `plan`**: cumulative tier selection, `--only`, `--kind`,
  `--category`, `--include-optional`; complete/missing state, free space,
  reserve, and budget.
- **Native `verify` based on locks**, with multiple `--id` values, `--volume`,
  and `--hash` to recompute SHA-256. Orphan locks not present in the manifest
  are included.
- **Native Hugging Face download engine**: `repo_info`, recursive tree, resolve
  with Range and resume, `Content-Range` validation, retries on transient
  errors, `allow` / `ignore` / `select`, SHA-256 computed during download,
  atomic lock with checksums, selections, and provenance, git clone. Space and
  reserve checks per item; with `--force`, existing files with the wrong size or
  hash are set aside as `.bad-*`.
- **Native engine in the admin console**: `download` and `verify` jobs use
  `engine::download` / `engine::verify` inside Arca, with cooperative pause and
  cancellation, per-file progress, and logs in the same queue. The engine is
  single and integrated: no Python, script, or external runtime.
- **Pattern parity**: globs follow `fnmatch` rules on Windows
  (case-insensitive) and continue to treat `/` as an ordinary character.
- **Planning from the admin console**: **Manifest** tab to add, edit, and retire
  items, with Hugging Face metadata (commit, license, gated), a preview of the
  selected files, a field-by-field diff, JSON import, per-tier budget, target,
  and space checks, automatic backup in `00_meta/backups`, and audit in
  `00_meta/audit.jsonl`. Applying a change requires the manifest hash seen in
  the preview and immediately rebuilds the index.
- **Plan and operations from the admin console**: a **Plan & operations** tab
  previews the same selection as `arcad plan` (tier, kind, category, explicit
  IDs, optional items), shows selected, complete and missing bytes, free space,
  reserve, budget, and per-row status, then queues downloads for planned rows
  or verifications for complete rows. Force re-download, git update, and SHA256
  verification are selectable before queueing.
- **Adoption of existing archives**: `adopt` adds an already populated Arca
  volume without copying or rewriting anything; the volume starts read-only and
  can be enabled later. Downloads and manifest changes are rejected while it
  remains read-only.
- **Local folder import**: `import` adopts in place, copies, moves, or
  hardlinks an already downloaded folder, computes SHA-256 for every file,
  skips content already present in a lock, rejects incomplete downloads, and
  writes the lock only after verification. `--dry-run` shows the plan; `--force`
  quarantines conflicting files as `.bad-*`. `move` renames files and removes
  the source only after size and time checks; on another disk it copies,
  verifies, and then deletes. The **Import** tab exposes the same modes with
  preview and confirmation, and a scan pre-fills the form.
- **Import progress and live queue**: import jobs report the current phase
  (`hashing`, `checking`, `copying`, `linking`, `moving`, `registering`,
  `finalizing`), bytes, and files while they run. SHA-256 and copy report every
  8 MiB; the admin **Import** tab shows the bar and the **Jobs** tab shows a
  live queue that refreshes every 1.5 seconds while work is active. Jobs
  without totals show an indeterminate bar instead of a stalled 0%. Import
  jobs now create their log file and record phase transitions, sampled files,
  and the final summary.
- **Drafts from local scanning**: every candidate folder receives a suggested
  ID, target, and tier, without inventing repository or license and without
  writing anything. Scanning stays read-only and drafts go through human
  review.
- **Native engine tests** with a fake Hugging Face server: complete download,
  resume from `.arca-part`, rejection of a wrong hash without a lock,
  replacement with `--force`, verification of manual items and git repositories.
  Also tested against a real Hugging Face test repository, a file served by the
  Xet backend, and a gated repository without a token.
- **Admin console** separate from the public distribution:
  - multiple LLM providers, with key masking and connection tests;
  - `docs`, `tags`, and `curator` tasks;
  - persistent job queue with start, pause, resume, cancel, logs, and detail;
  - staged proposals, approval and rejection, with no direct writes to the
    archive;
  - public documentation per item and a curation overlay;
  - local source scanning;
  - index rebuild from the UI.
- **Admin security**: dedicated `X-Arca-Admin` token, otherwise loopback only;
  no permissive CORS; same-origin check for write requests.
- **Updated UI**: admin section, empty archive state, job management, proposals,
  providers, and documentation.

### Changed

- The catalog starts from an empty manifest without errors: `index::build`
  treats a missing manifest or missing locks as an empty archive.
- `verify --id` accepts multiple comma-separated IDs and can verify items that
  exist only in locks.
- `info` also reports layout and admin status.
- README rewritten for the "Arca starts empty" flow: plan, validate, download,
  verify, serve on the LAN.
- The Python engine has been retired. The native Rust engine is the only
  engine and the admin queue uses it; Arca does not run Python or external
  download scripts.
- Job `progress` adds `bytes_done` and `bytes_total`. Older `jobs.json` files
  remain compatible because both fields default to 0.

### Fixed

- **Cross-platform target validation**: Windows drive-letter and UNC paths are
  rejected on every platform, including the backslash forms, so a manifest
  target accepted on Linux cannot become absolute when the archive is opened on
  Windows.

### Not finished yet

- Docker/Linux packaging, Windows service installation, bulk archive import,
  Ollama bundle import, multi-location deduplication, and torrent sharing are
  later phases; none is in 0.2.0.
- The remaining work on the engine is operational validation on large real
  models, not missing functionality.

## 0.1.0 - 2026-12-13

First working version of Arca.

- Read-only index built from the archive's `manifest.json` and locks.
- Web interface embedded in the binary: filterable catalog, detail page with
  SHA-256 and Hugging Face commands, volumes, API guide, and token prompt. No
  external assets, no CDN.
- JSON catalog and a local web page with filtering.
- HTTP downloads with Range, ETag, resume, and SHA-256.
- Optional token via `arca.toml` or `ARCA_TOKEN`.
- Multiple volumes in configuration, without JBOD or spanning.
- If the same item appears on more than one volume, the complete copy wins; ties
  go to the first configured volume.
- `serve`, `index`, `verify`, and `info` commands.
- Automatic index refresh every `refresh_secs`, with logging only when the index
  changes.
- Hugging Face compatibility:
  - `GET /api/models/{repo}` and `/api/datasets/{repo}`;
  - `GET /api/models/{repo}/refs`;
  - `GET /api/models/{repo}/tree/{rev}`;
  - `POST /api/models/{repo}/paths-info/{rev}`;
  - `GET /{repo}/resolve/{rev}/{file}`.
- Model and dataset routes are separate: a dataset does not appear under
  `/api/models/` and vice versa.
- Tested with `huggingface_hub` 1.33.0: `model_info`, `list_repo_refs`,
  `list_repo_tree`, `get_paths_info`, `hf_hub_download`, `snapshot_download`,
  and `hf download`.
- Tested with an isolated dataset volume and a large existing model archive.

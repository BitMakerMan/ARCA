# Arca release plan

> [!WARNING]
> Arca is **work in progress** and pre-1.0. Peer-to-peer sharing is
> experimental and must stay disabled until further notice. Treat every
> release as a public preview, not as a production promise.

This document is the release contract for Arca. It defines the phases, the
gates that must pass before publication, the evidence we keep, and the risks we
accept in writing. It is deliberately conservative: a release is a promise to
users that the archive can be trusted, not a demonstration that the code
compiles.

**Publication requires explicit agreement from both maintainers.** A tag, a
draft release or a green CI run is not permission to publish. The final
checklist has two sign-off lines; both must be filled in the release issue.

Arca is pre-1.0. It is an ethical, public-interest project: the code is open,
the archive formats are documented, and anyone may improve it while respecting
the same principles. No security claim in this document means "100% secure".
Residual risks are listed and owned.

## Release phases

The roadmap is deliberately ordered. A later phase does not start because the
previous one is boring; it starts when the previous phase has evidence.

| Phase | Name | Promise to users | Status |
|---|---|---|---|
| 1 | **Arca Local** | One machine can archive, verify and serve models, datasets and software on a Windows PC, a Linux server or a Raspberry Pi. No account, no cloud, no mandatory network. | In progress |
| 2 | **Arca Trust** | Content can be exchanged with verifiable provenance: content roots, signed locks, a trust policy, verification before use and quarantine on failure. | In progress — core trust layer implemented and gated; external audit, Windows CI observation, git hardening review and accepted risks remain |
| 3 | **Arca Share** | Opt-in, per-item sharing between Arca instances, built on the Trust layer. Off by default; no background network activity before opt-in. | Runtime and trust gates exist; experimental/off by default; `lan_trusted` trusted static/private LAN pilot opened, strict/wide not release-supported pending named gate |
| 4 | **Arca Public** | A public, ethical distribution plane with clear governance, licensing and abuse handling. | Not started |

### Phase 1 - Arca Local

Scope:

- Windows portable executable, unchanged as the simplest entry point.
- Linux and Raspberry Pi systemd installation with a dedicated account, a
  hardened unit and a mount guard.
- Local engine: init, import, adopt, plan, download, index, serve, verify, info.
- Read-only public plane and separate admin plane.
- Documentation, backup, upgrade and uninstall paths.

Out of scope for the first release:

- A supported public sharing network.
- Built-in TLS.
- A Windows service installer.
- Docker images.
- A second UI language for the 0.2.6 packaging release. The bilingual interface
  and documentation ship in 0.3.0, the milestone reserved in `PLAN.md`.

Sharing code is present in the tree, but sharing remains **disabled by
default** and is not part of the Phase 1 support promise. The Trust layer is
required before Arca Share is announced as safe to use with untrusted peers.

### Phase 2 - Arca Trust

The Trust layer must provide, at minimum:

- A content root over the canonical file list, using SHA-256 and a documented
  canonicalisation.
- RSA-4096-signed locks (RSA-PSS/SHA-256 with a fixed 32-byte salt), with a
  documented key format, SPKI-derived key id and signature domain separation.
  **Decision reference:** trust-layer D5/D25 (2026-12-24) replaces the earlier
  Ed25519 wording in this plan. Rationale: the operator selected RSA-4096 for
  broad tooling and verification compatibility at the cost of larger keys and
  signatures; signatures are produced only on explicit sign/re-sign actions and
  verified over canonical JSON with explicit domains (`arca.lock.v1`,
  `arca.arcalink.v1`).
- A portable `.arcalink` descriptor for an item, including provenance and the
  content root.
- A trust policy: which keys are trusted for which publishers and purposes.
- Verification **before** sharing or downloading, not after the fact.
- Quarantine for failed verification; no silent re-baseline of a lock.
- Key rotation, revocation and a documented recovery procedure.
- Git hardening: pinned commits, no hook execution, no submodule or LFS
  surprises, and path validation on checkout.
- Tamper tests: modified file, reordered file list, truncated lock, wrong key,
  revoked key, replay of an older signed lock and a malicious path.

This phase is a design and review phase first. Do not ship a signing feature
whose key handling has not been reviewed.

**Status note (trust-layer Session 007, 2026-12-24).** The trust-layer program
implements and tests the content root, canonical JSON, RSA-4096 RSA-PSS/SHA-256
signing, signed sidecars, `.arcalink`, policy modes, verification-before-use
boundaries, quarantine/audit/recovery, key rotation/revocation/retirement,
export/import compatibility, launch-gate negatives, dependency triage and
exposure controls; evidence and the staged D39 decision are recorded in
[`specs/trust-layer/release-gate.md`](specs/trust-layer/release-gate.md). Phase 2
is **not** claimed fully release-supported yet: there is no external security
audit, Windows ACL/CI was not observed here, git hardening (pinned checkout,
hook/submodule/LFS policy) remains outside this program, and accepted risks
(no passphrase/HSM/OS keyring, time-boxed `ringbuf`/`chrono` exceptions) remain
on the register. `lan_trusted` is opened for explicit trusted static/private LAN
pilots; `strict`/wide untrusted-peer support remains closed pending the named
gates in that report.

### Phase 3 - Arca Share

Entry criteria:

- Phase 2 gates pass.
- Sharing is opt-in per item and disabled by default.
- No listener, discovery traffic, DHT lookup or outbound connection occurs
  before an operator enables sharing.
- Only complete, verified items are eligible.
- Original hashes and provenance are preserved; a peer cannot redefine them.
- Bandwidth, connection, session and space limits are enforced.
- Stopping sharing never modifies or deletes archive files.
- A failed verification quarantines the item and tells the operator why.

### Phase 4 - Arca Public

This phase needs a separate governance document before code: who may publish,
how abuse and illegal content are handled, how licenses and gated repositories
are respected, how takedowns work, and how the public plane is funded and
moderated. "Public" does not mean "unmoderated".

## Version numbering

The version for this release is **0.7.0**. It adds the `arcad runner pull`
client for complete Ollama bundles, the read-only OCI `/v2` endpoint, resumed
blob downloads, the manual update check in the admin console, and the archive
response-header and Italian-status fixes. The manifest, lock, job and public wire
contracts are unchanged. The target was selected on 2026-12-24. The crate
version in `Cargo.toml` and `Cargo.lock` and the release tag must match; the
release workflow checks this and refuses a tag that does not.

**Withdrawn pre-0.7.0 releases (2026-12-24).** The earlier GitHub releases and
tags (`v0.2.0` through `v0.6.0`) were withdrawn after 0.7.0 was published.
Pre-0.7.0 binaries are no longer distributed. The audit trail, including the
2026-12-20 0.6.0 re-release and the single 0.6.0 asset replacement, remains in
[CHANGELOG.md](CHANGELOG.md) and [docs/VALIDATION.md](docs/VALIDATION.md). 0.7.0
is the current release and its assets are immutable.

Linux and Raspberry Pi support became official in the 0.2.6 line. 0.7.0 keeps
the manifest, lock and public wire contracts unchanged and remains a pull-only
local registry. The 0.6.0 line consolidated configuration in the admin Settings
area; 0.5.0 reorganized the admin workflow and added volume analytics; 0.4.0
introduced volume management, the global sharing switch and the review-first
**Add & download** flow.

The number and the public timing are product decisions, not packaging details.
Both maintainers must agree before the release issue is opened. Do not tag a
release to "reserve" a number.

## Release model

- `main` is protected. Every change arrives through a pull request.
- One `main` and one project version cover Windows, Linux and Raspberry Pi.
  Platform-specific code lives behind `cfg` gates and in `packaging/`; there are
  no per-platform branches or versions. The matrix and policy are in
  `docs/PLATFORMS.md`.
- A release is built from a commit on protected `main`, never from a feature
  branch or a developer machine.
- The release workflow creates a **draft** GitHub release. A maintainer reviews
  the assets and checksums, then publishes it manually.
- Tags are annotated and signed when the maintainer has a signing key. A tag
  without a signature is allowed only with a recorded reason.
- Release assets are immutable after publication. A bad release is superseded,
  not silently replaced.
- All public text (PRs, commits, issues, release notes) is in English.

## Gate model

Every gate is **pass**, **fail**, or **accepted risk** with an owner, rationale,
evidence and expiry. "Accepted risk" is not a synonym for "ignored". A gate with
an expired accepted risk blocks the release until it is renewed or fixed.

### G0 - Scope and ethics

- The release is within the phase scope above.
- Sharing is off by default and no new network activity starts without opt-in.
- Licenses and gated-repository terms are respected; Arca does not bypass
  access control.
- No dark pattern, telemetry, account requirement or hidden upload.
- The privacy impact of logs, metrics and admin status is documented.
- Both maintainers agree that the release is ready to be seen publicly.

### G1 - Build and supply chain

- `cargo fmt --all -- --check` passes.
- `cargo clippy --locked --all-targets -- -D warnings` passes.
- `cargo test --locked --all-targets` passes on Windows and Linux.
- `cargo deny --locked check` passes; every ignored advisory in `deny.toml`
  has a written reason and an expiry/review date.
- Dependencies are locked by `Cargo.lock`; the release build uses `--locked`.
- Release artifacts are built by CI from the release commit, not uploaded from a
  workstation.
- Every artifact has a SHA-256 checksum published next to it.
- GitHub Actions used by the release workflow are pinned to commit SHAs, or the
  exception is recorded as an accepted risk with an owner.
- The release workflow has `contents: write` only in the job that creates the
  draft release; every other job is read-only.
- No vendoring is introduced.

Current gaps to close or accept before the first release:

- `cargo audit` reports advisories that `cargo deny` currently allows. Record
  them with an expiry and an upstream plan.
- The release artifacts are not yet signed with Sigstore/cosign or minisign.
  SHA-256 plus a draft review is the current integrity story; say so plainly.
- The release workflow depends on the GitHub-hosted runner and Docker for the
  aarch64 cross build. Record the image/tool versions in the release issue.
- The aarch64 smoke test runs on a native arm64 runner, not on a physical Pi.
  Hardware evidence is a separate gate.

Resolved in the packaging change:

- CI and release actions are pinned by commit SHA.
- `cargo-fuzz` is pinned to a version.
- The release workflow uses `contents: write` only in the draft-release job.

### G2 - Local functionality

- Fresh install starts empty and serves the catalog.
- `init`, `adopt`, `import`, `plan`, `download`, `index`, `serve`, `verify` and
  `info` work on the release build.
- Import modes (adopt in place, copy, move, hardlink) are exercised.
- A download resumes after interruption and writes the lock last.
- A lock is not written for incomplete or mismatched content.
- The public plane remains read-only.
- The admin plane requires the admin token when bound beyond loopback.
- The web UI loads with the embedded assets; no Node.js or CDN is required at
  runtime.
- The server refuses a second writer on the same configuration.
- `verify` detects a missing file, a size mismatch and a hash mismatch.

### G3 - Data integrity and recovery

- A restart during a download resumes safely.
- A crash at the documented kill points leaves no half-written lock.
- A power-loss test on the target filesystem leaves ext4 consistent and the
  archive recoverable; the exact test rig and result are recorded.
- The manifest backup and single-writer lock behave as documented.
- A restore from the documented backup set produces a working archive on a
  clean machine.
- No operation silently rewrites a lock or re-baselines hashes.
- `verify --hash` on a representative large item passes after a cold restart.

### G4 - Linux and Raspberry Pi

- The installer passes `bash -n` and runs a dry run with the expected paths.
- A clean Ubuntu/Debian x86_64 install starts the service and passes `/health`.
- An upgrade over an existing install keeps the configuration and archive and
  restarts the service.
- The uninstaller removes the service and binary while preserving the archive.
- The mount guard is tested in both directions: service fails when the mount
  point is absent, starts when it is present.
- The systemd unit passes `systemd-analyze verify`; sandboxing is reviewed and
  `systemd-analyze security` is recorded.
- A real Raspberry Pi 4 (or newer) with 64-bit Raspberry Pi OS and a 10 TB HDD:
  - installs and boots from a clean system;
  - survives a reboot with the disk attached;
  - refuses to start with the disk detached;
  - downloads and verifies a multi-gigabyte item;
  - survives a 72-hour idle/soak period without RSS, FD or disk growth;
  - passes a controlled power-loss test and `fsck`;
  - is monitored with SMART and temperatures during the run.
- The aarch64 artifact is built in CI, and at least a smoke test (`--version`)
  runs on a native arm64 runner; `info` on a fixture and a real Pi run are part
  of the hardware gate.
- The x86_64 artifact is built on Ubuntu 22.04 (glibc 2.35), and the release
  workflow fails if either Linux binary requires glibc above 2.36 (Raspberry Pi
  OS Bookworm and Debian 12). A runner image upgrade cannot silently raise the
  requirement.
- If no physical Pi is available, the release is **not** allowed to claim
  Raspberry Pi hardware validation. The documentation must say so and the gap
  must be an accepted risk with an owner and an expiry.

Packaging evidence recorded on 2026-12-19 (Ubuntu 24.04.1 under WSL2, systemd
255, a loop-mounted ext4 image as the archive disk; the full transcript is in
[docs/VALIDATION.md](docs/VALIDATION.md)):

- `bash -n` and `shellcheck -x` pass for `build.sh`, `install.sh` and
  `uninstall.sh`.
- The dry run renders the expected absolute paths and tokens without writing.
- A clean x86_64 install creates the user, paths, configuration and unit; the
  service becomes active and `/health` responds.
- A second install over the existing instance keeps the configuration and
  restarts the service.
- With the archive unmounted the installer refuses to run, and the installed
  unit reports `ConditionResult=no` and `inactive`; after remounting it becomes
  active again.
- `systemd-analyze verify` reports no unit errors; the
  `systemd-analyze security` score is recorded in `docs/VALIDATION.md`.
- The uninstaller removes the unit and binary while keeping configuration,
  state and archive.
- The release bundle layout and per-asset SHA-256 verification were rehearsed
  locally.

This is x86_64 packaging evidence. It does not replace the real Raspberry Pi,
power-loss or restore gates above.

### G5 - Security

Scope: the sharing stack and the supply chain. This is not a full external
audit, and the release notes must not imply one.

- The documented security probes pass: CSP, archived-file sandbox, path
  traversal and Windows path edge cases, DNS-rebinding `Host` check, tokenless
  admin restrictions, constant-time token comparison.
- Runner and admin tokens are independent and compared in constant time.
- The admin plane is disabled or token-protected on non-loopback binds.
- Public routes remain read-only.
- No sharing listener or discovery traffic starts while sharing is disabled.
- The licence/redistribution policy tests cover the hard block, acknowledgement
  binding, wide-mode blocking, the download-only bypass and missing manifests;
  the start path re-checks the policy before seeding.
- Fuzz targets for wire, metadata, UPnP, NAT-PMP/PCP and path handling have no
  open crash from the release commit.
- Dependency advisories are triaged; accepted advisories have a reason and an
  expiry.
- Residual risks from `SECURITY.md` are current and linked from the release
  notes.
- An external reviewer is welcome, but the release does not wait for one
  forever: the internal review, fuzzing and documented accepted risks are the
  minimum. If an external review is available, record its scope and findings.

### G6 - Documentation and support

- `README.md` matches the actual install paths and platform support.
- `docs/PLATFORMS.md` matches the support matrix, including unsupported
  combinations and pending hardware evidence.
- `docs/INSTALL-LINUX.md` covers disk preparation, mount guard, upgrade,
  backup, uninstall and troubleshooting.
- `docs/CONFIGURATION.md` covers Linux paths, service operation and tokens.
- `docs/CLI.md` and `docs/API.md` match the release binary, including the
  `share` commands and the licence gate.
- `docs/VALIDATION.md` records the current release, the exact commands and the
  open hardware gates.
- `SECURITY.md` lists residual risks and how to report a vulnerability.
- `CHANGELOG.md` has a dated release section, not only "Unreleased".
- Release notes are written in English, list known limitations and do not
  overclaim.
- A user can install, verify, upgrade and uninstall using only public
  documentation.

### G7 - Release mechanics

- The release issue records the chosen version, commit SHA, gate results and
  both sign-offs.
- The tag points at the reviewed commit on `main`.
- CI on the tag builds Windows x86_64, Linux x86_64 and Linux aarch64.
- Each archive contains the expected binary and a checksum file.
- The installer bundle contains `install.sh`, `uninstall.sh`, the unit template
  and the configuration example.
- The draft release is reviewed by a second maintainer: assets, checksums,
  release notes, known limitations and the absence of secrets.
- The release is published only after both maintainers approve.
- Post-release: watch the issue tracker and security advisories; be ready to
  yank a release or publish a fixed one.

### G8 - Trust and Share gates (later phases)

Before Arca Share is supported:

- Phase 2 Trust gates pass. Evidence and accepted risks are tracked in
  [`specs/trust-layer/release-gate.md`](specs/trust-layer/release-gate.md);
  the staged D39 decision opens only `lan_trusted` for explicit trusted
  static/private LAN pilots and keeps strict/wide untrusted-peer support closed
  pending the named gates.
- A malicious-peer test suite proves that tampered files, locks, paths and
  signatures are rejected and quarantined.
- The trust policy is understandable by a non-expert operator and has a safe
  default.
- Key compromise, rotation and revocation are documented and tested.
- The sharing UI cannot enable sharing without an explicit confirmation that
  names what will be shared and with whom.
- The metrics endpoint stays counts-only and bounded.
- The remaining release conditions are resolved or recorded as accepted risks
  with owner, rationale, evidence and expiry: external audit, Windows CI
  observation, git hardening outside this program, production seed/operator
  service, and the dependency exceptions.

## Test matrix

| Area | Windows x86_64 | Linux x86_64 | Linux aarch64 | Raspberry Pi 4 + 10 TB | Frequency |
|---|---|---|---|---|---|
| fmt, clippy, unit/integration tests | CI | CI | cross build; smoke test | manual | Every PR / release |
| Release build | CI | CI | CI | manual | Every release |
| Installer dry run and syntax | n/a | manual | manual | manual | Every packaging change |
| Clean install, service, health | n/a | manual | native runner/manual | manual | Every release |
| Upgrade, rollback, uninstall | n/a | manual | manual | manual | Every release |
| Mount guard (mounted/unmounted) | n/a | manual | manual | manual | Every release |
| Reboot with disk | n/a | VM/manual | manual | manual | Every release |
| Disk detached at boot | n/a | VM/manual | manual | manual | Every release |
| Power loss and fsck | n/a | VM | qemu/manual | manual | Before first release and after storage changes |
| Large file > 4 GB | CI fixture/manual | manual | manual | manual | Every release |
| 72-hour soak | n/a | optional | optional | required for Pi claim | Before first release |
| CLI/API smoke | CI | CI | smoke | manual | Every PR |
| Security probes | manual | manual | manual | manual | Every release |
| Fuzz targets | n/a | CI (bounded) | n/a | n/a | PR + nightly |
| Interop matrix (Docker) | n/a | recorded 16/16 | n/a | n/a | When sharing changes |
| Backup and restore | manual | manual | manual | manual | Every release |

The matrix is a plan, not a claim. A cell is only "pass" when the evidence is
linked from the release issue.

## Evidence to keep

- CI run URL and commit SHA.
- `cargo deny` output and the advisory review.
- Installer dry-run output.
- `systemctl status`, `journalctl` excerpt and `/health` response.
- `systemd-analyze verify` and `systemd-analyze security` output.
- `findmnt` before and after the mount guard test.
- Disk model, serial, firmware, SMART summary and temperature for the Pi run.
- Power-loss procedure and `fsck` result.
- Backup/restore transcript.
- Security probe results.
- Release asset list with SHA-256 values.

Do not paste secrets, tokens or private keys into an issue. Redact hostnames and
IP addresses when they identify a private network.

## Risk register

| ID | Risk | Impact | Mitigation | Status |
|---|---|---|---|---|
| R1 | Archive disk not mounted; data written to the root filesystem and then hidden by the mount | Data loss or silent split archive | Installer refuses unmounted mount points; systemd `ConditionPathIsMountPoint` and `RequiresMountsFor`; documented test | Mitigated, needs hardware test |
| R2 | Power loss or USB disconnect corrupts the filesystem or a download | Data loss, downtime | ext4, UPS, `nofail`, resume, verify, backups, power-loss test | Residual |
| R3 | Raspberry Pi USB power or cooling is insufficient | Disk resets, corruption, throttling | Powered enclosure, good PSU, cooling, SMART and soak test | Residual, hardware test required |
| R4 | Plain HTTP exposes tokens on the LAN | Account compromise, admin access | Loopback default, TLS reverse proxy, firewall, separate tokens, docs; never port-forward | Residual |
| R5 | Supply-chain compromise via dependencies or CI actions | Arbitrary code in a release | `Cargo.lock`, `cargo deny`, SHA-pinned actions, pinned fuzz tool, draft review, checksums | Mitigated; dependency advisories remain |
| R6 | Sharing without a Trust layer accepts tampered content | Users serve or consume bad models | Sharing off by default; trust layer implemented and gated (content root, RSA-4096 signatures, policy, verification before use, quarantine); `lan_trusted` pilot opened; strict/wide release support closed pending named gate in `specs/trust-layer/release-gate.md` | Mitigated for trusted pilot; wide gated |
| R7 | No external security audit | Unknown vulnerabilities | Internal review, fuzzing, probes, documented residual risks; no 100% claim | Accepted |
| R8 | aarch64 artifact not exercised on real hardware | Broken Pi release | Cross build, native arm64 smoke, real Pi gate; do not claim hardware validation without it | Open |
| R9 | Admin token stored in `sessionStorage` or query strings | Token leakage via XSS, history, logs | CSP, no token in logs, TLS, short-lived sessions (future), header preference | Residual |
| R10 | No global rate limiting | Resource exhaustion on a LAN or proxy | Reverse proxy/firewall limits; document; consider later | Accepted for Local |
| R11 | Known dependency advisories (`ringbuf`, `chrono`) | Potential denial of service or correctness issue | `deny.toml` reasons, monitor upstream, expiry/review date | Accepted with review |
| R12 | Release artifacts are not cryptographically signed | Asset substitution on a compromised account | SHA-256, draft review, protected main, future Sigstore/minisign | Open |
| R13 | Wrong or premature publication | Public trust damage, unsupported claims | Two-person sign-off, draft releases, protected tags, release issue | Controlled |
| R14 | Model licenses or gated terms are ignored by users | Legal and ethical harm | Manifest-based enable/start guardrails, hard block on `redistributable = false`, wide-mode blocking, fingerprinted per-item acknowledgement, warnings, provenance, takedown process for Public | Residual: manifest accuracy and operator intent cannot be verified |
| R15 | A backup is untested | False sense of safety | Restore test in G3; document the metadata set | Open until tested |
| R16 | A pickle-based checkpoint executes code when a user loads it | Host compromise on the machine that opens the model | Advisory warnings in start/status/UI, serve bytes without deserializing, prefer `safetensors`, documented residual risk | Residual |

## Release checklist

Copy this list into the release issue and fill in links.

### Before the tag

- [ ] Both maintainers agree on the phase, version and public timing.
- [ ] Scope matches the phase; no unsupported sharing claim.
- [ ] `main` is green: fmt, clippy, tests, `cargo deny`.
- [ ] Release build from the release commit passes on Windows and Linux.
- [ ] aarch64 build passes; smoke test recorded.
- [ ] Installer dry run reviewed; paths and mount guard correct.
- [ ] Clean install, upgrade, rollback and uninstall tested.
- [ ] Pi hardware run recorded, or the gap is an accepted risk with an owner
      and an expiry and the docs do not claim hardware validation.
- [ ] Power-loss and restore tests recorded, or accepted with an expiry.
- [ ] Security probes re-run on the release commit.
- [ ] Fuzz targets have no open crash.
- [ ] Dependency advisories reviewed; `deny.toml` reasons current.
- [ ] CI actions pinned or the exception recorded.
- [ ] Docs updated: README, INSTALL-LINUX, CONFIGURATION, SECURITY, CHANGELOG.
- [ ] Release notes drafted in English with known limitations.
- [ ] No secrets in the tree, logs, fixtures or release assets.
- [ ] Archive format and lock format unchanged, or the change is documented
      with a migration path.

### Tag and draft

- [ ] Annotated tag created on the reviewed `main` commit; signed if possible.
- [ ] Tag pushed; release workflow completes.
- [ ] Artifacts contain the expected files and the checksums verify.
- [ ] Installer bundle contains the scripts, unit and example config.
- [ ] Draft release notes include install commands, checksums, known
      limitations and links to SECURITY.md.
- [ ] A second maintainer reviews the draft assets and text.
- [ ] Publication approved by both maintainers.

### After publication

- [ ] Announce only the supported scope.
- [ ] Watch the issue tracker and security advisories.
- [ ] Record the release in CHANGELOG with the date.
- [ ] Open follow-up issues for every accepted risk with an expiry.
- [ ] If a defect is found: publish a fixed release; do not silently replace
      assets.

## Sign-off

| Role | Name | Decision | Date | Notes |
|---|---|---|---|---|
| Maintainer A | | | | |
| Maintainer B | | | | |

A release without both decisions is not public. The release issue is the
authoritative record; this file describes the process, not a specific release.

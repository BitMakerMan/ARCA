# Progress

## Status

| Session | Status | Notes |
|---|---|---|
| S0 — Specification and study | Done — 2026-12-22 | Baseline studied; spec written; no code changed. |
| S1 - Release layer and compatibility | Done - 2026-12-22 | Descriptor, aliases, synthetic old-lock releases, API/UI, read-only backfill and tests. |
| S2 - Blob store, materialization, retention | In progress - 2026-12-22 | Object store, ingest/restore, GC preview/apply, update snapshots, per-artifact retention, release pinning, import-from-object, download-to-object linking, admin UI and tests done. Writing the first bytes into a temporary object remains. |
| S3 - Ollama source and complete bundle | Done - 2026-12-22 | OCI client, inspect/download, variants, allowlist, bearer auth, lock bundle metadata, UI flow and tests. Runner client and OCI server endpoint were delivered in S4. |
| S4 - Runner client and Ollama store | Done - 2026-12-24 | `arcad runner pull` reads the public API, verifies every blob, resumes a partial blob with a `Range` request, writes blobs then the exact manifest, supports `--dry-run`/`--json`/`--verify`, and was tested with a real Ollama 0.40.25 client. The same release adds a read-only OCI `/v2` endpoint for the current release, also verified with `ollama pull --insecure`. Current release only; no push or catalog. |
| S5 — Mirror and state backup | Not started | Depends on S1; can move before S3/S4. |
| S6 — Git history, LFS, submodules | Not started | Depends on S1/S2. |
| S7 — Papers and catalog filters | Not started | Depends on S1. |
| S8 — Trust, ACL, observability | Not started | Last; reuses the existing Trust plan. |

## Study baseline (2026-12-22)

Read and cross-checked:

- `src/archive.rs` — manifest, item, lock, file entries, source links, repo
  metadata, piece fields.
- `src/config.rs` — volumes, `read_only`, one item one volume, startup reload.
- `src/engine.rs` — HF download, Range/resume, SHA-256, lock last, `--update`,
  shallow git clone/reset.
- `src/import.rs` — adopt/copy/move/hardlink, hashing, dedup, quarantine,
  inherited provenance.
- `src/index.rs` — item view, old-lock fallback, volume preference.
- `src/server.rs` — public routes, file serving, HF-compatible subset, auth.
- `src/jobs.rs` — persistent queue, pause/resume, native engine jobs.
- `src/admin.rs` — admin routes, manifest/job/docs/volumes/settings surfaces.
- `src/docs.rs` — proposal-first documentation and duplicate prevention.
- `src/sharing/policy.rs`, `docs/SHARING.md` — licence/gated/redistributable
  policy.
- `src/control.rs` — providers, tasks, HF settings, docs settings, local import
  sources.
- `README.md`, `PLAN.md`, `docs/API.md`, `docs/CONFIGURATION.md` — published
  contracts and roadmap.
- `specs/sharing-hardening/` — documentation and session conventions.

Key findings:

1. The archive has one current lock per item; `--update` replaces the target.
2. There is no artifact/release/blob/alias model and no content-addressed store.
3. Git is shallow and destructive on update; LFS/submodules are not handled.
4. Ollama is only an LLM provider, not a model source; no runner client exists.
5. There is no mirror or state-backup feature.
6. The public API, HF compatibility, `/files`, one-volume rule and licence
   policy are compatibility contracts that must not be broken.
7. The current queue and docs pipeline can host the new jobs without a second
   execution model.

## Decisions taken in this specification

| ID | Decision |
|---|---|
| D1 | Pull-only; Arca never pushes to runners. |
| D2 | No inference or training inside Arca. |
| D3 | Public read-only, admin separate. |
| D4 | Artifact → Release → Blob → Alias. |
| D5 | Additive release layer; schema 1 stays readable. |
| D6 | One item, one volume; multi-location releases later. |
| D7 | No remote mount for inference. |
| D8 | Mirror is availability, not backup. |
| D9 | State is part of the backup contract. |
| D10 | Licence/gated/redistributable gate distribution and mirroring. |
| D11 | SHA-256 is integrity, not trust. |
| D12 | Ollama bundle is complete, not just the GGUF. |
| D13 | Runner client first; OCI endpoint optional. |
| D14 | Git needs history/LFS/submodules, not shallow reset. |
| D15 | Papers metadata-first; paywalled PDFs link-only. |
| D16 | Source host allowlist; no SSRF. |
| D17 | Separate source/format/runtime/quantization/parameter filters. |
| D18 | Reference-counted, previewed GC; no pinned deletion. |
| D19 | Destructive actions have preview, confirmation and audit. |
| D20 | Regression coverage; production requires explicit authorization. |

## Open questions

1. **Descriptor location:** per-volume `00_meta/releases` (recommended, travels
   with content) or `state/` (easier to back up, but splits identity from data).
2. **Release ID for imports/manual items:** SHA-256 of a canonical file list
   (recommended) or a random ID plus metadata.
3. **Snapshot default:** hardlink snapshot on update (recommended for ext4/NTFS)
   or no snapshot until the blob store exists.
4. **Blob store before Ollama:** recommended, to avoid duplicating layers; confirm
   the first milestone still delivers an Ollama prototype if needed.
5. **Mirror granularity:** whole volume first (recommended) or item-level first.
6. **Mirror delete policy:** never by default (recommended) or an explicit
   `delete = true` with confirmation.
7. **State backup encryption:** rely on the OS/backup tool (recommended for the
   first slice) or add application-level encryption.
8. **Ollama namespace:** `arca/<model>:<tag>` (recommended) and store path
   `registry.ollama.ai/arca/...`; confirm against the installed Ollama version.
9. **Git depth:** full mirror under a size threshold, partial clone above it; the
   threshold and LFS policy need a decision.
10. **Paper storage:** link-only by default; who confirms open-access rights and
    how the confirmation is audited.
11. **Cross-volume dedup:** metadata-only (recommended) or copy-on-mirror; never
    claim shared bytes across filesystems.
12. **Runner protocol name:** `arcad runner pull` versus a separate
    `arca-runner` binary; both can share the same library.

## Verification log

- 2026-12-24: S4 OCI surface implemented and verified. `GET /v2/`, manifest
  GET/HEAD by tag and digest, blob GET/HEAD with `Range`/`206`, exact archived
  manifest bytes, the OCI error envelope and `Docker-Content-Digest` are in the
  tree. `ollama pull --insecure 127.0.0.1:18080/arca/qwen2.5-coder:1.5b` with
  Ollama 0.40.25 downloaded and verified the 986 MB bundle; `/api/generate`
  returned `ARCA OCI OK`. After Arca was stopped and Ollama restarted,
  `/api/generate` returned `ARCA OFFLINE OK`. The host kept internet access
  during that check, so this is not an air-gap claim. The runner token still
  protects manifests and blobs while `/v2/` stays open. Tests cover repository
  forms, current-release-only tags, exact manifest bytes, blob allowlisting and
  Range responses. Full details in `docs/VALIDATION.md`.
- 2026-12-24: S4 implemented and verified. `arcad runner pull
  arca://qwen2.5-coder:1.5b` pulled a 986 MB bundle from a live Arca server into
  an isolated Ollama models directory. The client checked the manifest digest,
  every config/layer SHA-256 and size, wrote the blobs first and the exact
  manifest last, and reused all blobs on a second run. Ollama 0.40.25 listed and
  described `arca/qwen2.5-coder:1.5b`; `/api/generate` returned `ARCA OK`.
  `--dry-run` wrote nothing and `--json` reported the plan. A partial `.part`
  blob was resumed with a `Range` request and verified end to end; other tests
  cover a server that ignores `Range`, a corrupted part restarted from zero and
  a complete part committed without a request. Source parsing, safe store names,
  exact manifest bytes, the dry run and a missing blob that must fail before the
  manifest are also covered. No production write, restart
  or deployment was performed. Full details in `docs/VALIDATION.md`.
- 2026-12-22: Production smoke test of S3 found that `registry.ollama.ai`
  redirects blob downloads to a public Cloudflare R2 host, which the strict
  redirect allowlist rejected; inspection silently lost the config facts and a
  real download would have failed. Redirect handling now follows any public
  HTTPS target, still refuses plain HTTP and private targets unless allowlisted,
  never forwards the token across hosts, and verifies every blob digest. The
  licence detector now recognises the Llama community licence, which the smoke
  test exposed as an empty field. Added regression coverage for a redirected
  blob, the redirect decision and the Llama licence. `cargo test --all-targets`
  passed with 625 tests, clippy and fmt are clean.
- 2026-12-22: S3 implemented and verified. An Ollama link or `name:tag` is
  inspected through a minimal OCI client, shown with its platform variants and
  bundle facts, and archived as a complete bundle: every layer plus the exact
  manifest bytes. The lock records `repo_type = "ollama"`, the selected manifest
  digest and `repo_meta.bundle`; old locks stay valid. New coverage: reference
  forms, variant/digest selection, exact manifest round trip, digest-header
  mismatch, Range resume, bearer challenge, redirect allowlist, private-host
  opt-in, layer naming, licence and bundle facts, release metadata from lock and
  source links. `cargo test --all-targets` passed with 623 tests, `cargo clippy
  --all-targets -- -D warnings` passed, `cargo fmt --all` applied, and
  `node --check` passed on `src/web/app.js` and `src/web/i18n.js`. The public
  registry answered a manifest request for `library/llama3.2:1b` with
  `200 application/vnd.docker.distribution.manifest.v2+json`. No production
  write, restart or deployment was performed; the active production download
  was not touched.
- 2026-12-22: Download-to-object linking implemented and verified. With
  `registry.blob_store`, each verified Hugging Face file is hardlinked into the
  object store before the lock; an existing object relinks the target through a
  same-directory temporary link and an old-target backup. A target in use or a
  filesystem without hardlinks leaves the target independent and does not fail
  the download. New coverage: idempotent link, missing target, corrupt object
  replacement. `cargo test --all-targets` passed with 605 tests, clippy clean.
  No production write or restart was performed.
- 2026-12-22: Import-from-object implemented and verified. A `copy` or `move`
  import with `registry.blob_store` enabled materializes an existing object
  whose size matches the preview, verifies it while writing and reports
  `object_sourced`; a missing object falls back to the source. Move removes the
  source only after the target is complete. New coverage: rebuild a missing
  target from an existing object. `cargo test --all-targets` passed with 603
  tests, clippy clean, web scripts parse. No production write or restart was
  performed.
- 2026-12-22: S2b implemented and verified. `cargo test --all-targets` passed
  with 602 tests, `cargo clippy --all-targets -- -D warnings` passed, and
  `node --check` passed on `src/web/app.js` and `src/web/i18n.js`. New coverage:
  hardlink and copy snapshots, snapshot rollback on failure, preview never
  writes, apply prunes only beyond the window, pinned releases survive pruning
  without consuming a slot, metadata-only releases cannot be pinned, and a
  forced re-download of identical content reclaims its snapshot while keeping
  the pin. Docs, API, config example, UI and Italian labels updated. No
  production write or restart was performed.
- 2026-12-22: S2a implemented and verified. `cargo test --all-targets` passed
  with 591 tests, `cargo clippy --all-targets -- -D warnings` passed, and
  `node --check` passed on `src/web/app.js`. New coverage: object layout, store
  once and reuse, verified copy mode, missing-target restore, GC preview keeps
  live and recent objects, GC apply removes only old orphans and audits,
  read-only apply refusal. No production write or restart was performed.
- 2026-12-22: S1 implemented. `cargo test --all-targets` passed, `cargo clippy
  --all-targets -- -D warnings` passed, and `node --check` passed on the web
  scripts. New coverage: deterministic release IDs, synthetic old-lock release,
  descriptor/lock mismatch, alias resolution, update metadata-only marking,
  read-only backfill refusal, writable backfill and audit, cross-volume alias
  conflict, index derivation without writing.
- 2026-12-22: documentation-only study. No build, test, production write,
  restart or deployment was performed for this program.
- Existing repository state at study time: branch
  `qa/0.6.x-e2e-20261221`, commit `e4a1039`, clean except untracked
  `NEXT_STEPS.md`.
- Production has an active download; do not interrupt it. Deployment remains
  blocked until the download finishes and the user authorizes it.

## Next step

S4 is complete for the current-release runner path and the optional read-only
OCI `/v2` endpoint. Historical releases, mirror/state backup, git history and
papers remain. S5 (mirror and state backup) is the next session; read
`target-architecture.md` sections 5 and 6 and the state layout in
`src/control.rs` first.

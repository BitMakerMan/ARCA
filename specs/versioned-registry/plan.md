# Execution plan

Sessions are PR-sized and ordered by dependency. Each session must leave the tree
buildable, the existing test suite green, and old archives readable. UI work is
included in the session that introduces the data, not deferred to a final
redesign.

The order is a recommendation, not a promise. S5 can move before S3/S4 if mirror
availability is more urgent; S6 and S7 can run in parallel after S2. S1 and S2
are the foundation and should not be skipped.

---

## Session 0 — Specification and study

**Status:** Done — 2026-12-22.

- [x] Study the current manifest/lock, engine, import, index, public API, jobs,
      docs, sharing policy and configuration.
- [x] Record the baseline in `context.md`.
- [x] Define Artifact → Release → Blob → Alias and the compatibility rules.
- [x] Define the phased plan, risks and open questions.
- [x] Link the program from `PLAN.md` and the README roadmap.

**Exit:** the program has a durable, reviewable specification; no code changed.
**Non-goals:** no schema change, no production write, no deployment.

---

## Session 1 — Release layer and compatibility

**Goal:** every complete item has an immutable release descriptor and alias,
derived from the existing lock, without moving files.

**Status:** Done — 2026-12-22.

- [x] Add a sidecar descriptor; the lock schema is unchanged.
- [x] Define a canonical release manifest and a stable release ID for HF commit,
      git commit and import/manual content. The source digest field leaves the
      Ollama manifest digest extension point open.
- [x] Write `00_meta/releases/<artifact-key>/<release-key>.json` after a
      successful download, import or git clone. The lock stays last as the
      completion proof; the descriptor is derived metadata written immediately
      after it.
- [x] Write `00_meta/aliases/<artifact>.json`; default aliases are `latest` and
      the requested revision/tag.
- [x] Derive an in-memory release for every old lock during index build. Index
      build never writes.
- [x] Add an explicit admin backfill action with a preview and audit.
- [x] Expose the current release, aliases, history and a warning in the item API.
- [x] Add a `Releases` section to the item detail with source, digest, date,
      size, availability and materialization mode.
- [x] Keep `/api/catalog`, `/api/items`, `/files` and HF routes unchanged; the
      new fields are optional and additive.
- [x] Tests: old-lock fixture, deterministic release ID, alias resolution,
      descriptor mismatch, update marking, read-only backfill and item
      derivation.
- [x] Update README/API docs only for fields that are actually implemented.

**Exit:** an old archive shows a synthetic release for each complete item; a new
download writes a descriptor and alias; no file is moved; all existing tests
pass.
**Non-goals:** no blob store, no snapshots, no Ollama, no mirror.

---

## Session 2 - Blob store, materialization and retention

**Goal:** store content by SHA-256, deduplicate within a volume, and make old
releases survive an update.

**Status:** partially done — 2026-12-22. The object store, ingest/restore and
previewed GC, retention snapshots, per-artifact retention, pinning,
import-from-object and download-to-object linking are implemented. Writing the
first bytes into a temporary object remains.

- [x] Add `00_meta/objects/sha256/ab/<hex>` with atomic writes (temp file and
      rename; verified copy fallback).
- [ ] Download into a temporary object, verify, then atomically publish. The
      verified target is already hardlinked into the object store and kept as a
      link, so bytes are not duplicated, but the first write still lands in the
      target path.
- [x] A verified download hardlinks the target into the store; an existing
      object relinks the target when the filesystem allows it. A target in use
      falls back to an independent file without failing the download.
- [x] Materialize a missing target with a hardlink or a verified copy.
- [x] Keep target-only mode as a fallback when `blob_store` is off; the admin
      panel shows what was stored, reused or restored.
- [x] Before `--update`/`--force`, snapshot the current target with hardlinks
      when retention is enabled; otherwise the old descriptor is marked
      metadata-only when its target is reused.
- [x] Add per-artifact retention and pinning. Default: keep the current release
      and do not auto-delete anything. Pruning is preview-first, refuses
      read-only volumes and never removes a pinned release.
- [x] Add a GC dry run with bytes-to-free, reference counts, pinned releases and
      a confirmation. Write an audit record. Objects younger than one hour are
      skipped so an in-flight write cannot be collected.
- [x] Import writes descriptors and stores objects after the lock. A `copy` or
      `move` import reads an existing object with the same size instead of the
      source, and falls back to the source when the object is absent.
- [x] Tests: dedup, copy fallback, missing-target restore, GC reference safety,
      recent-object safety, read-only refusal, audit, hardlink and copy
      snapshots, unchanged-release cleanup, retention preview/apply, pinning.
- [x] Migration is opt-in: ingest existing targets only when the operator
      requests it. A free-space preview is not implemented yet.

**Exit:** two releases with identical files share one object; GC never deletes a
live, pinned or recent blob. An update keeps the previous release when retention
is enabled and marks it metadata-only otherwise.
**Non-goals:** no cross-volume hardlinks, no automatic GC, no Ollama yet.

---

## Session 3 — Ollama source and complete bundle

**Goal:** paste an Ollama link or `name:tag`, inspect it, and archive the complete
bundle as a normal item plus release.

**Status:** done — 2026-12-22. Archiving side only: the OCI client and bundle
download exist; the runner client and OCI `/v2` endpoint were delivered in S4.

- [x] Parse `ollama.com/library/...`, `ollama://...`, `name:tag` and registry
      manifest URLs into a registry repository and tag.
- [x] Implement a minimal OCI registry client: manifest, manifest list, blob,
      redirects, Range/resume and bearer challenge.
- [x] Add a host allowlist (`ollama.com`, `registry.ollama.ai`) and reject
      private/loopback hosts unless a private registry is explicitly enabled.
- [x] Preserve the exact manifest bytes and media types; verify every layer
      digest and size.
- [x] Store all layers with roles: weights, template, params, system, license,
      config, projector/adapter, manifest.
- [x] Capture metadata: parameter size, quantization, context length, family,
      format, licence, gated status, original URL, manifest digest.
- [x] Create the item, lock, release descriptor and aliases after all layers
      pass. A failed layer leaves no visible release.
- [x] Add the UI flow: link input, inspect, variant choice, licence, size, target,
      **Add & download**. Reuse the existing Add & download review.
- [x] Add catalog badges for source `Ollama`, format, quantization and parameter
      size. Separate source/format/quantization/parameter filters remain S7.
- [x] Tests: fake registry with manifest list, redirect, Range and auth; digest
      mismatch; allowlist rejection; exact manifest round trip. The web flow is
      covered by `node --check` and the inspect/download tests; there is no
      browser automation.

**Exit:** a public Ollama model is archived as a complete bundle with provenance,
and a tag change creates a new release instead of overwriting history.
**Non-goals:** no runner client, no OCI server endpoint, no `ollama` binary
dependency.

---

## Session 4 — Runner client and Ollama store

**Goal:** a LAN runner pulls an Arca release and runs it locally with Ollama,
without contacting the Ollama cloud.

**Delivered 2026-12-24 (current release only):** `arcad runner pull` uses the
existing `/api/items/{id}` and `/files/{id}/{path}` routes, downloads only
missing blobs, resumes a partial blob with a `Range` request, verifies size and
SHA-256, writes blobs then the exact manifest atomically, and supports
`--dry-run`, `--verify` and JSON output. The dedicated release/blob registry
endpoints, a local pin record and `--pin`, hardlink/copy from a local archive,
and a Linux/Raspberry Pi runner test remain open. The optional read-only OCI
`/v2` endpoint was also delivered and tested with Ollama 0.40.25
([OCI.md](../../docs/OCI.md)).

- [ ] Add `arcad runner pull arca://<artifact>:<alias>` (working name) or a
      dedicated small client; keep it usable without a running Arca server.
- [ ] Add release and blob endpoints to the public read-only API:
      `/api/registry/artifacts`, releases, and `/api/registry/blobs/{sha256}`.
- [ ] Download only missing blobs; verify SHA-256 and size; support resume.
- [ ] Write the Ollama store:
      `blobs/sha256-<hex>` and
      `manifests/registry.ollama.ai/arca/<model>/<tag>`.
- [ ] Preserve the exact manifest bytes; sanitize names; write atomically.
- [ ] Hardlink when the target is on the same filesystem; copy and verify
      otherwise.
- [ ] Record a local pin (release ID, source, date) and print the
      `ollama run arca/<model>:<tag>` command.
- [ ] Add `--dry-run`, `--verify`, `--pin` and JSON output.
- [ ] Tests: store layout, offline run expectation, manifest digest, corrupted
      blob rejection, hardlink/copy fallback, path traversal rejection.
- [ ] Document the runner on Windows, Linux and Raspberry Pi.

**Exit:** after one pull, `ollama run arca/<model>:<tag>` works offline; a second
pull downloads no unchanged blob.
**Non-goals:** no push, no remote mount.

---

## Session 5 — Mirror and state backup

**Goal:** survive the loss of the Arca host or a disk without losing the archive
identity.

- [ ] Add `[[mirrors]]` configuration with source, target, enabled, delete,
      verify and interval.
- [ ] Implement whole-volume one-way mirroring: manifest, locks, releases,
      aliases, content.
- [ ] Resume and verify; report copied, skipped, mismatched and failed files.
- [ ] Never delete on the target by default; require an explicit confirmation
      for deletions.
- [ ] One writer per target; refuse overlapping mirror runs.
- [ ] Add mirror status to the admin UI: last run, lag, bytes, errors, verify.
- [ ] Add state backup for `arca.toml` and `state/` with retention and a restore
      check. Exclude `server.lock` and transient logs.
- [ ] Document the hardware-transplant runbook: stop, move disks, adopt
      read-only, restore state, verify, enable writes.
- [ ] Tests: missing/extra/corrupt files, no-delete default, interrupted copy,
      state backup/restore, mirror target adoptable as a volume.

**Exit:** a second disk can be adopted and served after the primary is lost, and
the operator can see whether the mirror is current.
**Non-goals:** no automatic failover, no split-brain clustering, no selective
mirror yet.

---

## Session 6 — Git history, LFS and submodules

**Goal:** preserve git versions instead of a shallow working tree.

- [ ] Add a bare mirror under `00_meta/git/<artifact>.git` with refs and tags, or
      a partial clone for very large repositories.
- [ ] Materialize a worktree per release; keep the existing target as the current
      worktree for compatibility.
- [ ] Record commit, refs, tags, LFS files and submodule commits in the release
      descriptor.
- [ ] Fetch LFS objects explicitly; do not execute smudge/filter drivers from
      untrusted content.
- [ ] Add submodule policy: record only, or fetch recursively when enabled.
- [ ] Add tag/branch aliases and rollback to a previous release.
- [ ] Add engine artifacts later: source, platform binaries and checksums.
- [ ] Tests: history and tags survive, LFS pointer detection, submodule policy,
      no hooks/filters executed, rollback.

**Exit:** a git project keeps its history and tags, and a runner can pull an old
commit.
**Non-goals:** no `git push`, no forge features, no CI.

---

## Session 7 — Papers and catalog filters

**Goal:** archive paper metadata and make the catalog understandable across
sources and formats.

- [ ] Add `kind = "paper"` with DOI, arXiv ID, title, authors, venue, year,
      abstract, licence, open-access status and canonical URLs.
- [ ] Archive a PDF only when open access or explicitly permitted; otherwise
      link-only.
- [ ] Add search/filter by metadata; full text later.
- [ ] Add separate catalog filters: source, format, runtime, quantization,
      parameter size, kind, volume, licence, gated, mirror status.
- [ ] Add combined badges (`Ollama · GGUF · Q4_K_M · 7B`) without collapsing
      source and format into one chip.
- [ ] Add release history, integrity, storage and mirror blocks to item detail.
- [ ] Tests: paper metadata, link-only policy, filter combinations, empty states,
      browser QA.

**Exit:** a paper can be found by DOI/arXiv metadata without storing a paywalled
PDF, and the catalog filters do not conflate source and format.
**Non-goals:** no full-text search, no paywall bypass, no citation graph.

---

## Session 8 — Trust, ACL and observability

**Goal:** make distribution operable and safe beyond a trusted LAN.

- [ ] Per-runner tokens or ACLs; keep the current runner token compatible.
- [ ] Audit pulls, mirrors, GC and backfill.
- [ ] Signed release descriptors or locks (Ed25519) behind the existing Trust
      layer plan; do not invent a second trust model.
- [ ] Quarantine untrusted content; no execution.
- [ ] Mirror/GC/queue metrics with bounded cardinality; no content or addresses
      in normal logs.
- [ ] Restore and disaster-recovery drills; document evidence.
- [ ] Release notes, README and validation updates.

**Exit:** an operator can see who pulled what, verify a release, and recover from
a lost host with evidence.
**Non-goals:** no public internet exposure, no anonymity claims, no new torrent
protocol.

---

## Cross-session rules

1. No session may break manifest schema 1 or lock schema 1 readability.
2. No session may write to a read-only volume.
3. No session may change the meaning of an existing public route.
4. No session may delete content without preview, confirmation and audit.
5. No session may bypass licence/gated/redistributable policy.
6. Every fix gets a regression test; every new path gets a failure test.
7. `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and
   `cargo test --all-targets` must pass before a session is called done.
8. Production writes, restarts and deployments require explicit authorization
   and must not interrupt an active download.
9. `NEXT_STEPS.md` stays untracked and unmodified.
10. Do not merge, tag, release or force-push without an explicit request.

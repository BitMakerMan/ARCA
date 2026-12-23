# Next-session prompt

Copy this into the next working session.

---

We are working on the **versioned local registry** program for Arca. Read, in
this order:

1. `specs/versioned-registry/progress.md`
2. `specs/versioned-registry/README.md`
3. `specs/versioned-registry/context.md`
4. `specs/versioned-registry/target-architecture.md` sections 2–4 and 13
5. `specs/versioned-registry/plan.md` session S1
6. `PLAN.md` non-negotiable principles and the versioned-registry section

Then implement **Session 1 — Release layer and compatibility**.

## Goal

Give every complete item an immutable release descriptor and aliases, derived
from the existing lock, without moving files or changing the meaning of existing
public routes.

## Tasks

- Add a sidecar `00_meta/releases/<artifact-key>/<release-key>.json` and
  `00_meta/aliases/<artifact-key>.json` on writable volumes.
- Define a canonical release manifest and a stable release ID for:
  - Hugging Face commit;
  - git commit;
  - import/manual content (canonical file-hash manifest);
  - leave an extension point for the Ollama manifest digest.
- Write the descriptor after a successful download/import/clone. Keep the lock
  last as the completion proof; the descriptor is derived metadata written
  immediately after it.
- Derive an in-memory release for old locks during index build; never write on a
  read-only volume.
- Add an explicit admin backfill action with preview and audit.
- Expose the current release and aliases in the item API and item detail.
- Add a `Releases` section to the item detail: source, digest, date, size,
  availability, materialization mode.
- Keep `/api/catalog`, `/api/items`, `/files`, `/api/models`, `/api/datasets`
  behavior unchanged.
- Add regression tests: old-lock fixture, deterministic release ID, alias
  resolution, read-only backfill, item detail.
- Update docs only for fields that are actually implemented.

## Constraints

- Do not change manifest schema 1 or lock schema 1 in a breaking way.
- Do not move archive files.
- Do not write to a read-only/adopted volume.
- Do not add the blob store, Ollama, mirror or git history in this session.
- Do not touch `NEXT_STEPS.md`.
- Do not merge, tag, release or force-push.
- Do not write to production, restart the production server, or interrupt an
  active download without explicit authorization.
- Run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test --all-targets` before declaring the session done.

## Exit

An old archive shows a synthetic release for each complete item, a new download
writes a descriptor and alias, no file moves, and all existing tests pass.

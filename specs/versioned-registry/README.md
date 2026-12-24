# Versioned local registry and LAN distribution

**Status:** In progress — partially implemented (2026-12-24). The release layer
(S1), blob store and retention (S2), Ollama source with the complete bundle (S3),
runner pull client (S4) and the optional read-only OCI `/v2` endpoint are in the
tree. Mirror and state backup, git history, papers and trust sessions remain
planned. No schema change or deployment yet.
**Scope:** turn Arca into the versioned, pull-only registry between upstream
sources and LAN runners: models, datasets, git projects, engines and papers, with
immutable releases, content-addressed blobs, aliases, mirroring and a runner
client.
**Out of scope:** inference, training, a forge (issues/CI/push), a public
internet-facing service, torrent protocol changes, and any automatic deletion of
archive content.

## Outcome

Arca keeps its current contract — one executable, empty start, manifest plus
locks, read-only public plane — and adds a version layer on top of it:

- an **artifact** is the logical thing (`qwen2.5-coder`, `llama.cpp`,
  `paper:attention-is-all-you-need`);
- a **release** is an immutable version identified by a digest or commit;
- a **blob** is a file addressed by SHA-256 and shared by releases;
- an **alias** is a mutable pointer (`latest`, `7b`, `Q4_K_M`, `v1.2.0`).

A runner pulls a release or an alias from Arca, verifies every blob, writes it to
its local store and executes it locally. Arca never pushes content and never
mounts storage for inference. When Arca and the runner share a filesystem, the
runner client may hardlink; over the network it copies.

The target user experience is:

```text
arcad runner pull arca://qwen2.5-coder:7b
ollama run arca/qwen2.5-coder:7b
```

The first command materializes the bundle in the local Ollama store. The second
runs offline, because the model is already local. A stock Ollama client can also
pull the current release through the read-only OCI `/v2` endpoint
(`ollama pull --insecure arca.local:8080/arca/...`), but that remains an optional
path, not the foundation.

## Why this exists

The current archive model has exactly one current lock per item. A download
writes the files into the item target; `--update` resolves a new upstream
revision and replaces them. That is correct for “the archive contains this
version now”, but it cannot answer:

- which versions did Arca have, and can a runner still get an old one?
- which files are shared by two tags or two model variants?
- what is a tag (`latest`, `7b`) versus an immutable release?
- how do we mirror an archive to a second disk without turning the mirror into a
  second, divergent catalog?
- how do we distribute an Ollama bundle without depending on Ollama’s
  incomplete custom-registry support?
- how do we preserve a git history instead of a shallow working tree?

Without a release and blob layer, adding “download from Ollama” on top of
item/target/lock produces duplicated multi-gigabyte bundles, lost versions and
ambiguous provenance. The version layer is the foundation; the Ollama adapter is
one client of it.

## Fixed decisions

| ID | Decision |
|---|---|
| D1 | Arca is **pull-only** for runners. It never pushes content to a runner and never writes into a runner store. |
| D2 | Arca does **not** execute models, training or inference. Runners copy locally and execute locally. |
| D3 | The public distribution stays **read-only**; administration stays on a separate plane. |
| D4 | The data model is **Artifact → Release → Blob → Alias**. Releases are immutable; aliases are mutable. |
| D5 | Compatibility first: manifest schema 1 and lock schema 1 stay readable. New metadata is additive and optional; there is no big-bang rewrite. |
| D6 | One item lives entirely on one volume. A release may later have locations on several volumes, but no item spans volumes. |
| D7 | No remote mount for inference. A runner must have a local copy before it loads a model. |
| D8 | **Mirror is availability, not backup.** Backup is a separate, verified copy; a mirror also replicates mistakes and deletions. |
| D9 | `config/` and `state/` are part of the backup contract. Losing state loses jobs, proposals, docs, providers and tokens even if the archive survives. |
| D10 | Licences, gated flags and `redistributable` gate **runner distribution and shared mirrors**. A private local mirror or backup within the operator's own storage remains allowed; Arca never bypasses gating. |
| D11 | SHA-256 proves integrity, not trust. Signed locks and quarantine remain the Trust layer. |
| D12 | An Ollama source stores the **complete bundle** (weights, template, parameters, system prompt, licence, config, manifest), not only the `.gguf`. |
| D13 | The primary Ollama integration is a **runner client** that writes the Ollama store. OCI `/v2` is optional and version-tested; it is now implemented read-only for the current release. |
| D14 | Git versioning needs a mirror or partial clone plus LFS and submodules; shallow clone plus `reset --hard` is not a version model. |
| D15 | Papers are **metadata-first**. A PDF is archived only when it is open access or explicitly permitted; paywalled papers stay link-only. |
| D16 | Source hosts are allowlisted. Link input must not become an SSRF primitive. |
| D17 | Catalog filters are separate axes: source, format, runtime, quantization, parameter size and kind. “Ollama” and “GGUF” are not the same filter. |
| D18 | Garbage collection is reference-counted, previewed and never deletes a pinned release or a blob still referenced by a release. |
| D19 | Every destructive action keeps preview, confirmation and audit. |
| D20 | Every code change ships with regression coverage; production deployment requires explicit authorization and never interrupts an active download. |

## Documents

- [`context.md`](context.md) — what exists today, the gaps, the vocabulary and the
  exact integration points in the current tree.
- [`target-architecture.md`](target-architecture.md) — release/blob layout,
  lifecycle, mirror and backup, ingest adapters, distribution API, Ollama runner,
  git history, papers, trust and compatibility.
- [`plan.md`](plan.md) — PR-sized sessions, exit criteria, non-goals and
  acceptance criteria.
- [`risks.md`](risks.md) — risks, impact, mitigation and decision points.
- [`progress.md`](progress.md) — study baseline, status table, decisions and open
  questions.
- [`papers-proposal.md`](papers-proposal.md) — proposal for paper artifacts,
  schema-1 compatibility and link-only paywalled PDFs.
- [`NEXT-SESSION-PROMPT.md`](NEXT-SESSION-PROMPT.md) — copy/paste prompt for the
  next working session.

## Non-goals

- No inference, model serving, training or fine-tuning inside Arca.
- No `git push`, no upload endpoint, no writable public plane.
- No issue tracker, CI, pull requests or forge features.
- No automatic failover, no split-brain clustering, no distributed consensus.
- No deletion of content without an explicit, previewed retention action.
- No promise that every Ollama cloud-only model can be archived or
  redistributed.
- No change to the existing public API contracts while the release layer is
  introduced.

## How to resume

1. Read [`progress.md`](progress.md) first.
2. Read the current session in [`plan.md`](plan.md), then the relevant parts of
   [`context.md`](context.md) and [`target-architecture.md`](target-architecture.md).
3. Keep the invariants in `PLAN.md` and the fixed decisions above.
4. Do not start a schema change without a compatibility test for old archives.
5. Do not touch production, restart the server, or interrupt an active download
   unless the user explicitly authorizes it.

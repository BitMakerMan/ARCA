# Risks and mitigations

| ID | Risk | Impact | Mitigation | Session |
|---|---|---|---|---|
| R1 | The release layer becomes a big-bang rewrite of manifest/lock. | Old archives break; adoption stops working. | Sidecar descriptors, lazy derivation, no file moves, compatibility fixtures. | S1 |
| R2 | Hardlinked targets are modified in place, corrupting the blob. | Silent integrity failure and shared corruption. | Treat targets as read-only, verify on read, prefer reflink/copy where possible, document the invariant. | S2 |
| R3 | The filesystem does not support hardlink/reflink. | Double space or no dedup. | Explicit `copy`/`target-only` modes, free-space check, UI warning. | S2 |
| R4 | Old versions are advertised but the bytes are gone. | Runners pull a broken release. | `available` flag, metadata-only mode, 410 on missing blobs, no false claims. | S2 |
| R5 | GC deletes a blob still referenced by a release or a running job. | Data loss. | Reference counting over descriptors, pinning, dry run, job-aware exclusion, audit. | S2 |
| R6 | The mirror is treated as a backup. | A bad delete or ransomware is replicated. | Separate backup contract, versioned snapshots, offsite copy, documented difference. | S5 |
| R7 | Two writers update the same volume. | Divergent manifest/locks and lost writes. | One writer per volume, mirror single-flight, read-only adoption until promotion. | S5 |
| R8 | State is lost while the archive survives. | Jobs, docs, proposals, providers and tokens disappear. | State backup with retention and restore drill; document what is reconstructible. | S5 |
| R9 | Ollama registry or media types change. | Ingest breaks or stores an unusable bundle. | Preserve exact manifest bytes, fake-registry tests, version matrix, fail closed. | S3 |
| R10 | Private/custom Ollama registries are unreliable across versions. | `ollama pull` from Arca fails. | Runner client is the primary path; OCI `/v2` is read-only, optional and tested with Ollama 0.40.25 only. | S3/S4 |
| R11 | Registry redirects or tokens leak to an untrusted host. | Credential leak / SSRF. | Host allowlist, HTTPS-only redirects, re-check host before sending auth, reject private ranges. | S3 |
| R12 | A model is redistributed despite a restrictive licence. | Legal exposure. | Reuse manifest/lock licence policy; block runner distribution and shared mirrors for non-redistributable; acknowledgement for gated/unknown; private backup stays the operator's responsibility under the source terms. | S3/S5 |
| R13 | Ollama bundle stores only the `.gguf`. | Runtime behavior differs; licence/template lost. | Complete bundle requirement; test template/params/licence layers. | S3 |
| R14 | Git mirror or LFS explodes disk usage. | Archive fills; mirror fails. | Partial clone option, LFS opt-in, size preview, retention, free-space checks. | S6 |
| R15 | Untrusted git content executes code. | Host compromise. | No hooks/filters, `GIT_LFS_SKIP_SMUDGE`, explicit LFS fetch, quarantine, no automatic execution. | S6 |
| R16 | Paywalled papers are mirrored without rights. | Legal exposure. | Metadata-first, open-access check, link-only default, explicit confirmation. | S7 |
| R17 | HDD + many small files (datasets/git) is slow. | Timeouts and poor UX. | SSD for metadata/index, HDD for blobs, document the split, avoid millions of tiny files. | S2/S7 |
| R18 | SHA-256 is mistaken for trust. | Malicious content served as “verified”. | Integrity vs trust wording; Trust layer and signatures remain separate. | S8 |
| R19 | Scope creep turns Arca into a forge/runtime. | Loss of focus and reliability. | Non-goals in README/spec; reject push, inference, CI, issue tracker. | All |
| R20 | Single Arca is a single point of failure. | Runners cannot pull new content. | Mirror, backup, cached copies on runners, UPS/SMART, documented recovery. | S5 |
| R21 | Runner copies duplicate tens of GB per machine. | Storage cost. | Hardlink only same filesystem; document that LAN runners need their own copy; selective pull and retention. | S4 |
| R22 | Alias moves silently change what a runner gets. | Non-reproducible deployments. | Pull by release ID for pinning; aliases are explicit; record the pinned release locally. | S4 |
| R23 | Release IDs differ between runs. | Duplicate releases and broken aliases. | Canonical manifest excludes volatile fields; golden tests. | S1 |
| R24 | Read-only/adopted volumes get written during backfill. | Contract violation; corruption. | Derive in memory; write only on explicit writable backfill. | S1 |
| R25 | The UI claims speed/ETA or availability it cannot prove. | Loss of trust. | Only show measured values; `available=false` is visible; tests for empty/unavailable states. | All |

## Decision points that can change the plan

1. **Blob store before or after Ollama?** The plan puts the blob store first to
   avoid duplicating multi-gigabyte layers. A time-boxed Ollama prototype could
   run in parallel with target-only storage, but it must not create a second
   archive format.
2. **Whole-volume mirror or item mirror first?** Whole-volume mirror is simpler
   and keeps the target a valid Arca volume. Item mirror needs manifest/lock
   creation on the target and is more complex.
3. **Git full mirror or partial clone?** Full mirror preserves history but can be
   huge. Partial clone plus on-demand blobs is more complex and needs a fetch
   path for old commits.
4. **Papers: metadata-only service or archive?** Link-only is safe and useful;
   storing PDFs requires a rights decision per paper.
5. **OCI `/v2` support:** implemented read-only and tested with Ollama 0.40.25;
   extend the version matrix before relying on it for other clients, and never
   make it the only distribution path.
6. **Per-runner ACL:** may be deferred until the mirror and pull audit exist.

## Accepted risks for the first slice

- No signed releases until the Trust layer.
- No cross-volume dedup; duplicates across disks are expected.
- No automatic failover; promotion is manual.
- No guarantee for cloud-only Ollama models.
- No guarantee that an old release is available unless it is pinned or
  snapshotted.

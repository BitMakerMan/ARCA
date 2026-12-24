# Paper artifacts — proposal

**Status:** Proposal only, 2026-12-24. No manifest, lock, API or UI code has been
changed. This document records the compatible shape to implement in session S7.

**Goal:** make a paper a first-class catalog entry with title, authors, year,
DOI/arXiv identifier, licence and links to the models it describes, without
changing manifest schema 1 or turning Arca into a publisher of paywalled PDFs.

## Why a separate type

A paper is not a model, a dataset or a git project:

- its identity is bibliographic (DOI, arXiv ID, title, year), not a repository
  revision;
- many useful papers are paywalled and must stay links, never archived bytes;
- a paper usually links to one or more models, datasets or code repositories
  that already exist as items;
- the catalog should filter and search it by author, year and venue.

Using a model entry with a renamed `format` would make the downloader, the
licence policy and the runner client reason about the wrong object. A new
`kind` is clearer, and it can stay additive.

## Manifest representation

`ManifestItem` does not deny unknown fields and `kind` is an open string, so a
paper can be represented inside schema 1 without a migration. A new optional
object carries the bibliographic facts:

```json
{
  "id": "paper:attention-is-all-you-need",
  "kind": "paper",
  "category": "paper",
  "format": "metadata",
  "repo": "",
  "revision": null,
  "target": "",
  "size_gb": 0,
  "license": "arXiv-1.0",
  "gated": false,
  "redistributable": false,
  "paper": {
    "title": "Attention Is All You Need",
    "authors": ["Ashish Vaswani", "Noam Shazeer", "Niki Parmar"],
    "year": 2017,
    "venue": "NeurIPS",
    "doi": "10.48550/arXiv.1706.03762",
    "arxiv": "1706.03762",
    "url": "https://arxiv.org/abs/1706.03762",
    "pdf_url": "https://arxiv.org/pdf/1706.03762",
    "abstract": "The dominant sequence transduction models ...",
    "license": "arXiv-1.0",
    "open_access": true,
    "archived_pdf": false,
    "models": ["qwen2.5-coder"],
    "code": ["https://github.com/tensorflow/tensor2tensor"],
    "bibtex": "@inproceedings{vaswani2017attention, ...}"
  }
}
```

Field rules:

| Field | Required | Rule |
|---|---|---|
| `title` | yes | Non-empty, trimmed, at most 500 characters. |
| `authors` | yes | At least one non-empty name; display order preserved. |
| `year` | yes | Four-digit year between 1900 and the current year + 1. |
| `doi` | one identifier | Normalised without the `https://doi.org/` prefix. |
| `arxiv` | one identifier | Modern or legacy arXiv ID; stored without `arXiv:`. |
| `url` | yes | Canonical landing page; `https` unless the source only offers `http`. |
| `pdf_url` | no | Link to the publisher or arXiv PDF. |
| `license` | yes | SPDX identifier, `arXiv-1.0`, `publisher-terms` or `unknown`. |
| `open_access` | yes | Human-confirmed; defaults to `false`. |
| `archived_pdf` | yes | `true` only when the PDF is in a lock. |
| `models` | no | Catalog item IDs; unresolved links are warnings, not errors. |
| `code` | no | Public repository or project URLs. |
| `bibtex` | no | Verbatim citation supplied by the operator. |

At least one of `doi` or `arxiv` is required. The identifiers are stored
normalised so search and duplicate detection do not depend on URL spelling.

## Schema-1 compatibility

- `MANIFEST_SCHEMA` stays `1`. The `paper` object is optional and is ignored by
  readers that do not know it.
- A paper has `repo = ""`, `target = ""`, `size_gb = 0` and no lock unless a PDF
  was deliberately archived. The existing planner treats an empty repository as
  a metadata-only entry and shows no network download, so an old binary does not
  offer to download it. Old binaries still cannot render the paper fields. The
  new binary is required to display the paper fields, filter the paper kind and
  validate links.
- **Preservation caveat:** `ManifestItem` has no catch-all for unknown fields,
  so an old binary that rewrites the manifest drops the `paper` object. Before
  paper entries are used, the implementation must either add a preserved-extra
  field (`#[serde(flatten)]`), keep the object in a sidecar or lock file, or
  declare that paper entries may only be saved by a binary that knows them.
  Schema 1 remains readable in all three cases; silent loss on an old save is
  not acceptable.
- No lock schema change is needed when a PDF is archived: the PDF is a normal
  file in the lock. A lock without a PDF is valid for a link-only paper.
- The release layer treats a paper as an artifact whose release is the metadata
  revision; it must not create a synthetic download release for link-only
  entries.

## Paywalled and open-access policy

1. A paper is link-only by default. `pdf_url` points to the publisher, arXiv or
   another landing page; Arca stores metadata and never fetches the PDF.
2. A PDF is archived only when `open_access = true` and the licence permits
   redistribution, or when the operator records explicit permission. The
   confirmation is part of the manifest review and the audit entry.
3. `redistributable` follows the PDF licence, not the bibliographic metadata.
   A link-only paper can be `redistributable = false` without blocking catalog
   search.
4. A paywalled PDF is never copied into the archive, even if the URL is public
   at review time. Only the link and metadata are kept.
5. A paper PDF is served inline like any other archived PDF and follows the
   same serving rules; archived HTML and SVG artifacts keep the existing sandbox
   policy.

## Catalog, search and API

- `kind=paper` is a catalog filter, separate from the source and format axes.
- The card shows title, first author plus `et al.`, year, venue and DOI/arXiv
  badges. It does not show a model size or a download button.
- The detail view shows the abstract, full author list, licence, identifiers,
  linked models and code, and a clear **Open access PDF** or **Publisher page**
  link. A link-only paper says **Metadata only**.
- Search indexes title, authors, year, venue, DOI, arXiv ID and tags.
- `/api/catalog?kind=paper` and `/api/items/{id}` include the `paper` object;
  no new write route is added to the public plane.
- The admin manifest editor validates the object before saving. A paper is not
  added to a download plan; archiving a PDF is a separate import action with a
  preview.

## Runner and release behaviour

- A link-only paper has no blobs and is not pullable by the runner client.
- An archived open-access PDF may become a release file and can be fetched with
  the same blob rules as any other file.
- Papers never enter the Ollama store and never appear in a model pull plan.

## Validation and tests to add with the implementation

- Round-trip a schema-1 manifest with and without the `paper` object; old
  readers ignore it and the file is unchanged on save.
- Link-only paper: no lock, no download job, visible in catalog and search.
- Open-access PDF: normal lock, file hash, release descriptor, sandboxed serve.
- Paywalled URL: metadata saved, no fetch, no archived bytes.
- DOI/arXiv normalisation, invalid year, empty authors and duplicate identifier
  diagnostics.
- Model link that does not resolve: warning, not a save failure.
- Italian and English labels for the new kind, badges and empty states.

## Open questions

1. Is DOI or arXiv the canonical duplicate key when both are present? The
   proposal prefers DOI, with arXiv as a fallback.
2. Should author names be normalised (for example `Last, First`) or kept as the
   source displays them? The proposal keeps them verbatim.
3. Should `models` links be bidirectional (the model card also lists the paper)?
   The proposal starts with the paper-to-model direction only.
4. Who confirms open-access rights, and should the confirmation be a separate
   signed approval rather than a manifest field? The first slice uses the
   manifest review plus the audit log.
5. Should BibTeX be generated from the fields or stored verbatim? The proposal
   stores verbatim text and never invents missing fields.
6. Where should the `paper` object live so a mixed-version save cannot drop it?
   The manifest field is simplest, but it needs a preserved-extra field or a
   sidecar/lock representation before operators rely on round-tripping.

## Non-goals

- No paper downloader in the first slice; PDFs are imported through the normal
  manual import path after human confirmation.
- No citation graph, no full-text search inside PDFs and no publisher API
  integration.
- No change to schema 1, the lock format or the existing file routes.

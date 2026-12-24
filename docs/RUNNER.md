# Runner pull client

`arcad runner pull` materializes an archived Ollama bundle in a local Ollama
store. It reads the public, read-only Arca API, verifies every blob against the
lock, and writes the manifest last. It does not need the `ollama` binary and
never writes to the Arca server.

## Requirements

- `arcad` with the `runner` command (this branch);
- network access to the Arca public plane;
- enough free space for the bundle;
- Ollama only to run the model after the pull.

## Command

```text
arcad runner pull arca://qwen2.5-coder:1.5b \
  --server http://192.168.1.10:8080
```

Then, on the runner:

```text
ollama run arca/qwen2.5-coder:1.5b
```

The source may be a bare item id (`qwen2.5-coder`) or
`arca://<item>[:<tag>]`. The optional tag names the **local** store tag; it does
not select a historical release. Arca serves the current release of the item.

## What the client does

1. `GET /api/items/{id}` reads the item, its lock file list and its complete
   flag. An item without a lock is refused.
2. `GET /files/{id}/manifest.json` downloads the exact OCI manifest, checks its
   size and SHA-256, and compares it with the item revision.
3. For every manifest descriptor (config and layers), it finds the file with
   the same SHA-256 in the lock. A missing or size-mismatched file aborts the
   pull before anything is written to the manifest path.
4. Missing blobs are downloaded to `<blob>.part`, hashed while streaming,
   verified against the digest and size, then renamed to
   `blobs/sha256-<hex>`. A leftover `.part` file is resumed with a `Range`
   request from its current length; the prefix is hashed, the remainder is
   appended, and the whole blob is verified before the rename. If the server
   ignores `Range` or the resumed bytes do not match, the client discards the
   part and starts that blob again.
5. Existing blobs are reused by size. `--verify` re-hashes them first.
6. The manifest is written atomically, last, to
   `manifests/registry.ollama.ai/<namespace>/<model>/<tag>`.

The manifest is the completion marker: if any blob fails, the manifest is not
written and Ollama cannot load a partial model.

## Store layout

The default models directory is `OLLAMA_MODELS`, or `~/.ollama/models` when the
variable is not set. `--models-dir` overrides both.

```text
<models-dir>/
  blobs/
    sha256-<config>
    sha256-<model>
    sha256-<template>
    sha256-<system>
    sha256-<license>
  manifests/
    registry.ollama.ai/
      arca/
        qwen2.5-coder/
          1.5b
```

The local model name defaults to `arca/<item>`. `--name` accepts a name with or
without a namespace; a bare name uses the `arca` namespace. Names and tags are
lowercase ASCII letters, digits, `.`, `_` and `-`, and must start with a letter
or digit.

## Options

| Option | Meaning |
|---|---|
| `--server` | Arca base URL; default `http://127.0.0.1:8080`. |
| `--models-dir` | Ollama models directory. |
| `--name` | Store name, with or without a namespace. |
| `--tag` | Store tag; overrides the source tag. |
| `--token` | Public runner token; `ARCA_TOKEN` is also read. |
| `--verify` | Re-hash existing blobs instead of trusting their size. |
| `--dry-run` | Print the plan without creating directories or files. |
| `--json` | Print the machine-readable report. |

## Current limitations

- Only the **current release** of an item is pullable. Historical releases
  need the additive release/blob endpoints and are not exposed by the public
  file routes yet.
- A read-only OCI `/v2` endpoint is available for stock Ollama clients; see
  [OCI.md](OCI.md). `arcad runner pull` remains the path that works with the
  public runner token and without an Ollama registry client. Ollama 0.40.25 has
  no documented way to send a static token to a custom registry.
- A partial `.part` file is resumed when the server honors `Range`. A server
  that ignores it restarts the blob. Concurrent pulls into the same store are
  not coordinated; run one at a time.
- The public runner token is the only authentication. Per-runner tokens and
  ACLs belong to the Trust layer.

## Validation

The client was exercised against a live Arca instance with
`qwen2.5-coder:1.5b` (986 MB) and an isolated Ollama 0.40.25 store. Every blob
hash matched, the manifest digest matched the release, `ollama list` and
`ollama show` accepted the entry, and `/api/generate` returned `ARCA OK`.
Commands and environment are recorded in
[VALIDATION.md](VALIDATION.md#runner-pull-2026-12-24). The unit suite also
covers a partial `.part` resumed with `Range`, a server that ignores `Range`, a
corrupted part restarted from zero and a complete part committed without a
request.

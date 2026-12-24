# Read-only OCI `/v2` endpoint

Arca exposes complete Ollama bundles through a read-only implementation of the
[OCI Distribution Specification](https://github.com/opencontainers/distribution-spec)
version 2 API. A recent Ollama client can pull a model directly from Arca with
`ollama pull`; no Arca-specific client is required.

The endpoint is **optional** and additive. The public file routes and
`arcad runner pull` keep working, and Arca never implements push, upload,
delete, blob mounting or a mutable catalog.

## Quick start

```powershell
ollama pull --insecure 127.0.0.1:8080/arca/qwen2.5-coder:1.5b
ollama run 127.0.0.1:8080/arca/qwen2.5-coder:1.5b
```

The host and port belong to Arca. The repository is `arca/<item>`; the tag is a
tag recorded for the item's current release (`1.5b`, `latest`, or the
`revision_requested` tag).

Plain HTTP requires `--insecure` with Ollama 0.40.25. Use HTTPS in front of Arca
when the network is not trusted.

## Endpoints

| Method | Path | Meaning |
|---|---|---|
| `GET` | `/v2/` or `/v2` | Version discovery. Returns `{}` with `Docker-Distribution-API-Version: registry/2.0`. Anonymous. |
| `GET`, `HEAD` | `/v2/<repository>/manifests/<tag>` | Current release manifest by tag. |
| `GET`, `HEAD` | `/v2/<repository>/manifests/<digest>` | The same manifest by its exact `sha256:` digest. |
| `GET`, `HEAD` | `/v2/<repository>/blobs/<digest>` | Config or layer bytes. |

`<repository>` accepts three forms that resolve to the same item:

- `arca/<item>` (the canonical store name, for example
  `arca/qwen2.5-coder`);
- `<item>` when the item id has no slash;
- the upstream path stored in the lock, for example
  `library/qwen2.5-coder`.

Tags and digests resolve only to the **current release**. Historical aliases are
rejected instead of being silently mapped to different bytes. Only complete
Ollama items with an authoritative lock are served. A blob is served only when
the manifest references its digest and the lock lists the same digest and size.

## Responses

Manifests are the exact bytes archived from the source. Arca never re-encodes
them, so the digest in the lock stays valid.

- `Content-Type`: the archived manifest media type
  (`application/vnd.docker.distribution.manifest.v2+json`);
- `Docker-Content-Digest`: the `sha256:` manifest digest;
- `ETag`: the same digest;
- `Content-Length`: the exact manifest size.

Blobs return `application/octet-stream`, `Docker-Content-Digest`, `ETag`,
`Content-Length` and `Accept-Ranges: bytes`. `Range` requests return
`206 Partial Content` with `Content-Range`; malformed or unsatisfiable ranges are
rejected by the file server. A `HEAD` returns the full size without a body.

Ollama's legacy blob downloader expects a `Location` header when it discovers the
direct URL. Arca sets `Location` to the same blob URL, so the client can then
issue the parallel `Range` requests it uses for large layers.

Errors use the OCI error envelope:

```json
{"errors":[{"code":"MANIFEST_UNKNOWN","message":"...","detail":{}}]}
```

| Status | When |
|---|---|
| `400` | A blob reference is not a SHA-256 digest. |
| `401` | The runner token is enabled and missing or wrong (manifests and blobs only). |
| `404` | Unknown route, incomplete item, no lock, unknown tag or digest, or a blob not referenced by the current release. |
| `405` | A method other than `GET` or `HEAD` (read-only plane). |
| `500` | The lock, manifest or blob disagrees with the index, or the file changed. |

## Authentication

`GET /v2/` and `GET /v2` are anonymous, like the specification's version
endpoint. When `server.token` (or `ARCA_TOKEN`) is set, manifests and blobs
require the normal public token:

```powershell
curl.exe -H "Authorization: Bearer $env:ARCA_TOKEN" `
  http://127.0.0.1:8080/v2/arca/qwen2.5-coder/manifests/1.5b
```

The query form `?token=...` also works, but it can leak through history and logs;
prefer the header.

Ollama 0.40.25 has no documented option for sending a static bearer token to a
custom registry. Therefore `ollama pull` works directly only when Arca has no
runner token, or through a reverse proxy that adds the header. With a token
enabled, use `arcad runner pull --token ...` or the proxy. Arca does not implement
a token service or the `WWW-Authenticate` realm/challenge flow used by Docker
Hub-style registries.

## What is not exposed

- push, upload, delete, cross-repository blob mount and the `_catalog` endpoint;
- historical releases, tags that do not point at the current release,
  manifest lists and multi-platform indexes;
- arbitrary files from the item: only the config and layers named by the
  manifest;
- read-write access of any kind. The public plane stays read-only.

Docker and other OCI clients may discover `/v2/` successfully but are not a
supported target; the endpoint is implemented for Ollama bundle layouts.

## Validation

Tested on Windows 11 x86_64 with Ollama 0.40.25 against an isolated Arca
`0.6.0` instance on `127.0.0.1:18080`, using the archived
`qwen2.5-coder:1.5b` bundle (986.1 MB, five blobs). `ollama pull --insecure`
verified the manifest and every layer digest, wrote the model, and
`/api/generate` returned `ARCA OCI OK`. After Arca was stopped and the Ollama
daemon restarted, `/api/generate` still returned `ARCA OFFLINE OK` from the local
store. The host kept its internet connection during that check, so this is not an
air-gap claim. The 0.7.0 release also repeated the pull on Linux x86_64 in
Docker with `ollama/ollama:0.40.25`, then answered from a `--network none`
container after Arca was stopped. Commands, headers and the token checks are
recorded in
[VALIDATION.md](VALIDATION.md#oci-v2-pull-2026-12-24).

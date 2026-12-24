# Validation record

This page records what was actually executed for the current release. It is
evidence, not a roadmap: commands, environment and results are kept together so
a claim can be checked. The release gates themselves are in
[RELEASE.md](../RELEASE.md).

> **Historical note (2026-12-24).** This record includes tests of pre-0.7.0
> builds. Their GitHub releases, assets and tags were withdrawn; pre-0.7.0
> binaries are no longer distributed. Commands and results remain as evidence.
> References to old tags below are historical and those tags no longer exist.

## 0.7.1 — 2026-12-24

- **Code:** `main` `b3b3b69`, tagged `v0.7.1` (`d2273ee` -> `b3b3b69`),
  [release 496219966](https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1).
- **CI:** [CI run 51602185028](https://github.com/arca-localhub/ARCA/actions/runs/51602185028)
  and [Release run 51602232947](https://github.com/arca-localhub/ARCA/actions/runs/51602232947)
  completed with conclusion `success` on `b3b3b69`.
- **Release assets:** all 9 assets are present on the public release; the four
  archives match `SHA256SUMS` (Windows x86_64, Linux x86_64, Linux aarch64 and
  the installer bundle) and each sidecar matches its archive. The executable is
  not code-signed. `releases/latest` redirects to `v0.7.1`.
- **Clean Windows install:** downloaded the Windows zip and `.sha256` sidecar,
  checked SHA-256 `102121996b4bf160a2bc6ddfe27ec85e092dd848dd6a3c79b118d1eb1e4275e2`,
  extracted `arcad.exe`, and ran `arcad.exe --version` -> `arcad 0.7.1`. First
  start created `config\arca.toml`, `config\state\` and an empty `archivio\`;
  `/health` returned version `0.7.1`. Because port 8080 was already in use, the
  launcher selected `127.0.0.1:8081` and printed it.
- **First download and UI:** added `hf-internal-testing/tiny-random-bert` through
  **Download > Review & add > Add & download**. The job finished `done`, the
  item had 7 files and 539,539 bytes, and the Italian catalog showed
  **COMPLETATO** after reload.
- **Ollama runner:** archived `smollm-135m` (`ollama://library/smollm:135m`,
  91,740,268 bytes, five blobs). `arcad runner pull arca://smollm-135m` verified
  every blob, wrote the manifest last and exited 0; an isolated Ollama daemon
  using that store then ran `arca/smollm-135m:135m` and generated a response.
  The same pull with `--token` succeeded against a token-protected instance; a
  wrong token returned `HTTP 401` before any file was written.
- **Ollama OCI pull:** with Ollama 0.40.25 and an isolated `OLLAMA_MODELS`
  directory, `ollama pull --insecure 127.0.0.1:8081/arca/smollm-135m:135m`
  verified every digest and wrote the model; `ollama list` showed it at 91 MB.
  This was an instance **without** a runner token, because Ollama 0.40.25 has no
  documented static-token option.
- **LAN and tokens:** a clean 0.7.1 instance used `bind = "0.0.0.0:18080"` with
  separate runner and admin tokens. `/health` was public; `/api/catalog`
  returned `401` without the runner token and `200` with it; `/api/admin/status`
  returned `401` with only the admin token or only the runner token, and `200`
  with both. In the browser the public token gate and the admin login worked
  from the LAN address. This was a same-host request through `192.168.1.29`;
  there was no second physical PC. The firewall inbound path was not exercised:
  the network profile on the test machine was **Public** and the shell was not
  elevated.
- **Linux installer:** the 0.7.1 installer bundle was exercised in a clean
  Ubuntu 22.04 environment with and without `ARCA_VERSION`; both runs installed
  `arcad 0.7.1`. The 0.7.1 update check then returned `latest=0.7.1`,
  `available=false`, `error=null`.
- **Linux uninstall:** in the same environment, `./uninstall.sh` from the
  extracted 0.7.1 bundle removed `/usr/local/bin/arcad` and kept the
  configuration, state and archive, including `manifest.json`. With
  `ARCA_PURGE_CONFIG=1 ARCA_PURGE_STATE=1` it also removed the configuration
  and state and left the archive and manifest in place. This run used
  `ARCA_NO_SYSTEMD=1`, so no unit was present.
- **Update check:** the running 0.7.1 instance returned `current=0.7.1`,
  `latest=0.7.1`, `available=false`, `error=null`, with
  `https://github.com/arca-localhub/ARCA/releases/tag/v0.7.1` as the release URL.
- **Public site:** the seven published files matched their local SHA-256 hashes,
  both Rizzo AI Academy links returned HTTP 200, all external links on the page
  returned HTTP 200, and the internal anchors resolved. The language switch
  worked in English and Italian.

**Not verified for 0.7.1:** a physical Raspberry Pi, a 10 TB disk, power-loss and
restore drills, the 72-hour soak, a second physical PC through the Windows
firewall, the SmartScreen dialog itself (the download was made with PowerShell
and the executable was launched by `Start-Process`), Firefox and Safari, social
crawlers, and code-signing. These remain open gates; see
[RELEASE.md](../RELEASE.md).

## 0.7.0 — 2026-12-24

- **Code:** `release/0.7.0`, crate version `0.7.0`
- **Environment:** Windows 11 x86_64 with Rust 1.100.1 and Node 26.13.0; Linux
  x86_64 in Docker 27.4.0 with `rust:1.100-slim-bookworm` (glibc 2.36) and
  `ollama/ollama:0.40.25`
- **Local gates (Windows):** `cargo fmt --all -- --check`, `cargo clippy
  --locked --all-targets -- -D warnings`, `cargo test --locked --all-targets`
  (666 passed), `node --check` on both web scripts. `cargo build --locked
  --release` produced `arcad 0.7.0` in 2m07s.
- **Local gates (Linux):** `cargo test --locked --all-targets` (667 passed) and
  `cargo build --locked --release` in `rust:1.100-slim-bookworm`; the binary
  printed `arcad 0.7.0`.
- **Windows server smoke:** the 0.7.0 release binary served the production
  archive read-only on an isolated `0.0.0.0:18090` with separate state;
  `/health` reported version `0.7.0`, 66 items and 66 complete. The process was
  stopped after the Linux checks.
- **Archived response headers:** the two regression tests cover GET, HEAD and
  Range for `.html`, `.svg` and `.pdf` on `/files/`, `/{repo}/resolve/...` and
  `/datasets/.../resolve/...`. On an isolated fixture, all 27 combinations
  returned `Content-Security-Policy: sandbox; default-src 'none'` with the
  expected status and `Content-Range`, and `huggingface_hub` 2.8.0 downloaded a
  PDF, an HTML page and an SVG as both a model and a dataset.
- **Runner pull (Linux):** against the 0.7.0 Windows server on
  `host.docker.internal:18090`, `arcad runner pull arca://qwen2.5-coder:1.5b
  --models-dir /models --verify` downloaded 986.1 MB across five blobs, wrote
  the manifest last and reported the per-blob hashes. A container with
  `--network none` and the same volume then answered `ARCA LINUX RUNNER OK`, and
  `ollama list` showed `arca/qwen2.5-coder:1.5b` with id `d7372fd82851`.
- **OCI pull (Linux):** `ollama pull --insecure
  host.docker.internal:18090/arca/qwen2.5-coder:1.5b` verified every digest,
  wrote the model and answered `ARCA LINUX OCI OK`; after Arca was stopped, a
  second container with `--network none` answered `ARCA LINUX OCI OFFLINE OK`.

## 0.6.0 WIP re-release — 2026-12-24

The 2026-12-20 publication was withdrawn. Version `0.6.0` was rebuilt from
`main` at `91ca232`; the `v0.6.0` tag was re-created on that commit. The
exception to the asset-immutability rule is recorded in
[RELEASE.md](../RELEASE.md).

- **Code:** `main` `91ca232`, tagged `v0.6.0`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Node 26.13.0; Windows
  release smoke against the published asset, with isolated configuration and
  state on port 8093; `D:\ARCA_SERVER` (port 8080) was not modified
- **CI:** `main` push run `51483062309` passed all ten jobs
  (supply-chain, Ubuntu, Windows, aarch64 build, aarch64 native smoke and five
  fuzz targets). Release run `51485171460` passed all six jobs from tag
  `v0.6.0`.
- **Local gates:** `cargo fmt --all -- --check`, `cargo clippy --locked
  --all-targets -- -D warnings`, `cargo test --locked --all-targets`
  (637 passed), `node --check` on both web scripts, `cargo doc --no-deps` and
  `cargo deny --locked check` passed.
- **Published asset smoke:** the release Windows ZIP extracted to `arcad.exe`;
  `arcad.exe --version` printed `arcad 0.6.0`; `/health` reported 65 complete
  items; the embedded UI contained the WIP banner, sharing warning and
  client-side search hint; `/zip/huggingface_hub` returned a 3,323,336-byte
  attachment; a non-git item returned `400`; a PDF returned
  `Content-Disposition: inline`.

All nine release assets were downloaded through the API. The four payload
hashes matched both `SHA256SUMS` and the per-asset sidecars:

```text
e74c9de7fc417697a093af47be606b957448247406727bc551f4849c15a00c05  arca-install-0.6.0.tar.gz
f3cc3e110d84520b19ac373498fab10cd88bd29dde6e2cb0170c6d6d07cb2598  arcad-0.6.0-aarch64-unknown-linux-gnu.tar.gz
d29c06d0d888afb45f9a9a8ae27b5001fb2e1fa94fa80ed64bab585cab0e0c7d  arcad-0.6.0-x86_64-pc-windows-msvc.zip
af4e4c4b096b03d9b5b086f468468ef46c0b369a999903ca5ed296b4e0e1ee32  arcad-0.6.0-x86_64-unknown-linux-gnu.tar.gz
```

The Windows archive contained only `arcad.exe`. Both Linux archives contained
`arcad`. The installer bundle contained `install.sh`, `uninstall.sh`,
`systemd/arcad.service.in` and `arca.toml.example`. The aarch64 native smoke job
verified its checksum and ran the packaged binary. The physical Raspberry Pi,
10 TB disk, power-loss, restore, 72-hour soak, external audit and signing gates
remain open.

## Runner pull (2026-12-24)

Live test of `arcad runner pull` against a real Arca server and a real Ollama
client. The Arca instance was the production v0.6.0 process on
`127.0.0.1:8080`; it was only read, not restarted or modified.

- **Code:** branch `feat/runner-pull`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Ollama 0.40.25
- **Item:** `qwen2.5-coder`, release
  `sha256:d7372fd828518a4d38b1eb196c673c31a85f2ed302b3d1e406c4c2d1b64a0668`,
  5 blobs and a 986,048,576-byte model layer
- **Isolation:** models directory
  `%TEMP%\arca-runner-pull`; Ollama on `127.0.0.1:11435`, separate from the
  default store and port

Commands:

```powershell
cargo run --quiet -- runner pull arca://qwen2.5-coder:1.5b `
  --server http://127.0.0.1:8080 `
  --models-dir $env:TEMP\arca-runner-pull

cargo run --quiet -- runner pull arca://qwen2.5-coder:1.5b `
  --server http://127.0.0.1:8080 `
  --models-dir $env:TEMP\arca-runner-pull --verify
```

Results:

- The first run downloaded 986.1 MB and wrote the five blobs followed by the
  manifest. Every blob hash and size matched the lock; the manifest SHA-256
  matched the item revision
  (`d7372fd828518a4d38b1eb196c673c31a85f2ed302b3d1e406c4c2d1b64a0668`).
- A second run with `--verify` re-hashed the existing blobs and reported
  `reused` for all five plus the manifest, downloading nothing.
- **Interrupted download:** the 986,048,576-byte model blob was removed and its
  first 104,857,600 bytes were left in `<blob>.part`. The next run sent
  `Range: bytes=104857600-`, appended 881,190,976 bytes, reported the blob as
  `resumed`, removed the part and produced a file with SHA-256
  `29d8c98fa6b098e200069bfb88b9508dc3e85586d20cba59f8dda9a808165104`. The other
  four blobs and the manifest were reused, and the manifest was not rewritten.
- A dry run against the same item reported `planned` for every blob and
  created no directory.
- With `OLLAMA_MODELS` pointed at the test store and `OLLAMA_HOST` on port
  11435, `ollama list` showed `arca/qwen2.5-coder:1.5b` (986 MB) and
  `ollama show` reported architecture `qwen2`, 1.5B parameters and the
  Apache-2.0 licence.
- `POST /api/generate` with a fixed prompt returned `ARCA OK`; Ollama loaded
  the model from the pulled blob and reported the same name.

Not covered: historical releases (the public API exposes only the current
release), per-runner tokens and a Linux runner. A server that ignores `Range`, a
corrupted part and a complete part committed without a request are covered by
unit tests, not by a live run. The OCI `/v2` path is covered in the next section.

## OCI `/v2` pull (2026-12-24)

Live test of the read-only OCI endpoint with a real Ollama client. The Arca
instance was isolated from the production server, which was not restarted or
modified.

- **Code:** branch `feat/oci-v2` on top of `feat/runner-pull`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Ollama 0.40.25, debug build
- **Item:** `qwen2.5-coder`, release
  `sha256:d7372fd828518a4d38b1eb196c673c31a85f2ed302b3d1e406c4c2d1b64a0668`,
  857-byte manifest, five blobs, 986,062,946 bytes in total
- **Isolation:** Arca on `127.0.0.1:18080` with configuration, cache and state
  under `%TEMP%\arca-oci`; the volume pointed at `D:\ARCA_SERVER\archivio` with
  `read_only = true`. Ollama used `127.0.0.1:11435` and
  `%TEMP%\arca-oci\ollama-models`; the default store and port were untouched.
  Production Arca on `127.0.0.1:8080` stayed as it was.

Commands:

```powershell
cargo build --locked
.\target\debug\arcad.exe --config $env:TEMP\arca-oci\arca.toml serve

$env:OLLAMA_HOST = "127.0.0.1:11435"
$env:OLLAMA_MODELS = "$env:TEMP\arca-oci\ollama-models"
ollama serve

ollama pull --insecure 127.0.0.1:18080/arca/qwen2.5-coder:1.5b
ollama list
```

Results:

- `GET /v2/` returned `200` with
  `Docker-Distribution-API-Version: registry/2.0`. The manifest route returned
  the archived 857 bytes with `Content-Type:
  application/vnd.docker.distribution.manifest.v2+json` and
  `Docker-Content-Digest: sha256:d7372fd8...`.
- `ollama pull` discovered each blob, requested the 986,048,576-byte model layer
  in ten parallel 100 MB `Range` requests, verified the SHA-256 of every layer,
  printed `verifying sha256 digest`, wrote the manifest and reported `success`.
- `ollama list` showed
  `127.0.0.1:18080/arca/qwen2.5-coder:1.5b` (986 MB). The isolated blob store
  contained six files totalling 986,062,946 bytes.
- `POST /api/generate` with a fixed prompt returned `ARCA OCI OK` and
  `done=true`.
- **After Arca stopped:** `curl http://127.0.0.1:18080/v2/` failed to connect.
  The Ollama daemon was stopped and restarted with the same isolated store and
  no Arca process; `POST /api/generate` returned `ARCA OFFLINE OK` with
  `done=true`. The `llama-server` log showed the `--offline` launch flag. The
  host kept its internet connection because this test session depends on it, so
  the check proves independence from Arca, not a physically disconnected
  machine; no air-gap claim is made.
- **Token enforcement:** with `server.token = "oci-test-token"` on port 18081,
  `/v2/` returned `200` anonymously, the manifest returned `401` without a
  token, `200` with `Authorization: Bearer`, and `200` with `?token=`. A blob
  `HEAD` with the query token returned `200`, `POST` to a manifest returned
  `405`, and an unknown repository returned `404`.
- **Local gates:** `cargo fmt --all -- --check`, `cargo clippy --locked
  --all-targets -- -D warnings`, `cargo test --locked --all-targets`
  (658 passed in the library and binary suites), `node --check
  src/web/app.js` and `node --check src/web/i18n.js` passed. Seven new tests
  cover route parsing, repository forms, current-release-only resolution,
  exact manifest bytes, blob allowlisting, traversal rejection and Range
  responses.

Not covered: a physically disconnected host, HTTPS/TLS, a reverse proxy, a
stock Ollama client sending the static runner token, historical releases,
manifest lists and multi-platform indexes, Docker or other OCI clients,
tensor-layer models that use Ollama's transfer downloader, and Linux or macOS
clients.

## End-to-end QA run 0.6.x - 2026-12-21

Real end-to-end run on the 0.6.0 line, on the release binary, with isolated
configuration, state and archives. No tag or asset was produced from that
branch; the eventual re-release used `main` at `91ca232` (see the re-release
section above).

- **Code:** branch `qa/0.6.x-e2e-20261221` from `87ef318`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Node 26.13, Python 3.13.2
  with `huggingface_hub` 2.8.0, Chrome through `playwright-core` 1.66.1,
  Ollama on `127.0.0.1:11434` (`phi3.5:latest`)
- **Isolation:** `%TEMP%\arca-qa-20261221-004704`, ports 18080 and 18081;
  `D:\ARCA_SERVER` (port 8080) and `D:\archivio_ai` were not touched
- **CI:** not run for this check; all six workflows were disabled at the time
  and were re-enabled on 2026-12-24 (see the re-release section above)

### Gates on the final binary

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Clippy | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 569 passed, 0 failed in both targets |
| Web syntax | `node --check src/web/app.js` and `node --check src/web/i18n.js` | Pass |
| Release build | `cargo build --locked --release` | Pass; `arcad 0.6.0` |
| Diff hygiene | `git diff --check` | Pass |

### What the run covered

- **Hugging Face:** public model `prajjwal1/bert-tiny` (5 files, 17,991,091 B)
  and dataset `lhoestq/demo1` (3 files, 5,005 B) downloaded through the native
  engine; SHA-256, lock metadata and `mit` licence evidence checked. A gated
  repository failed closed with a clear token error and wrote no lock. The UI
  Add & download flow fetched `hf-internal-testing/tiny-random-bert` (7 files,
  539,539 B).
- **Native resume:** `openai-community/gpt2` (548.1 MB) paused from the UI with
  a partial `.arca-part`, resumed, completed, removed the partial and passed
  `verify --hash`.
- **Real clients:** `huggingface_hub` 2.8.0 in a temporary venv ran
  `model_info`, `list_repo_files`, `hf_hub_download` and `dataset_info` against
  Arca's compatibility endpoint.
- **Git:** `https://github.com/octocat/Hello-World.git` cloned commit
  `7fd1a60b01f91b314f59955a4e4d4e80d8edf11d` (28,996 B), wrote a lock and passed
  verification; a missing repository failed cleanly without a lock.
- **Files and API:** `/files` GET, HEAD headers, Range `206`, invalid Range
  `416`, missing file `404`, ETag, traversal rejection and security headers.
  Public, HF-compatible and admin endpoints were exercised, including invalid
  methods, malformed JSON, unknown IDs and missing fields. A conditional
  `If-None-Match` request returned `200` with the body rather than `304`; Arca
  does not document conditional-GET support, so this is recorded as a finding,
  not a regression.
- **Auth:** runner token gates, admin dual headers, bearer and query tokens,
  origin rejection, token persistence in `sessionStorage`, and the full browser
  auth matrix (10/10).
- **Import, manifest, volumes:** copy, hardlink, move and adopt; invalid
  sources; duplicate and conflicting files; preview/apply, base-hash conflicts,
  backups, audit and quarantining. Volumes add/adopt, duplicate roots, read-only
  toggle, cold restart, unavailable mount and `restart_required`.
- **Jobs:** pause, resume, cancel, retry, restart recovery, native download
  cancellation, source scan, index and docs logs; the retry response now points
  at the new job (see fixes below).
- **Documentation:** EN and IT proposals generated by Ollama, approved and
  published; an unsupported `fr` request fell back to EN with
  `lang_fallback=true`; stale proposal approval returned the documented `400`;
  an invalid model output failed with a clear JSON error and provider fallback
  was attempted.
- **Sharing policy:** unknown licence acknowledgement, blocked
  non-redistributable item, gated download-only item, master switch, invalid
  magnet, metrics, and backfill of v1 piece metainfo (69 pieces). A real
  peer-to-peer transfer was not performed.
- **Browser:** ten admin tabs, all seven Settings pages, import and manifest UI,
  volumes, sharing, jobs and docs on desktop; EN/IT and mobile layouts; no
  horizontal overflow. Console checks found no page errors; opening an item
  without published docs logs the expected `404` from `/api/docs/...`.
- **XSS:** item metadata containing `img`, `svg`, `iframe` and `script` payloads
  rendered as literal text in the catalog, detail dialog and search; no payload
  executed (10/10).

### Fixes found by the run

- Admin download jobs rejected a complete item even with `params.update`, while
  the engine and CLI support `update`. The job gate now accepts `force` or
  `update`; unit coverage asserts both flags.
- `POST /jobs/{id}/retry` returned the finished source job. It now returns the
  newly queued job in both `result.job` and `job`; unit coverage covers the
  result-job selection.
- Index, source-scan and documentation jobs had no log file, and docs jobs did
  not report progress. They now write logs; docs jobs report variant progress
  and stop at the next variant boundary on pause or cancel.
- Plan previews, manifest previews, summaries and `arcad plan` read
  `engine.reserve_gb` from the startup configuration, while queued jobs read the
  live control document. After changing the reserve in Settings, the preview
  could warn with the old value and the job could then fail with the new one.
  They now all use the live value; unit tests assert the requested reserve is
  used and 13/13 browser checks changed the reserve from the UI and verified the
  Add & download warning before and after restoring it.

### Not run or still open

- No real peer-to-peer transfer, wide mode or Internet peer. Policy, metainfo,
  state and metrics were tested; transfer remains **NOT RUN**.
- CI, Raspberry Pi hardware, power loss, restore, 72-hour soak, Docker/Linux
  smoke and release-asset verification were not repeated in this run.
- Low-severity observations kept as findings: `POST /sharing/enable` accepts an
  unknown item ID when `accept_license_risk=true` and then lists it as
  `redistributable: "unknown"`; a docs request whose `langs` list contains only
  unsupported codes is silently normalized to `en`; `verify --all` exits 1 when
  a selected HF item has no lock, while manual items without a lock are
  skipped.

## 0.6.x maintenance checks — 2026-12-21

Local checks for the provider-fallback and licence-metadata changes on the
0.6.0 line. These checks did not produce a tag or asset; the eventual re-release
used `main` at `91ca232`.

- **Code:** working tree on `main` after `95d0789`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, headless Edge through
  `playwright-core` 1.66.1, isolated loopback server on port 18099
- **CI:** not run for this check; all six workflows were disabled at the time
  and were re-enabled on 2026-12-24 (see the re-release section above)

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Build check | `cargo check --all-targets` | Pass |
| Library tests | `cargo test --lib` | 564 passed, 0 failed |
| Web syntax | `node --check src/web/app.js` and `node --check src/web/i18n.js` | Pass |
| Debug build | `cargo build` | Pass |
| Browser smoke | Catalog detail and Sharing table in headless Edge | Pass |

### What the local checks covered

- Documentation generation tries the task provider, then explicit fallbacks,
  then every other enabled provider when the fallback list is empty; a context
  length error retries with smaller fact packs before switching provider. Unit
  tests cover the fallback order, gated items, compaction levels and context
  errors.
- Ollama context discovery prefers `serving_context_length` from `ollama show`
  over the model's architectural maximum.
- A repository download captures the model-card licence, gated flag, source
  timestamps and storage in `repo_meta` inside the lock. Root-level README,
  LICENSE, LICENCE, COPYING, NOTICE, AUTHORS and THIRD_PARTY files are kept even
  when `allow`/`ignore` select only weights; `docs` adds explicit paths.
- The sharing policy reads the manifest first and falls back to the lock. A
  source-gated flag cannot be hidden by the manifest, and a lock-only item
  reports `redistributable = "unknown"`. Missing documentation is a warning on
  a LAN and a block in wide mode.
- API smoke on the temporary instance: the catalog reported
  `license = apache-2.0`, `license_source = repository` and
  `license_files = [README.md]` for an item with an empty manifest licence; a
  legacy lock without metadata reported its manifest licence, no files and the
  expected warning. `POST /api/admin/sharing/enable` returned the same fields
  and enabled both items under the LAN policy.
- Browser smoke: the catalog detail rendered `License from source metadata.`
  and `Archived: README.md.`; the Sharing table rendered `apache-2.0 / source
  metadata / README.md` and `mit / manifest / NO LICENCE FILE` with one policy
  warning.

CI and release assets are covered by the WIP re-release section above. Physical
Raspberry Pi hardware, power loss, restore, soak, external audit and signing
remain open and are not claimed here.

## 0.6.0 — 2026-12-20 (withdrawn)

These assets were withdrawn on 2026-12-24 and replaced by the WIP re-release
above. The dates, hashes and repository visibility below describe the original
publication and are kept as history.

- **Date:** 2026-12-20
- **Code:** `feature/0.6.0-settings-ui` head `e9f5cc7`, merged to `main` as
  `d53e827`, tagged `v0.6.0`
- **Version:** `0.6.0`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, headless Edge
  159.0.4402.72, Firefox 162.0.1 and Playwright WebKit 27.2, isolated loopback
  server
- **CI:** CI #76 (pull request), CI #77 (`main`), Crash recovery #34, Interop
  matrix #34, Soak #27, Release #5
- **Documentation:** user-facing notes are in
  [RELEASE-NOTES.md](RELEASE-NOTES.md)

### Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, `cargo check --all-targets`, 549 library tests, web syntax, debug version | Pass |
| Linux and Windows CI | Format, clippy, all-target tests, release builds, supply-chain, five fuzz targets, aarch64 build and native smoke | Pass |
| Settings browser run | Seven sub-pages, save/reload, token guard, Advanced TOML, structured sharing, checklist in Edge, Firefox and WebKit | Pass; WebKit logs a CSP warning |
| Release assets | Nine assets downloaded and verified against `SHA256SUMS` and sidecars | Pass |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |

The Raspberry Pi row stays red. Packaging is supported; physical hardware
validation is still an open release gate and is not claimed here.

### Windows checks

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --check` | Pass |
| Build check | `cargo check --all-targets` | Pass |
| Tests | `cargo test --lib` | 549 passed, 0 failed |
| Web syntax | `node --check src/web/app.js` and `node --check src/web/i18n.js` | Pass |
| Version | `arcad --version` | `arcad 0.6.0` |

CI ran `cargo fmt --all -- --check`, clippy with `--all-targets -- -D warnings`,
`cargo test --locked --all-targets` and a release build on both `ubuntu-latest`
and `windows-latest`; both jobs passed. The supply-chain job ran
`cargo deny --locked check`, the five fuzz targets completed, the aarch64 cross
build passed, and the native arm64 smoke test ran the packaged binary.

The 549 tests include the Settings cases for secret redaction, comment- and
backup-preserving access saves, non-loopback admin-token validation, the
clear-and-replace token conflict, token-source reporting from the saved file,
Advanced cache and refresh edits, and Hugging Face masking and restore.

### Settings browser run

The run used a separate configuration, state directory and archive under
`%TEMP%\arca-settings-smoke`, served by the debug binary on
`127.0.0.1:18099`. It did not touch `D:\ARCA_SERVER`, the production archive,
existing models or the live `arcad.exe`.

Playwright with headless Edge 159 and Firefox 162 ran the same checks and passed
with no page or console errors. Playwright WebKit 27.2 passed the functional
checks but logged one or two CSP console warnings about a refused stylesheet;
the page kept the nonce stylesheet (673 rules) and the computed layout, so the
warning did not break rendering. Safari was not tested.

- The Settings tab exposes seven sub-pages and marks the active one:
  Access & security, Hugging Face, Download engine, AI providers, Sharing,
  Documentation and Advanced.
- Advanced loads the raw `[sharing]` TOML, and Sharing renders the structured
  common keys with the live-discovery gate.
- Access saves a runner token and reports success. The clear checkbox empties
  the token field, and typing a new token clears the remove flag, so the two
  actions cannot be combined in the form.
- Hugging Face saves a token, reloads the page, reports the token as saved in
  the placeholder, and leaves the input empty. The saved value never reached
  the browser.
- Overview renders the five checklist steps: volume, Hugging Face, engine,
  sharing and first import.
- Edge and Firefox recorded no page or console errors; WebKit recorded the CSP
  console warning above and no page errors.

### Post-publication checks

These ran on 2026-12-20 after publication, against the same 0.6.0 binary. The
checks used temporary configuration, state and archive directories;
`D:\ARCA_SERVER` was not touched.

- **Live Hugging Face endpoint.** `POST /api/admin/settings/hf/test` with
  `https://huggingface.co`, no token, returned `ok: true`,
  `authenticated: false`, `token_verified: false`, `sample_repo: "gpt2"` and
  revision `607a30d783dfa663caf39e06633721c8d4cfcd7e`. The anonymous public-repo
  resolve works; `whoami` with a real token was not exercised.
- **Access token after restart.** `PUT /api/admin/settings/access` saved a
  runner token, wrote a timestamped backup and reported a restart. After
  stopping and starting `arcad` with the same configuration,
  `GET /api/admin/settings` returned 401 without a token and 200 with
  `Authorization: Bearer ...`; the access view reported `runner_token_set: true`
  and `runner_token_source: configuration`. `GET /health` stayed at 200. The
  admin UI loaded Settings and listed the seven sub-pages with the saved token
  in `sessionStorage`.
- **Published Windows archive.** The
  `arcad-0.6.0-x86_64-pc-windows-msvc.zip` asset was downloaded through the
  release API, its SHA-256 matched, the archive extracted to `arcad.exe`, and
  `arcad.exe --version` printed `arcad 0.6.0`.

### Release and assets

The release workflow built every package from tag `v0.6.0`; all six jobs passed.
The aarch64 native smoke step verified the archive checksum and ran the packaged
binary, which printed `arcad 0.6.0`.

All nine assets were downloaded through the authenticated release API: four
payloads, four `.sha256` sidecars and `SHA256SUMS`. Every payload hash matched
both `SHA256SUMS` and its sidecar:

```text
ea58a66fd938a422fff2b20cace2ba5f71dcd44c02626600528a94ea769d0882  arca-install-0.6.0.tar.gz
318522bd0fd7ccb923238289abda69016fa3ec58717a74cf167a852e447a33bf  arcad-0.6.0-aarch64-unknown-linux-gnu.tar.gz
cc698542318a85ec4cf01c6bc54d3434d4573cefd5b3cc7356bf163812b57f96  arcad-0.6.0-x86_64-pc-windows-msvc.zip
14096e160f0cf7d0cb6625fd9683ce87014514e2f99cabb900626a3501009af8  arcad-0.6.0-x86_64-unknown-linux-gnu.tar.gz
```

The release was published on 2026-12-20 at 22:28:28Z. The tag is annotated but
unsigned: no signing key is configured, the same limitation recorded for earlier
releases. Private-repository Actions jobs were blocked by an account billing
message, so with maintainer approval the repository was public from 21:49:18Z to
22:28:32Z for the checks and the tagged release, then restored to private. The
repository was made public again on 2026-12-24, before the re-release.

### Not verified

- Physical Raspberry Pi 4, 10 TB disk, USB power, cooling, power loss, `fsck`,
  backup restore and a 72-hour soak.
- A live Hugging Face endpoint with a real token. The anonymous test resolved
  `gpt2`; the `whoami` path and a real download were not exercised.
- An external security audit and cryptographic signing of tags or assets.
- Safari and physical mobile devices. Firefox and Playwright WebKit were tested;
  WebKit is not Safari.
- Live sharing sessions and discovery; sharing remains outside the Phase 1
  support promise.

## 0.5.0 — 2026-12-20

- **Date:** 2026-12-20
- **Code:** `feature/0.5.0-admin-navigation-volumes`, validated before merge
- **Version:** `0.5.0`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Chrome 159.0.8154.58
  headless (Playwright), isolated loopback server
- **CI:** the pull-request checks on the release head
- **Documentation:** user-facing notes are in
  [RELEASE-NOTES.md](RELEASE-NOTES.md)

### Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 538 tests per test binary, web syntax, debug build | Pass |
| Admin workflow | 43 Playwright checks: tab order, Volumes analytics, detail dialog, catalog filter, Jobs filter, Import, Italian pass | Pass |
| Volume actions | 17 Playwright checks: plan/add actions, read-only confirmation, restart prompt and banner, Italian pass | Pass |
| Restart and read-only | 9 Playwright checks after a real restart: banner cleared, read-only badge, writes refused, Italian labels | Pass |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |

The Raspberry Pi row stays red. Packaging is supported; physical hardware
validation is still an open release gate and is not claimed here.

### Windows checks

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass; Cargo still warns that `package.homepage` duplicates `package.repository` |
| Tests | `cargo test --locked --all-targets` | 538 passed per test binary, 0 failed |
| Web syntax | `node --check src/web/app.js` and `node --check src/web/i18n.js` | Pass |
| Version | `arcad --version` | `arcad 0.5.0` |

The new `volumes::tests::aggregates_complete_and_planned_bytes_by_kind` test is
part of the 538. It checks complete and planned bytes, item counts and per-kind
totals against a fixed index.

### Isolated browser run

The browser run used a separate configuration, state directory and archive under
`%TEMP%\arca-ui-050`, served by the debug binary on `127.0.0.1:8099`. It did not
touch `D:\ARCA_SERVER`, the production archive, existing models or the live
`arcad.exe`. The instance mounted two volumes with seven items and a separate
read-only toggle.

Playwright with headless Chrome ran 69 checks in three passes:

- **Workflow and analytics (43 checks).** The tab order is Overview → Volumes →
  Add & download → Import → Plan & operations → Jobs → Sharing → Engines →
  Manifest editor → Docs & proposals. The old combined tab is gone. The Volumes
  tab rendered two cards, four storage KPIs, three doughnuts, one arc per
  complete kind, two stacked capacity bars and the planned sizes. The global
  doughnut showed 370.0 GB with the Models/Datasets/Software split; each volume
  doughnut showed its own ready count. The detail dialog showed capacity,
  composition, the largest items table and the action buttons.
- **Catalog and jobs (part of the 43 checks).** Browse items opened the catalog
  filtered to `archivio`, the option list carried per-volume counts, and reset
  restored all seven items. The Jobs filter exposed seven statuses with counts,
  a Done job, a filtered empty state for Cancelled, and the unfiltered list on
  All. Import contained the source form and the local scan.
- **Volume actions (17 checks).** Plan for this volume opened Plan & operations
  with that volume selected. Add an item opened Add & download on the same
  volume. Toggling a writable volume asked for confirmation, then showed the
  styled **Restart arcad** prompt with Later/Restart now. Later kept the pending
  restart banner, and the Italian pass translated the banner and the prompt.
- **After restart (9 checks).** The server was stopped and started again. The
  banner cleared, the cold volume showed **read-only**, Add an item was disabled,
  the detail dialog carried the read-only badge and its doughnut, and the Italian
  labels for Allow writes and Add an item were correct.
- No page errors or CSP violations were recorded. Dynamic chart and capacity
  sizes are applied through CSSOM after rendering, so the nonce-based
  `style-src` policy stays in force.

The isolated API reported `archive_bytes` 130.0 GB and `planned_bytes` 130.0 GB
for `archivio`, and 240.0 GB and 30.0 GB for `cold`. The global totals were
370.0 GB complete and 160.0 GB planned, matching the index and the rendered KPIs.

### Not verified

- Physical Raspberry Pi 4, 10 TB disk, USB power, cooling, power loss, `fsck`,
  backup restore and a 72-hour soak.
- A live UNC or NAS mount. UNC and verbatim Windows paths are handled in the
  code, but no network share was mounted for this run.
- An external security audit and cryptographic signing of tags or assets.
- Safari, Firefox and physical mobile devices; the browser evidence is headless
  Chrome only.
- Hugging Face, git-clone, magnet-transfer and local-LLM documentation runs.
  The manifest, lock and public wire contracts are unchanged from 0.3.0, so the
  0.3.0 records below remain the evidence for those flows.

## 0.4.0 — 2026-12-20

- **Date:** 2026-12-20
- **Code:** `feature/0.4.0-admin-experience`, validated before merge
- **Version:** `0.4.0`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Chrome 159.0.8154.58
  headless (Playwright), isolated loopback server
- **CI:** the pull-request checks on the release head
- **Documentation:** user-facing notes are in
  [RELEASE-NOTES.md](RELEASE-NOTES.md)

### Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 537 tests per test binary, web syntax, release build | Pass |
| Admin browser flow | 36 Playwright checks against a live isolated server | Pass |
| Italian interface | Audit of every admin tab | Pass |
| Volume administration | Unit and browser checks for check, create, adopt, read-only and hash guards | Pass |
| Sharing master switch | Unit checks for schema 2, migration, start/metadata gating and the live-session kill switch | Pass |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |

The Raspberry Pi row stays red. Packaging is supported; physical hardware
validation is still an open release gate and is not claimed here.

### Windows checks

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass; Cargo still warns that `package.homepage` duplicates `package.repository` |
| Tests | `cargo test --locked --all-targets` | 537 passed per test binary, 0 failed |
| Web syntax | `node --check src/web/app.js` and `node --check src/web/i18n.js` | Pass |
| Release build | `cargo build --locked --release` | `arcad 0.4.0` |

### Isolated browser run

The browser run used a separate configuration, state directory and archive under
`%TEMP%\arca-ui-040`, served by the debug binary on `127.0.0.1:8099`. It did not
touch `D:\ARCA_SERVER`, the production archive, existing models or the live
`arcad.exe`.

Playwright with headless Chrome ran 36 checks against the real server:

- the catalog loaded and all ten consolidated admin tabs were present, with no
  duplicate Proposals tab;
- the P2P chip appeared while the master switch was on, disappeared when it was
  turned off, and returned when it was turned back on; the off toast appeared;
- the existing volume card rendered, the Add volume dialog opened, a nested
  folder was rejected, a valid folder passed the read-only check and reported
  `will_create` and `empty`;
- the restart prompt showed the title, the manual-restart explanation and both
  buttons; after saving, exactly one restart banner named the new volume;
- the Italian pass translated the tabs, the Add volume button, the restart
  banner and the free-space line;
- the volume dropdown offered the configured volume; the item id was derived
  from the repository tail; the default, dataset and custom-category targets
  were deterministic; an invalid source produced an explicit error;
- no page errors were recorded.

The screenshots were reviewed for the volume dialog, the restart prompt, the
resulting volume page and the Add & download tab.

### Italian audit

A separate Playwright pass visited all ten admin tabs with the interface set to
Italian and collected the rendered text. Overview, Add & download, Manifest
editor, Plan & operations, Sharing, Import, Volumes & sources, Engines, Jobs and
Docs & proposals had no remaining English function words. The audit also covered
composed plan rows, counted rows, the verify button, the volume and restart
dialogs, and the three-step **How it works** panel.

### Volume and sharing checks

- Rust tests create a new volume with `manifest.json` and `00_meta`, adopt an
  existing archive as read-only, toggle `read_only` in place, refuse duplicate
  roots and non-empty new folders, and reject a stale base SHA-256. The browser
  run covers nested-root rejection and the restart-required flow.
- Sharing tests cover schema 2 atomic persistence, the master switch independent
  from item opt-ins, a schema 1 upgrade that keeps opt-ins but starts with the
  master off, refusal of `start` and magnet metadata while the master is off,
  and `set_master(false)` stopping a live seed session within the timeout while
  preserving the opt-in.
- Manifest tests cover the preview diff and the replacement gate: an upsert of
  an existing id needs `confirm_replace` before the apply step continues.
- The full configuration loader validates the candidate volume file before the
  admin route replaces it; the route writes a timestamped backup and returns
  `restart_required: true`.

### Not verified

- Physical Raspberry Pi 4, 10 TB disk, USB power, cooling, power loss, `fsck`,
  backup restore and a 72-hour soak.
- A live UNC or NAS mount. UNC and verbatim Windows paths are handled in the
  code, but no network share was mounted for this run.
- An external security audit and cryptographic signing of tags or assets.
- Safari, Firefox and physical mobile devices; the browser evidence is headless
  Chrome only.
- Hugging Face, git-clone, magnet-transfer and local-LLM documentation runs.
  The manifest, lock and public wire contracts are unchanged from 0.3.0, so the
  0.3.0 records below remain the evidence for those flows.

## 0.3.0 — 2026-12-20

- **Date:** 2026-12-20
- **Code:** `feature/0.3.0-sharing-complete`, validated before merge
- **Version:** `0.3.0`
- **Environment:** Windows 11 x86_64, Rust 1.100.1, Chrome headless, local Ollama
- **CI:** the pull-request checks on the release head
- **Documentation:** user-facing notes are in
  [RELEASE-NOTES.md](RELEASE-NOTES.md)

### Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 529 tests per test binary, web syntax, release build | Pass |
| Add & download | Real Hugging Face inspect, manifest preview/apply, 7-file download, hash verification | Pass |
| Bilingual docs | Ollama generation, English and Italian proposals, per-language approval, API fallback | Pass |
| Git and import | Local git clone, two-file folder import, hashes and catalog | Pass |
| Sharing settings | Load, save, backup, conflict, invalid value, restart | Pass |
| Sharing actions | Backfill, opt-in, start, pause, restart persistence, resume, stop | Pass |
| Magnet download | Metadata exchange, swarm transfer, lock, catalog, listener reuse | Pass |
| Browser UI | English/Italian switch, wizard, docs, sharing, mobile layout, console | Pass |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |

The Raspberry Pi row stays red. Packaging is supported; physical hardware
validation is still an open release gate and is not claimed here.

### Windows checks

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 529 passed per test binary, 0 failed |
| Web syntax | `node --check src/web/app.js` | Pass |
| Release build | `cargo build --locked --release` | `arcad 0.3.0` |

### Isolated end-to-end run

The E2E run used the release binary on three loopback instances with separate
configuration, state and archive directories created for the test. It did not
touch `D:\ARCA_SERVER`, the production archive, existing models or the live
`arcad.exe`. The instances used admin tokens scoped to the test and a local
Ollama endpoint.

| Phase | Evidence | Result |
|---|---|---|
| Hugging Face | `hf-internal-testing/tiny-random-bert`, commit `f171d7baecaf37b5da5a3616d8833b9969753535`, 7 files, 539539 bytes | Inspect, preview, apply, backup, audit, download, verify |
| Manifest conflict | Apply with a stale `base_sha256` | `409`, no write |
| Docs | English and Italian proposals from `gemma3:4b`, separately approved | `docs.json`, `docs.md`, `docs.it.json`, `docs.it.md` |
| Docs API | `?lang=it`, default request, `?lang=fr` | Italian served, English default, English fallback |
| Git | Local fixture at `e1ca8d837f0014666063fb3305997975d3d02e39` | Clone, `repo_type=git`, commit in lock |
| Import | Two files, 300072 bytes, copy mode | Both SHA-256 values match, catalog complete |
| Sharing settings | `max_sessions` 4 to 3, new comment | Backup written, server section and volumes preserved, value loaded after restart |
| Sharing settings errors | Old hash and invalid mode | `409` and `400`; configuration unchanged |
| Sharing actions | Backfill, opt-in with acknowledgement, start, pause | Piece hashes derived, licence ack stored, session live, pause persisted |
| Pause restart | Restart while paused | `paused=true` survives; sessions do not resume automatically |
| Resume and stop | Resume, then stop | Pause cleared, session starts, stop clears the session |
| Magnet | Info hash `09cbcac3c740cc1a916f3c86c6ba777e4e1b408f`, 139 metadata bytes, 1 piece, 1 peer | 135024 bytes transferred, both file hashes match, lock and catalog complete |

The magnet run exposed a real lifecycle defect: after a session stopped, its uTP
dispatcher kept the UDP port bound, so a following session failed with
`os error 10048`. The fix cancels the dispatcher when the last transport handle
is dropped and awaits the aborted accept task before the session reports
stopped. A regression test drops a transport and rebinds the same UDP port; the
E2E run then stopped a session and started another on the same address without
restarting `arcad`.

### Browser checks

Playwright with headless Chrome loaded the real server, not the mock harness:

- four catalog items rendered, including the downloaded swarm item;
- the English/Italian switch changed the admin and public copy, and the choice
  survived a reload;
- the Download wizard normalized a real Hugging Face URL and showed commit
  `f171d7baecaf37b5da5a3616d8833b9969753535` and the licence from the live
  inspection;
- the Documentation tab opened the Italian variant and showed the Italian
  language badge;
- the Sharing tab loaded the saved `[sharing]` block, the magnet panel and the
  test items;
- a 390-pixel viewport had no horizontal overflow in the admin console;
- no unexpected console errors were recorded.

The earlier mock-server suite also exercised the wizard conflict path, the
sharing settings save path, the magnet form, the language switch and a 15-section
translation scan with no leftover dictionary keys in the tested screens.

### Compatibility checks

- An English document without a `lang` field is served as English.
- An archive with only `docs.json` / `docs.md` remains readable.
- The public response is additive; existing fields are unchanged.
- `state/sharing.json` without `paused` loads with the default `false`.
- Manifest, lock and wire contracts are unchanged from 0.2.6.

### Not verified

- Physical Raspberry Pi 4, 10 TB disk, USB power, cooling, power loss, `fsck`,
  backup restore and a 72-hour soak.
- An external security audit and cryptographic signing of tags or assets.
- Docker/GHCR publication; there is no Dockerfile and no registry publish
  workflow.
- Cloud LLM providers and very small models for documentation generation.
- Safari, Firefox and physical mobile devices.
- The GLM download and import; the operator will import it through Arca.
- Concurrent sharing sessions on one `sharing.listen` address. The listener is a
  single socket; sequential sessions work, but a second live session on the same
  address returns a bind error. Use another address or another instance.

## 0.2.6 record (2026-12-19)

- **Date:** 2026-12-19
- **Code:** `v0.2.6` release tree, validated on the pull-request head before merge
- **Version:** `0.2.6`
- **Branch:** `release/linux-packaging`, merged to `main` for the tag
- **CI:** [PR #12 checks](https://github.com/BitMakerMan/ARCA/pull/12/checks)
  on the pull-request head, all green
- **Documentation:** this record is part of the release tree; user-facing notes
  are in [RELEASE-NOTES.md](RELEASE-NOTES.md)

## Result summary

| Target | What ran | Result |
|---|---|---|
| Windows 11 x86_64 | Format, clippy, 512 tests, `cargo deny`, web syntax, release build, live server smoke | Pass |
| Linux x86_64 (Ubuntu 24.04.1, WSL2, systemd 255) | Format, clippy, 512 tests, release build, shellcheck, live server smoke, installer/upgrade/uninstall, mount guard, systemd hardening | Pass |
| Linux aarch64 | CI cross build and native arm64 smoke on `ubuntu-24.04-arm` | Pass |
| Release assets | Local rehearsal of the zip, tar, installer bundle, per-asset `.sha256` and `SHA256SUMS` | Pass (layout and checksums) |
| Raspberry Pi 4 + 10 TB HDD | Physical install, power loss, restore, 72-hour soak | **Not run** |
| Sharing stack | Fuzz in CI, pinned interop 16/16, soak smoke in CI, crash/restart 6/6 | Pass |
| Documentation | Relative-link resolution (36 tracked files, 137 links), CLI help review, platform-claims review | Pass |

The Raspberry Pi row is deliberately red: packaging is supported, hardware
validation is a release gate and is not claimed here.

## Windows

Environment: Windows 11 Home, Rust 1.100.1, x86_64-pc-windows-msvc.

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 512 passed |
| Supply chain | `cargo deny --locked check` | Pass (accepted advisories, see `deny.toml`) |
| Web syntax | `node --check src/web/app.js` | Pass |
| Release build | `cargo build --locked --release` | `arcad 0.2.6` |
| Live smoke | `arcad init`, then `arcad --config ... serve --bind 127.0.0.1:18082` | Pass |

The live smoke created an empty instance and verified:

- `GET /health` returned `status=ok`, `version=0.2.6`, `items=0`.
- `GET /api/catalog` returned an empty, well-formed catalog.
- `GET /` returned the embedded UI (`200`, about 320 KiB) with a
  `Content-Security-Policy` header.
- `GET /api/admin/sharing/status` reported `sharing.enabled=false` with zero
  opt-ins and zero sessions.

## Linux x86_64

Environment: WSL2 Ubuntu 24.04.1 LTS, systemd 255 (255.4-1ubuntu8.4), x86_64.
The repository was mounted from the Windows checkout; the Cargo target
directory was kept inside the Linux filesystem.

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Pass |
| Lints | `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Tests | `cargo test --locked --all-targets` | 512 passed |
| Release build | `cargo build --locked --release` | `arcad 0.2.6` |
| Shell syntax | `bash -n build.sh packaging/linux/install.sh packaging/linux/uninstall.sh` | Pass |
| Shellcheck | `shellcheck -x build.sh packaging/linux/install.sh packaging/linux/uninstall.sh` | Pass |
| Live smoke | init plus `serve --bind 127.0.0.1:18081` | Pass |
| Dry run | `ARCA_DRY_RUN=1 ARCA_BINARY=... ./packaging/linux/install.sh` | Pass (rendered config and unit, wrote nothing) |
| Installer | `ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh` | Pass |
| Unit verification | `systemd-analyze verify /etc/systemd/system/arcad.service` | Pass |
| Sandbox score | `systemd-analyze security arcad.service` | 4.4 OK (systemd 255) |
| Upgrade | installer run a second time | Configuration SHA-256 unchanged |
| Mount guard | installed unit and installer with the ext4 disk unmounted | Unit `inactive`, `ConditionResult=no`; installer exit 1 |
| Uninstall | `./packaging/linux/uninstall.sh` | Binary and unit removed; config, state and archive kept |

The installer lifecycle used a fresh 2 GiB ext4 loop device mounted at
`/mnt/arca`. After install:

- `systemctl is-active arcad` returned `active`.
- `GET http://127.0.0.1:8080/health` returned `status=ok`, `version=0.2.6`.
- The unit ran as `User=arca`, `Group=arca`, `ProtectSystem=strict`,
  `NoNewPrivileges=yes`.
- `systemd-analyze verify` accepted the unit.
- Permissions were `640 root:arca` for `/etc/arca/arca.toml` and
  `/etc/arca/arca.env`, and `750 arca:arca` for `/var/lib/arca` and
  `/mnt/arca/archivio`.
- The mount guard failed closed with `error: /mnt/arca is not a mount point`
  and exit code 1; the installed unit showed `ActiveState=inactive` and
  `ConditionResult=no`.
- After remounting the same image, `systemctl start arcad` returned `active` and
  `/health` answered again.
- The second install stopped the service before replacing the binary, kept the
  configuration, restarted the service and passed the health check.
- The uninstaller removed the unit and binary and kept `/etc/arca/arca.toml`,
  `/var/lib/arca` and `/mnt/arca/archivio/manifest.json`.

The local WSL build needs glibc 2.39 because it is built on Ubuntu 24.04. That
is a property of a developer build, not of the release artifact: the release
workflow builds x86_64 on Ubuntu 22.04 and fails if the artifact requires glibc
above 2.36.

`node` is not installed in WSL, so the JavaScript syntax check runs on Windows;
the Linux run reports this explicitly instead of skipping silently.

## Release assets

The asset layout from `.github/workflows/release.yml` was rehearsed locally with
the Windows and Linux x86_64 binaries:

- `arcad-0.2.6-x86_64-unknown-linux-gnu.tar.gz` contains `arcad` at the archive
  root.
- `arca-install-0.2.6.tar.gz` contains `install.sh`, `uninstall.sh`,
  `arca.toml.example` and `systemd/arcad.service.in`.
- `arcad-0.2.6-x86_64-pc-windows-msvc.zip` contains `arcad.exe`.
- Each archive has a matching `.sha256` file, and a combined `SHA256SUMS`
  verifies all three with `sha256sum -c`.

This is a layout and checksum rehearsal, not a signature. The release assets
remain unsigned; signing is listed as an open item in `RELEASE.md` and
`SECURITY.md`.

## Linux aarch64 and Raspberry Pi

CI on the release line (PR #12 head):

- `aarch64 build`: `cross build --locked --release
  --target aarch64-unknown-linux-gnu`, then `readelf` confirms AArch64.
- `aarch64 native smoke`: the built artifact runs on an `ubuntu-24.04-arm`
  hosted runner and prints the expected version.

A local `cargo check --target aarch64-unknown-linux-gnu` on the Windows host was
not used as evidence because the host has no
`aarch64-linux-gnu-gcc`; the target build is exercised by CI instead.

No physical Raspberry Pi, 10 TB HDD, USB enclosure, power-loss run, restore run
or 72-hour soak was available. Those gates stay open in
[RELEASE.md](../RELEASE.md), and the documentation must not call the Pi
hardware-validated until they are recorded.

## Sharing and security checks

The 512 unique tests include 10 policy unit tests plus manager tests for
enable/start gating. They cover:

- a clear, non-gated licence is allowed on a LAN without an acknowledgement;
- `redistributable = false` is blocked even with an acknowledgement;
- gated, conditional, unknown and undeclared items need a matching
  acknowledgement;
- changing the licence or redistribution facts invalidates an old
  acknowledgement;
- wide mode blocks gated, unlicensed and conditional items;
- a missing manifest entry is unknown and needs an acknowledgement on a LAN;
- download-only opt-in and `auto` without complete files stay allowed;
- `auto` with complete files requires the acknowledgement;
- pickle-based file names produce a warning without changing the decision.

Local Docker runs on 2026-12-19 (Docker Desktop 4.37.1, engine 29.1.3,
privileged Ubuntu 24.04 container with Docker-in-Docker and `vfs` storage):

- **Interop matrix:** 16/16 required cells passed against qBittorrent `v5.3.1`
  (digest `sha256:e1f616788e97894585e831da5a104aa09c6d91526fd00d5d931fff047dc3d8bf`)
  and Transmission `4.1.5 (004527f8d1)` (digest
  `sha256:1e4550fd5a2ad828a77b80f7ebdebf1d28d1b442f6047a9dd4c307e4a3666a2a`),
  `arcad 0.2.6`. The machine-readable result is
  `interop/results/matrix-20261219T181848Z.json`.
- **Crash/restart:** 6/6 scenarios passed (`before-mapping`, `after-mapping`,
  `mid-download`, `after-pieces`, `during-lock-write`, `during-shutdown`),
  `arcad 0.2.6`. The result is
  `tools/crash/results/crash-20261219T180648Z.json`.

CI on the pull-request head is the [PR #12 check
suite](https://github.com/BitMakerMan/ARCA/pull/12/checks): Windows, Ubuntu,
aarch64 build, native arm64 smoke, five fuzz targets, supply chain, the pinned
client matrix, crash/restart and the soak smoke.

`cargo deny --locked check` reports no advisory, ban, licence or source
violation. The two accepted advisories (`ringbuf`, `chrono`) remain documented in
`SECURITY.md` and `deny.toml`.

## Not verified

These items are not covered by this record:

- physical Raspberry Pi 4, 10 TB disk, USB power and cooling;
- power loss and `fsck`, backup restore and a 72-hour soak;
- an external security audit (the review scope is the sharing stack and supply
  chain, not a full audit);
- cryptographic signing of tags or release assets;
- a Windows service installer, MSI/MSIX, official Docker images and a second UI
  language;
- the Trust layer and a public sharing network. Sharing remains opt-in, per-item
  and disabled by default.

## Reproduce

Windows:

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo deny --locked check
node --check src/web/app.js
cargo build --locked --release
.\target\release\arcad.exe --version
```

Linux (from a source checkout):

```console
cargo test --locked --all-targets
cargo build --locked --release
sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
systemctl is-active arcad
curl -fsS http://127.0.0.1:8080/health
sudo ./packaging/linux/uninstall.sh
```

The installer test also needs a mounted ext4 archive path. Do not run it against
production data; use a disposable VM or loop device.

Release asset layout (after a build):

```console
tar -tzf arcad-0.2.6-x86_64-unknown-linux-gnu.tar.gz
tar -tzf arca-install-0.2.6.tar.gz
sha256sum -c SHA256SUMS
```
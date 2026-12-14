# Contributing to Arca

Thanks for taking the time to improve Arca. This document explains how to build
the project, what the code expects from you, and how to send a change that can
be merged without friction.

## Before you start

- Read [README.md](README.md) for the product model and [PLAN.md](PLAN.md) for
  the roadmap and the non-negotiable principles.
- Search the existing issues and pull requests before opening a new one.
- For a substantial feature, open an issue first so the design can be discussed
  before you invest in the implementation.
- Participation is covered by [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## Build

Arca is a single Rust binary with no runtime dependencies.

Requirements:

- Rust stable (the repository pins it in `rust-toolchain.toml`)
- On Windows: the MSVC toolchain and the Windows SDK
- On Linux: a C toolchain and OpenSSL headers are not required; TLS uses rustls

Build and run:

```powershell
cargo build --release
.\target\release\arcad.exe
```

`build.ps1` wraps the same command on Windows. The binary creates `config\` and
`archivio\` next to itself; the repository ignores both.

## Checks

Every change must pass the same checks as CI:

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
node --check src\web\app.js
```

The web UI lives in `src/web/` and is embedded in the binary at compile time. It
must not call external services. If you change the UI, load the server and check
the affected screens in a browser.

## Code map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | CLI entry point, portable launcher |
| `src/server.rs` | Public HTTP server, read-only routes, embedded web assets |
| `src/admin.rs` | Admin console API |
| `src/archive.rs` | Manifest, locks, checksums and archive layout |
| `src/hf.rs` | Native Hugging Face client |
| `src/engine.rs` | Download engine: inventory, resume, verification |
| `src/import.rs` | Import and adoption of local content |
| `src/jobs.rs` | Background jobs |
| `src/planning.rs` | Plan and manifest maintenance |
| `src/docs.rs` | Documentation proposals |
| `src/web/` | HTML, CSS and JavaScript for the UI |

## Invariants

These rules are not style preferences. A change that breaks them cannot be
accepted:

1. **Arca starts empty.** Never ship a prebuilt catalog or reach into a user's
   existing archive without an explicit command.
2. **The public plane is read-only.** No public route writes to a volume.
3. **The LLM proposes, Arca decides.** Model output never writes
   `manifest.json`, locks or archive files directly. It produces proposals that
   code validates and a human approves.
4. **One item, one volume.** No JBOD, no spanning, no silent relocation.
5. **Locks are the truth.** An item is served only when a valid lock and
   checksums exist. Incomplete downloads are never exposed.
6. **Downloads are never interrupted.** Import and indexing do not modify
   in-flight downloads, their cache, locks or partial files.
7. **The archive layout is a contract.** Keep `manifest.json`, `00_meta/`,
   `01_modelli/`, `02_dataset/` and `03_software/` compatible with existing
   archives.
8. **No telemetry.** The UI and server do not call external services.

## Tests

- Add a regression test for every bug fix.
- Keep tests hermetic: use temporary directories, never a real archive.
- Do not require network access in tests. The Hugging Face client tests are
  offline by design.
- Run the full suite before opening a pull request.

## Commits and pull requests

- Use short imperative commit subjects, for example
  `import: reject incomplete safetensors downloads`.
- Keep a commit focused. Separate refactors from behavior changes.
- Describe user-visible changes in `CHANGELOG.md` under an unreleased section.
- In the pull request, explain the problem, the approach and how you tested it.
- Update `README.md` or `docs/` when behavior, configuration or the API changes.

## Style

- Rust 2021, standard formatting. Match the surrounding code.
- US English for comments, messages, documentation and UI text.
- Error messages are lower-case and have no trailing period:
  `cannot read manifest`.
- User-facing text is direct and precise; avoid marketing language.
- Do not add dependencies without a clear reason. Prefer the standard library.
- Do not introduce Python, Node or a database as a runtime dependency.

## License

By contributing, you agree that your contribution is licensed under the MIT
License, as described in [LICENSE](LICENSE).
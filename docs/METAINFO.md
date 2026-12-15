# Metainfo and swarm identity

Metainfo is the library-level description Arca derives for an item so a future
sharing runtime can identify it and verify its bytes without re-reading the
whole item on every request. It is not a manifest change and it is not enabled
by default: nothing is shared and no metainfo is generated unless an item is
explicitly opted in by the caller.

This page describes the operator-visible behaviour of the metainfo layer in
`src/metainfo/`. It does not document a transport, peer discovery or a sharing
UI; none of those are part of this package.

## What metainfo contains

For a complete item Arca computes:

- a **piece size** chosen from the item's total size;
- an ordered list of **piece roots**, one SHA-1 digest per piece;
- the **protocol adapter** identity, currently `v1` (BitTorrent v1);
- the opaque **swarm key**, the 20-byte SHA-1 hash of the v1 info dictionary.

The canonical byte stream is the item's files in sorted normalized relative
path order, concatenated without separators or padding. Empty files add no
bytes. The piece size follows
`next_power_of_two(clamp(total_bytes / 8192, 256 KiB, 32 MiB))`, so large items
get larger pieces and the root list stays bounded. A zero-byte item is not
shareable because it has no piece stream.

The swarm key and piece roots are derived only from local files and the lock.
Derivation never contacts the network.

## Lock fields

Metainfo is stored additively in the item lock at
`00_meta/locks/<id>.json`. Three optional fields carry it:

| Field | Meaning |
|---|---|
| `piece_size` | Nominal bytes per piece, except the short final piece. |
| `pieces` | Ordered lowercase hex SHA-1 roots, one per piece. |
| `piece_protocol` | Adapter identity. Currently `v1`; absent means "not derived". |

A lock with none of these fields is a valid legacy lock. A lock with only some
of them is treated as partial and is repopulated on the next eligible
derivation. An unknown `piece_protocol` value is refused rather than guessed.

The manifest schema is unchanged. Metainfo writes use the narrow lock writer
that updates only the lock JSON; they do not rewrite checksums, selections or
the provenance log, and they never touch the manifest or item files.

## Lazy first-share generation

Metainfo is generated lazily, the first time an eligible item is prepared for
sharing. Existing locks are not migrated in bulk. A legacy lock is backfilled
only when it is requested.

The eligibility gate requires all of the following:

- the caller explicitly sets the opt-in flag;
- the item has a non-zero byte stream;
- the lock and files pass the existing size and per-file SHA-256 checks.

When the caller opts out, the gate returns a not-eligible outcome without
reading, hashing or writing any file. There is no default sharing.

The preparation surface accepts these options:

| Option | Behaviour |
|---|---|
| `opted_in` | Required. `false` returns not eligible without hashing. |
| `reverify` | Re-read and re-hash the item, then compare against stored roots. |
| `force` | Accept derived roots over a conflict, or overwrite a stored conflict when persisting. |
| `persist` | Write metainfo into the lock. `false` keeps it in memory only. |

The successful result carries the swarm key, the metainfo and an outcome that
distinguishes fresh derivation, reuse of stored metainfo and in-memory-only
metainfo. A conflict is returned as a separate outcome and is never silently
overwritten.

## Explicit verify and reuse

By default, a complete lock reuses its persisted roots without re-hashing the
files. This keeps repeated sharing requests cheap and follows the resolution
that full verification runs at first share and on explicit verify.

Requesting `reverify` re-reads the files, checks size and SHA-256, rebuilds the
piece roots and compares them with the stored values:

- unchanged bytes return a reuse outcome and do not rewrite the lock;
- changed bytes with different roots return a conflict unless `force` is set;
- unreadable or missing files return an I/O error;
- a tampered stored root is reported as a conflict, not trusted.

`verify_item` performs the same read-only file and piece checks against a
complete lock. It never appends provenance and never rewrites the lock.

## Conflicts

A conflict means the item bytes no longer match the metainfo stored in the
lock. Treat it as drift or corruption: stop serving, inspect or restore the
item, then re-derive explicitly. Do not treat a conflict as a signal to keep
the old roots or to overwrite them silently. `force` exists for an operator who
has resolved the drift and wants to accept the new bytes.

## Read-only volumes

Adopted volumes can be marked read-only. Derivation and verification only read
files, so they work on such volumes. Persistence does not: pass `persist =
false` to receive in-memory metainfo, or enable writes on the volume before
persisting.

With `persist = true` on a volume whose lock cannot be written, the write error
is surfaced. Arca never claims that metainfo was persisted when it was not and
never force-rewrites a read-only lock.

## Backfill expectations

Backfill is the lazy derivation and persistence of metainfo for a lock that
predates this feature. It happens on the first eligible preparation, not at
startup and not as part of a scan. An explicit verify can be used to confirm
existing roots.

The cost is proportional to the item size: each file is read once for the
SHA-256 gate and the canonical stream is hashed once for the piece roots. There
is no resumable backfill yet; for very large archives, schedule backfill when
the archive is idle. The size-tiered piece policy keeps the number of roots
bounded, but it does not shorten the hashing time.

Preparation is synchronous library work on the calling thread. A future sharing
runtime that runs inside an async server should execute preparation with
something like `tokio::task::spawn_blocking` so a long derivation does not block
the request path. This package does not wire preparation into startup or into
any command.

## Observability

Callers can pass a `MetainfoStats` and read a snapshot containing counts for:

- prepare attempts and eligibility rejections;
- derivations, reuses and conflicts;
- verification failures and errors;
- bytes hashed and pieces hashed;
- the adapter/protocol and the last derivation duration.

The layer emits counts-only tracing logs at debug level, and an info-level
summary when a derivation completes. It does not log file contents, piece
roots or full root lists at info level.

## Related configuration

Metainfo itself has no configuration keys. Volume read-only settings and the
archive layout are described in [CONFIGURATION.md](CONFIGURATION.md). The
manifest remains schema `1`; existing locks without metainfo continue to load
and work unchanged.
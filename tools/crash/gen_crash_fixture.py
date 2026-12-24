#!/usr/bin/env python3
"""Generate a deterministic v1 seed item for the crash/restart harness.

The layout mirrors interop/gen_fixture.py and tools/soak/gen_soak_fixture.py so
Arca derives the same swarm key from the persisted lock. The generated archive is
seeded by a real `arcad` process; the crash driver downloads it or maps its
listener. Harness-only code.
"""
import argparse
import hashlib
import json
import os
import sys

GROUP = "01_modelli"


def bstr(value):
    if isinstance(value, str):
        value = value.encode()
    return str(len(value)).encode() + b":" + value


def bencode_files(files):
    out = b"l"
    for path, data in files:
        out += b"d6:lengthi" + str(len(data)).encode() + b"e4:pathl" + bstr(path) + b"ee"
    return out + b"e"


def content_for(index, size):
    seed = ("arca-crash-%04d\n" % index).encode()
    repeat = (size // len(seed)) + 1
    return (seed * repeat)[:size]


def build(files_count, file_size, piece_size, name):
    files = []
    for index in range(files_count):
        path = "f%04d.bin" % index
        files.append((path, content_for(index, file_size)))
    # Wide-mode sharing requires archived documentation, not only a licence
    # declaration in the archive manifest.
    files.append(
        (
            "README.md",
            b"# Arca crash fixture\n\nSynthetic item for the crash/restart harness. MIT licensed.\n",
        )
    )
    files.sort()
    stream = b"".join(data for _, data in files)
    pieces = [
        hashlib.sha1(stream[i : i + piece_size]).digest()
        for i in range(0, len(stream), piece_size)
    ]
    info = (
        b"d5:files"
        + bencode_files(files)
        + b"4:name"
        + bstr(name)
        + b"12:piece lengthi"
        + str(piece_size).encode()
        + b"e6:pieces"
        + bstr(b"".join(pieces))
        + b"e"
    )
    info_hash = hashlib.sha1(info).hexdigest()
    torrent = b"d4:info" + info + b"e"
    lock = {
        "id": name,
        "repo": "crash/fixture",
        "repo_type": "model",
        "commit": "crash",
        "revision_requested": "main",
        "downloaded_at": "2026-01-01T00:00:00+01:00",
        "target": "%s/%s" % (GROUP, name),
        "total_bytes": len(stream),
        "files": [
            {"path": path, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
            for path, data in files
        ],
        "selection": None,
        "piece_size": piece_size,
        "pieces": [piece.hex() for piece in pieces],
        "piece_protocol": "v1",
    }
    manifest = {
        "schema": 1,
        "id": name,
        "target": lock["target"],
        "info_hash": info_hash,
        "piece_size": piece_size,
        "piece_count": len(pieces),
        "total_bytes": len(stream),
        "files": [{"path": path, "size": len(data)} for path, data in files],
    }
    return files, torrent, lock, manifest


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base")
    parser.add_argument("--files", type=int, default=8)
    parser.add_argument("--file-size", type=int, default=131072)
    parser.add_argument("--piece-size", type=int, default=262144)
    parser.add_argument("--name", default="demo")
    args = parser.parse_args()
    if args.files < 1 or args.file_size < 1 or args.piece_size < 1:
        raise SystemExit("files, file-size and piece-size must be positive")
    base = os.path.abspath(args.base)
    archive = os.path.join(base, "seed", "archive")
    os.makedirs(os.path.join(archive, "00_meta", "locks"), exist_ok=True)
    files, torrent, lock, manifest = build(
        args.files, args.file_size, args.piece_size, args.name
    )
    item_dir = os.path.join(archive, lock["target"])
    os.makedirs(item_dir, exist_ok=True)
    for path, data in files:
        with open(os.path.join(item_dir, path), "wb") as handle:
            handle.write(data)
    with open(
        os.path.join(archive, "00_meta", "locks", args.name + ".json"),
        "w",
        encoding="utf-8",
    ) as handle:
        json.dump(lock, handle, indent=2)
        handle.write("\n")
    with open(os.path.join(base, args.name + ".torrent"), "wb") as handle:
        handle.write(torrent)
    with open(os.path.join(base, "manifest.json"), "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2)
        handle.write("\n")
    # The sharing policy reads the archive manifest, not the harness manifest
    # above, so declare the synthetic item as clearly redistributable.
    with open(os.path.join(archive, "manifest.json"), "w", encoding="utf-8") as handle:
        json.dump(
            {
                "schema": 1,
                "archive": {"name": "Arca crash fixture"},
                "items": [
                    {
                        "id": args.name,
                        "target": lock["target"],
                        "license": "mit",
                        "gated": False,
                        "redistributable": True,
                    }
                ],
            },
            handle,
            indent=2,
        )
        handle.write("\n")
    print(
        json.dumps(
            {
                "id": args.name,
                "info_hash": manifest["info_hash"],
                "pieces": manifest["piece_count"],
                "total_bytes": manifest["total_bytes"],
            }
        )
    )


if __name__ == "__main__":
    sys.exit(main())
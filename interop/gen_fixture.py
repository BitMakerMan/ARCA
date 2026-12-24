#!/usr/bin/env python3
"""Generate a multi-file v1 fixture, a .torrent and Arca lock templates.

The info dictionary is byte-identical to metainfo::info_dict_bytes for the
same file list and piece size, so the Arca swarm key and the qBittorrent v1
info hash are the same value.
"""
import hashlib
import json
import os
import sys

PIECE_SIZE = 262144
NAME = "demo"
TARGET = "01_modelli/demo"


def bstr(value):
    if isinstance(value, str):
        value = value.encode()
    return str(len(value)).encode() + b":" + value


def bencode_files(files):
    out = b"l"
    for path, data in files:
        out += b"d6:lengthi" + str(len(data)).encode() + b"e4:pathl" + bstr(path) + b"ee"
    return out + b"e"


def main(base):
    files = sorted(
        [
            ("a.bin", b"ARCA-INTEROP-A\n" * 9000),
            ("b.txt", b"hello from arca interop\n"),
            # Wide-mode sharing requires archived documentation, not only a
            # licence declaration in the archive manifest.
            (
                "README.md",
                b"# Arca interop fixture\n\nSynthetic item for the interoperability matrix. MIT licensed.\n",
            ),
        ]
    )
    stream = b"".join(data for _, data in files)
    pieces = [
        hashlib.sha1(stream[i : i + PIECE_SIZE]).digest()
        for i in range(0, len(stream), PIECE_SIZE)
    ]
    info = (
        b"d5:files"
        + bencode_files(files)
        + b"4:name"
        + bstr(NAME)
        + b"12:piece lengthi"
        + str(PIECE_SIZE).encode()
        + b"e6:pieces"
        + bstr(b"".join(pieces))
        + b"e"
    )
    info_hash = hashlib.sha1(info).hexdigest()
    torrent = b"d4:info" + info + b"e"

    for directory in [
        f"{base}/seed/archive/{TARGET}",
        f"{base}/seed/archive/00_meta/locks",
        f"{base}/down/archive/{TARGET}",
        f"{base}/down/archive/00_meta/locks",
        f"{base}/qbt-download",
    ]:
        os.makedirs(directory, exist_ok=True)

    for path, data in files:
        open(f"{base}/seed/archive/{TARGET}/{path}", "wb").write(data)

    lock = {
        "id": NAME,
        "repo": "demo/tiny",
        "repo_type": "model",
        "commit": "abc123",
        "revision_requested": "main",
        "downloaded_at": "2026-01-01T00:00:00+01:00",
        "target": TARGET,
        "total_bytes": len(stream),
        "files": [
            {"path": path, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
            for path, data in files
        ],
        "selection": None,
        "piece_size": PIECE_SIZE,
        "pieces": [piece.hex() for piece in pieces],
        "piece_protocol": "v1",
    }
    lock_bytes = json.dumps(lock, indent=2)
    open(f"{base}/down/archive/00_meta/locks/{NAME}.json", "w").write(lock_bytes)
    # The seed side gets the same lock so the runtime derives the same metainfo.
    open(f"{base}/seed/archive/00_meta/locks/{NAME}.json", "w").write(lock_bytes)
    # The sharing policy reads the Arca manifest from the archive root. Declare
    # the synthetic item so the wide-mode NAT scenario exercises the allow path.
    archive_manifest = json.dumps(
        {
            "schema": 1,
            "archive": {"name": "Arca interop fixture"},
            "items": [
                {
                    "id": NAME,
                    "target": TARGET,
                    "license": "mit",
                    "gated": False,
                    "redistributable": True,
                }
            ],
        },
        indent=2,
    )
    open(f"{base}/seed/archive/manifest.json", "w").write(archive_manifest)
    open(f"{base}/demo.torrent", "wb").write(torrent)

    print(info_hash)


if __name__ == "__main__":
    main(sys.argv[1])

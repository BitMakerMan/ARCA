#!/usr/bin/env python3
"""Generate many complete v1 seed items for the bounded soak harness.

The metainfo layout mirrors interop/gen_fixture.py so Arca derives the same
swarm key from the persisted lock. Each item gets unique content, a unique
item id and a unique target under the same archive root.
"""
import argparse
import hashlib
import json
import os
import sys

PIECE_SIZE = 262144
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


def build_item(index):
    name = "soak-%02d" % index
    target = "%s/%s" % (GROUP, name)
    files = sorted(
        [
            ("a.bin", ("ARCA-SOAK-%02d\n" % index).encode() * 9000),
            ("b.txt", ("hello from arca soak %02d\n" % index).encode()),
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
        + bstr(name)
        + b"12:piece lengthi"
        + str(PIECE_SIZE).encode()
        + b"e6:pieces"
        + bstr(b"".join(pieces))
        + b"e"
    )
    info_hash = hashlib.sha1(info).hexdigest()
    torrent = b"d4:info" + info + b"e"
    lock = {
        "id": name,
        "repo": "soak/fixture",
        "repo_type": "model",
        "commit": "soak",
        "revision_requested": "main",
        "downloaded_at": "2026-01-01T00:00:00+01:00",
        "target": target,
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
    return name, target, files, torrent, lock, info_hash, len(stream)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base")
    parser.add_argument("--items", type=int, default=16)
    args = parser.parse_args()
    base = os.path.abspath(args.base)
    archive = os.path.join(base, "archive")
    os.makedirs(os.path.join(archive, "00_meta", "locks"), exist_ok=True)
    manifest = []
    archive_items = []
    for index in range(args.items):
        name, target, files, torrent, lock, info_hash, total = build_item(index)
        item_dir = os.path.join(archive, target)
        os.makedirs(item_dir, exist_ok=True)
        for path, data in files:
            with open(os.path.join(item_dir, path), "wb") as handle:
                handle.write(data)
        with open(os.path.join(archive, "00_meta", "locks", name + ".json"), "w", encoding="utf-8") as handle:
            json.dump(lock, handle, indent=2)
            handle.write("\n")
        with open(os.path.join(base, name + ".torrent"), "wb") as handle:
            handle.write(torrent)
        manifest.append(
            {
                "id": name,
                "target": target,
                "info_hash": info_hash,
                "total_bytes": total,
            }
        )
        archive_items.append(
            {
                "id": name,
                "target": target,
                "license": "mit",
                "gated": False,
                "redistributable": True,
            }
        )
    with open(os.path.join(base, "fixtures.json"), "w", encoding="utf-8") as handle:
        json.dump({"schema": 1, "items": manifest}, handle, indent=2)
        handle.write("\n")
    # The sharing policy reads manifest.json from the archive root; the file
    # above describes harness fixtures and is not an Arca manifest.
    with open(os.path.join(archive, "manifest.json"), "w", encoding="utf-8") as handle:
        json.dump(
            {"schema": 1, "archive": {"name": "Arca soak fixture"}, "items": archive_items},
            handle,
            indent=2,
        )
        handle.write("\n")
    print(json.dumps({"items": len(manifest), "manifest": os.path.join(base, "fixtures.json")}))


if __name__ == "__main__":
    sys.exit(main())
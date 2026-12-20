#!/usr/bin/env bash
# Reproducible qBittorrent interoperability gate (D21/D25).
#
# Covers both gates in both directions:
#   A1 transport: qBittorrent has metadata, downloads an Arca-shared item.
#   A2 metadata:  qBittorrent adds a magnet only, fetches metadata from Arca.
#   B1 transport: Arca has a prior lock, downloads an item seeded by qBittorrent.
#   B2 metadata:  Arca has no lock, fetches metadata from qBittorrent, then downloads.
#
# Requirements: Docker Engine, bash, curl and python3. The test is offline
# apart from the one-time image pull. It uses host networking so qBittorrent
# and Arca can reach each other on loopback.
#
# Usage:
#   interop/run_qbittorrent.sh
#   ARCAD=target/release/arcad BASE=/tmp/my-interop ./interop/run_qbittorrent.sh
#
# Exit codes: 0 = both gates passed, 2 = Docker/image unavailable
# (gate blocked), 1 = a real interoperability failure.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
ARCAD=${ARCAD:-$ROOT/target/debug/arcad}
IMAGE=${QBT_IMAGE:-qbittorrentofficial/qbittorrent-nox:latest}
BASE=${BASE:-$(mktemp -d /tmp/arca-qbittorrent-interop.XXXXXX)}
WEBUI_PORT=${WEBUI_PORT:-18080}
QBT_PORT=${QBT_PORT:-16881}
ARCA_SEED_PORT=${ARCA_SEED_PORT:-16882}
ARCA_DOWN_PORT=${ARCA_DOWN_PORT:-16883}
CONTAINER=arca-qbt-interop
INFOHASH=""
SEED_PID=""
DOWN_PID=""

log() { printf '%s\n' "$*"; }
fail() { log "FAIL: $*"; exit 1; }

cleanup() {
    [ -n "$SEED_PID" ] && kill "$SEED_PID" 2>/dev/null || true
    [ -n "$DOWN_PID" ] && kill "$DOWN_PID" 2>/dev/null || true
    docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
}
trap cleanup EXIT

[ -x "$ARCAD" ] || fail "arcad binary not found at $ARCAD (run cargo build first)"
command -v python3 >/dev/null || fail "python3 is required for the fixture generator"
command -v curl >/dev/null || fail "curl is required for the qBittorrent Web API"
if ! docker info >/dev/null 2>&1; then
    log "BLOCKED: Docker is not available: cannot run the qBittorrent gate"
    exit 2
fi
if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
    log "Pulling $IMAGE ..."
    docker pull "$IMAGE" || { log "BLOCKED: cannot pull $IMAGE"; exit 2; }
fi

docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
mkdir -p "$BASE/qbt-config/qBittorrent/config" "$BASE/qbt-data" "$BASE/seed" "$BASE/down"
cat > "$BASE/qbt-config/qBittorrent/config/qBittorrent.conf" <<EOF
[LegalNotice]
Accepted=true

[BitTorrent]
Session\\DefaultSavePath=/downloads
Session\\Port=$QBT_PORT
Session\\TempPathEnabled=false
Session\\QueueingSystemEnabled=false
Session\\Encryption=1

[WebUI]
Port=$WEBUI_PORT
LocalHostAuth=false
CSRFProtection=false
HostHeaderValidation=false
EOF

docker run -d --name "$CONTAINER" --network host \
    -v "$BASE/qbt-config:/config" \
    -v "$BASE/qbt-data:/downloads" \
    -e QBT_LEGAL_NOTICE=confirm \
    "$IMAGE" >/dev/null

log "Waiting for qBittorrent Web API on 127.0.0.1:$WEBUI_PORT ..."
for _ in $(seq 1 60); do
    if curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/app/version" >/dev/null 2>&1; then
        break
    fi
    sleep 1
done
VERSION=$(curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/app/version") || fail "qBittorrent Web API did not start"
log "qBittorrent version: $VERSION"
log "qBittorrent image: $IMAGE"

INFOHASH=$(python3 "$ROOT/interop/gen_fixture.py" "$BASE")
log "Fixture info hash: $INFOHASH"

write_config() {
    local path=$1 listen=$2 peers=$3
    cat > "$path" <<EOF
[[volumes]]
id = "main"
root = "archive"

[sharing]
enabled = true
mode = "lan"
protocol = "tcp+utp"
encryption = "prefer"
listen = "$listen"
peers = $peers
max_sessions = 2
max_connections = 16
upload_slots = 4

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = false

[sharing.discovery.pex]
enabled = false
EOF
}
write_config "$BASE/seed/arca.toml" "127.0.0.1:$ARCA_SEED_PORT" "[]"
write_config "$BASE/down/arca.toml" "127.0.0.1:$ARCA_DOWN_PORT" "[\"127.0.0.1:$QBT_PORT\"]"

qbt_progress() {
    curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/info?hashes=$INFOHASH" \
        | python3 -c 'import json,sys; t=json.load(sys.stdin); print(t[0]["progress"] if t else "missing")'
}

wait_progress() {
    for _ in $(seq 1 60); do
        p=$(qbt_progress)
        if [ "$p" = "1" ]; then return 0; fi
        sleep 1
    done
    return 1
}

verify_tree() {
    python3 - "$BASE/seed/archive/01_modelli/demo" "$1" <<'PY'
import hashlib, os, sys
src, dst = sys.argv[1], sys.argv[2]
for name in sorted(os.listdir(src)):
    a = open(os.path.join(src, name), "rb").read()
    b = open(os.path.join(dst, name), "rb").read()
    if hashlib.sha256(a).digest() != hashlib.sha256(b).digest():
        raise SystemExit(f"content mismatch: {name}")
print("content verified:", ", ".join(sorted(os.listdir(src))))
PY
}

log ""
log "=== Direction A1 (transport): qBittorrent downloads an Arca-shared item ==="
"$ARCAD" --config "$BASE/seed/arca.toml" share on >/dev/null
"$ARCAD" --config "$BASE/seed/arca.toml" share enable demo --mode seed >/dev/null
"$ARCAD" --config "$BASE/seed/arca.toml" share start --id demo > "$BASE/seed.log" 2>&1 &
SEED_PID=$!
sleep 2

qbt_add_torrent() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/add" \
        -F "torrents=@$BASE/demo.torrent" \
        -F "savepath=$1" \
        -F "paused=false" \
        -F "autoTMM=false" >/dev/null
}

qbt_add_magnet() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/add" \
        -F "urls=magnet:?xt=urn:btih:$INFOHASH" \
        -F "savepath=$1" \
        -F "paused=false" \
        -F "autoTMM=false" >/dev/null
}

qbt_add_peer() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/addPeers" \
        --data-urlencode "hashes=$INFOHASH" \
        --data-urlencode "peers=127.0.0.1:$1" >/dev/null
}

qbt_delete() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/delete" \
        --data-urlencode "hashes=$INFOHASH" --data-urlencode "deleteFiles=true" >/dev/null
}

qbt_add_torrent "/downloads/a"
qbt_add_peer "$ARCA_SEED_PORT"
wait_progress || fail "qBittorrent did not finish downloading from Arca (transport gate)"
verify_tree "$BASE/qbt-data/a/demo" || fail "qBittorrent output does not match the Arca item"
log "PASS A1: qBittorrent downloaded with prior metadata from Arca (progress=1, content verified)"

log ""
log "=== Direction A2 (metadata): qBittorrent obtains metadata from Arca via ut_metadata ==="
qbt_delete
rm -rf "$BASE/qbt-data/a"
qbt_add_magnet "/downloads/a"
qbt_add_peer "$ARCA_SEED_PORT"
wait_progress || fail "qBittorrent did not obtain metadata and download from Arca (metadata gate)"
verify_tree "$BASE/qbt-data/a/demo" || fail "qBittorrent metadata-gate output does not match the Arca item"
log "PASS A2: qBittorrent fetched metadata from Arca and downloaded (progress=1, content verified)"

"$ARCAD" --config "$BASE/seed/arca.toml" share stop >/dev/null || true
wait "$SEED_PID" 2>/dev/null || true
SEED_PID=""
qbt_delete
rm -rf "$BASE/qbt-data/a"

log ""
log "=== Direction B1 (transport): Arca downloads an item seeded by qBittorrent ==="
mkdir -p "$BASE/qbt-data/b/demo"
cp "$BASE/seed/archive/01_modelli/demo/"* "$BASE/qbt-data/b/demo/"
qbt_add_torrent "/downloads/b"
wait_progress || fail "qBittorrent did not finish checking the seed data"

rm -f "$BASE/down/archive/01_modelli/demo/"* 2>/dev/null || true
"$ARCAD" --config "$BASE/down/arca.toml" share on >/dev/null
"$ARCAD" --config "$BASE/down/arca.toml" share enable demo --mode download >/dev/null
"$ARCAD" --config "$BASE/down/arca.toml" share start --id demo > "$BASE/down.log" 2>&1 &
DOWN_PID=$!
for _ in $(seq 1 60); do
    if ! kill -0 "$DOWN_PID" 2>/dev/null; then break; fi
    sleep 1
done
if kill -0 "$DOWN_PID" 2>/dev/null; then
    kill "$DOWN_PID" 2>/dev/null || true
    fail "Arca did not finish downloading from qBittorrent (transport gate)"
fi
wait "$DOWN_PID" 2>/dev/null || true
DOWN_PID=""

[ -f "$BASE/down/archive/00_meta/locks/demo.json" ] || fail "Arca did not write the completion lock"
[ ! -f "$BASE/down/archive/01_modelli/demo/.incomplete" ] || fail "partial marker was left behind"
verify_tree "$BASE/down/archive/01_modelli/demo" || fail "Arca output does not match the seeded item"
python3 - "$BASE/down/archive/00_meta/locks/demo.json" <<'PY'
import json, sys
lock = json.load(open(sys.argv[1]))
if lock.get("piece_protocol") != "v1" or not lock.get("pieces") or not lock.get("piece_size"):
    raise SystemExit("lock is missing v1 metainfo")
print("lock verified: piece_size=%s pieces=%d protocol=%s" % (
    lock["piece_size"], len(lock["pieces"]), lock["piece_protocol"]))
PY
log "PASS B1: Arca downloaded with a prior lock from qBittorrent (lock last, content verified)"

log ""
log "=== Direction B2 (metadata): Arca fetches metadata from qBittorrent via ut_metadata ==="
rm -f "$BASE/down/archive/00_meta/locks/demo.json"
rm -rf "$BASE/down/archive/01_modelli/demo"
rm -rf "$BASE/down/state"
[ "$(qbt_progress)" = "1" ] || fail "qBittorrent is not seeding for the metadata gate"
if timeout 120 "$ARCAD" --config "$BASE/down/arca.toml" \
    share download "$INFOHASH" --id demo --target 01_modelli/demo \
    > "$BASE/down-metadata.log" 2>&1; then
    :
else
    cat "$BASE/down-metadata.log"
    fail "Arca did not fetch metadata and download from qBittorrent (metadata gate)"
fi

[ -f "$BASE/down/archive/00_meta/locks/demo.json" ] || fail "Arca did not write the completion lock (metadata gate)"
[ ! -f "$BASE/down/archive/01_modelli/demo/.incomplete" ] || fail "partial marker was left behind (metadata gate)"
verify_tree "$BASE/down/archive/01_modelli/demo" || fail "Arca metadata-gate output does not match the seeded item"
python3 - "$BASE/down/archive/00_meta/locks/demo.json" <<'PY'
import json, sys
lock = json.load(open(sys.argv[1]))
if lock.get("piece_protocol") != "v1" or not lock.get("pieces") or not lock.get("piece_size"):
    raise SystemExit("lock is missing v1 metainfo")
for entry in lock.get("files", []):
    if len(entry.get("sha256", "")) != 64:
        raise SystemExit("lock is missing a per-file SHA-256: %s" % entry.get("path"))
print("lock verified: piece_size=%s pieces=%d protocol=%s files=%d" % (
    lock["piece_size"], len(lock["pieces"]), lock["piece_protocol"], len(lock.get("files", []))))
PY
log "PASS B2: Arca fetched metadata from qBittorrent, downloaded and wrote the lock last (content verified)"

log ""
log "PASS: qBittorrent transport and metadata gates (both directions)"
log "Evidence directory: $BASE"
log "Arca seed log: $BASE/seed.log"
log "Arca download log: $BASE/down.log"
log "Arca metadata download log: $BASE/down-metadata.log"

#!/usr/bin/env bash
# Reachability acceptance gate (D22): Docker NAT + qBittorrent + fixture gateway.
#
# Proves that a real Arca listener inside a Docker bridge network is reachable
# from a separate qBittorrent container through a NAT-PMP mapping, that the
# transfer completes over that mapped endpoint, and that cleanup removes the
# mapping so the external port stops accepting connections.
#
# The gateway is a deterministic fixture (interop/natpmp_gateway.py) running on
# the Docker bridge gateway address. It answers NAT-PMP and forwards mapped TCP
# ports to the Arca container. It is a test fixture, not a router.
#
# Requirements: Docker Engine, bash, curl and python3. The qBittorrent image is
# used for the client and a glibc base image runs the arcad binary. Images are
# used only if present locally or can be pulled with a bounded timeout.
#
# Usage:
#   interop/run_nat_traversal.sh
#   ARCAD=target/release/arcad ./interop/run_nat_traversal.sh
#
# Exit codes: 0 = gate passed, 2 = Docker/image unavailable (blocked),
# 1 = a real interoperability failure.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
ARCAD=${ARCAD:-$ROOT/target/debug/arcad}
QBT_IMAGE=${QBT_IMAGE:-qbittorrentofficial/qbittorrent-nox:latest}
ARCA_IMAGE=${ARCA_IMAGE:-paketobuildpacks/ubuntu-noble-run-tiny:0.0.174}
BASE=${BASE:-$(mktemp -d /tmp/arca-nat-interop.XXXXXX)}
WEBUI_PORT=${WEBUI_PORT:-18090}
QBT_PORT=${QBT_PORT:-16891}
ARCA_SEED_PORT=${ARCA_SEED_PORT:-16892}
NETWORK=${NETWORK:-arca-nat-interop-$$}
ARCA_CONTAINER=arca-nat-arca-$$
QBT_CONTAINER=arca-nat-qbt-$$
GATEWAY_PID=""
GATEWAY_IP=""

log() { printf '%s\n' "$*"; }
fail() { log "FAIL: $*"; exit 1; }

cleanup() {
    [ -n "$GATEWAY_PID" ] && kill "$GATEWAY_PID" 2>/dev/null || true
    docker rm -f "$ARCA_CONTAINER" "$QBT_CONTAINER" >/dev/null 2>&1 || true
    docker network rm "$NETWORK" >/dev/null 2>&1 || true
}
trap cleanup EXIT

[ -x "$ARCAD" ] || fail "arcad binary not found at $ARCAD (run cargo build first)"
command -v python3 >/dev/null || fail "python3 is required for the fixture gateway"
command -v curl >/dev/null || fail "curl is required for the qBittorrent Web API"
if ! docker info >/dev/null 2>&1; then
    log "BLOCKED: Docker is not available: cannot run the reachability gate"
    exit 2
fi

for image in "$QBT_IMAGE" "$ARCA_IMAGE"; do
    if ! docker image inspect "$image" >/dev/null 2>&1; then
        log "Pulling $image ..."
        if ! timeout 180 docker pull "$image"; then
            log "BLOCKED: cannot pull $image within the time limit"
            exit 2
        fi
    fi
done

state_value() {
    python3 - "$BASE/gateway-state.json" "$1" <<'PY'
import json
import sys
try:
    state = json.load(open(sys.argv[1], encoding="utf-8"))
except (OSError, ValueError):
    raise SystemExit(1)
value = state
for key in sys.argv[2].split("."):
    if isinstance(value, dict):
        value = value.get(key)
    else:
        value = None
        break
if isinstance(value, bool):
    raise SystemExit(0 if value else 1)
if isinstance(value, (int, float)):
    raise SystemExit(0 if value > 0 else 1)
raise SystemExit(0 if value else 1)
PY
}

wait_for_state() {
    local expression=$1
    local message=$2
    for _ in $(seq 1 150); do
        if state_value "$expression"; then
            return 0
        fi
        sleep 0.2
    done
    return 1
}

log "Base directory: $BASE"
docker network create "$NETWORK" >/dev/null
GATEWAY_IP=$(docker network inspect "$NETWORK" \
    --format '{{(index .IPAM.Config 0).Gateway}}')
SUBNET=$(docker network inspect "$NETWORK" \
    --format '{{(index .IPAM.Config 0).Subnet}}')
[ -n "$GATEWAY_IP" ] || fail "cannot determine the Docker network gateway"
log "Docker network: $NETWORK ($SUBNET), gateway $GATEWAY_IP"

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
Session\\DHTEnabled=false
Session\\LSDEnabled=false

[WebUI]
Port=18080
LocalHostAuth=false
CSRFProtection=false
HostHeaderValidation=false
AuthSubnetWhitelist=$SUBNET
AuthSubnetWhitelistEnabled=true
EOF

INFOHASH=$(python3 "$ROOT/interop/gen_fixture.py" "$BASE")
log "Fixture info hash: $INFOHASH"

cat > "$BASE/seed/arca.toml" <<EOF
[[volumes]]
id = "main"
root = "archive"

[sharing]
enabled = true
mode = "wide"
protocol = "tcp"
encryption = "prefer"
listen = "0.0.0.0:$ARCA_SEED_PORT"
peers = []
max_sessions = 2
max_connections = 16
upload_slots = 4

[sharing.discovery.dns_seed]
enabled = false

[sharing.discovery.dht]
enabled = false

[sharing.discovery.pex]
enabled = false

[sharing.reachability]
enabled = true
protocols = ["natpmp"]
ipv6 = "disable"
lease_secs = 3600
renew_secs = 1800
refresh_secs = 600

[trust]
mode = "strict"
EOF

ARCA_CONFIG="$BASE/seed/arca.toml"
"$ARCAD" trust key generate \
    --output "$BASE/seed/publisher.pkey" \
    --public-output "$BASE/seed/publisher.spki" \
    --force >/dev/null
"$ARCAD" --config "$ARCA_CONFIG" trust key add \
    --public-key "$BASE/seed/publisher.spki" \
    --scopes seeding,runner,import \
    --keys-file "$BASE/seed/trust-keys.toml" >/dev/null
"$ARCAD" --config "$ARCA_CONFIG" trust sign demo \
    --key "$BASE/seed/publisher.pkey" >/dev/null

python3 "$ROOT/interop/natpmp_gateway.py" \
    --bind "$GATEWAY_IP" \
    --external-ip "$GATEWAY_IP" \
    --state "$BASE/gateway-state.json" \
    > "$BASE/gateway.log" 2>&1 &
GATEWAY_PID=$!
for _ in $(seq 1 50); do
    [ -f "$BASE/gateway-state.json" ] && break
    kill -0 "$GATEWAY_PID" 2>/dev/null || { cat "$BASE/gateway.log"; fail "fixture gateway exited"; }
    sleep 0.1
done
[ -f "$BASE/gateway-state.json" ] || { cat "$BASE/gateway.log"; fail "fixture gateway did not start"; }
log "Fixture gateway listening on $GATEWAY_IP:5351"

docker run -d --name "$QBT_CONTAINER" --network "$NETWORK" \
    -p "127.0.0.1:$WEBUI_PORT:18080" \
    -v "$BASE/qbt-config:/config" \
    -v "$BASE/qbt-data:/downloads" \
    -e QBT_LEGAL_NOTICE=confirm \
    "$QBT_IMAGE" >/dev/null

log "Waiting for qBittorrent Web API on 127.0.0.1:$WEBUI_PORT ..."
for _ in $(seq 1 90); do
    if curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/app/version" >/dev/null 2>&1; then
        break
    fi
    sleep 1
done
VERSION=$(curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/app/version") \
    || fail "qBittorrent Web API did not start"
log "qBittorrent version: $VERSION"
log "qBittorrent image: $QBT_IMAGE"
log "Arca image: $ARCA_IMAGE"

docker run --rm --network none \
    -u "$(id -u):$(id -g)" \
    -v "$ARCAD:/usr/local/bin/arcad:ro" \
    -v "$BASE:$BASE" \
    -w "$BASE" \
    --entrypoint /usr/local/bin/arcad "$ARCA_IMAGE" \
    --config "$ARCA_CONFIG" share on >/dev/null
docker run --rm --network none \
    -u "$(id -u):$(id -g)" \
    -v "$ARCAD:/usr/local/bin/arcad:ro" \
    -v "$BASE:$BASE" \
    -w "$BASE" \
    --entrypoint /usr/local/bin/arcad "$ARCA_IMAGE" \
    --config "$ARCA_CONFIG" share enable demo --mode seed >/dev/null
docker run -d --name "$ARCA_CONTAINER" --network "$NETWORK" \
    -u "$(id -u):$(id -g)" \
    -v "$ARCAD:/usr/local/bin/arcad:ro" \
    -v "$BASE:$BASE" \
    -w "$BASE" \
    --entrypoint /usr/local/bin/arcad "$ARCA_IMAGE" \
    --config "$ARCA_CONFIG" share start --id demo >/dev/null

log "Waiting for the NAT-PMP mapping on external port $ARCA_SEED_PORT ..."
wait_for_state "mappings.$ARCA_SEED_PORT" "mapping was not created" \
    || { docker logs "$ARCA_CONTAINER" >&2 2>&1 || true; cat "$BASE/gateway.log" >&2 || true; fail "mapping was not created"; }
log "PASS mapped: fixture reports an active mapping for port $ARCA_SEED_PORT"

qbt_add_torrent() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/add" \
        -F "torrents=@$BASE/demo.torrent" \
        -F "savepath=$1" \
        -F "paused=false" \
        -F "autoTMM=false" >/dev/null
}

qbt_add_peer() {
    curl -fsS -X POST "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/addPeers" \
        --data-urlencode "hashes=$INFOHASH" \
        --data-urlencode "peers=$1" >/dev/null
}

qbt_progress() {
    curl -fsS "http://127.0.0.1:$WEBUI_PORT/api/v2/torrents/info?hashes=$INFOHASH" \
        | python3 -c 'import json,sys; t=json.load(sys.stdin); print(t[0]["progress"] if t else "missing")'
}

verify_tree() {
    python3 - "$BASE/seed/archive/01_modelli/demo" "$1" <<'PY'
import hashlib
import os
import sys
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
log "=== Reachability: qBittorrent downloads through the mapped external endpoint ==="
qbt_add_torrent "/downloads/a"
qbt_add_peer "$GATEWAY_IP:$ARCA_SEED_PORT"

downloaded=0
for _ in $(seq 1 90); do
    if [ "$(qbt_progress)" = "1" ]; then
        downloaded=1
        break
    fi
    sleep 1
done
[ "$downloaded" = 1 ] || { docker logs "$ARCA_CONTAINER" >&2 2>&1 || true; cat "$BASE/gateway.log" >&2 || true; fail "qBittorrent did not finish downloading through the mapped endpoint"; }
verify_tree "$BASE/qbt-data/a/demo" || fail "qBittorrent output does not match the Arca item"
wait_for_state "forwarded_connections" "the fixture did not forward any connection" \
    || fail "the mapped endpoint was not used"
log "PASS transfer: qBittorrent downloaded via $GATEWAY_IP:$ARCA_SEED_PORT (progress=1, content verified)"

log ""
log "=== Cleanup: explicit cleanup removes the mapping and closes the external port ==="
docker exec "$ARCA_CONTAINER" /usr/local/bin/arcad --config "$ARCA_CONFIG" \
    share cleanup --id demo >/dev/null
wait_for_state "deletes" "the fixture did not receive a mapping delete" \
    || { docker logs "$ARCA_CONTAINER" >&2 2>&1 || true; cat "$BASE/gateway.log" >&2 || true; fail "mapping delete was not observed"; }
for _ in $(seq 1 50); do
    if ! state_value "mappings.$ARCA_SEED_PORT"; then
        break
    fi
    sleep 0.1
done
if state_value "mappings.$ARCA_SEED_PORT"; then
    fail "mapping still present after cleanup"
fi
python3 - "$GATEWAY_IP" "$ARCA_SEED_PORT" <<'PY' || fail "mapped port still accepts connections after cleanup"
import socket
import sys
probe = socket.socket()
probe.settimeout(2)
try:
    probe.connect((sys.argv[1], int(sys.argv[2])))
except OSError:
    raise SystemExit(0)
raise SystemExit(1)
PY
log "PASS cleanup: mapping removed and $GATEWAY_IP:$ARCA_SEED_PORT refuses new connections"

docker exec "$ARCA_CONTAINER" /usr/local/bin/arcad --config "$ARCA_CONFIG" \
    share stop >/dev/null || true
stopped=0
for _ in $(seq 1 200); do
    if [ "$(docker inspect -f '{{.State.Running}}' "$ARCA_CONTAINER" 2>/dev/null)" = "false" ]; then
        stopped=1
        break
    fi
    sleep 0.1
done
[ "$stopped" = 1 ] || fail "the Arca foreground session did not stop"
docker logs "$ARCA_CONTAINER" > "$BASE/seed.log" 2>&1 || true

log ""
log "PASS: Docker NAT + qBittorrent + fixture gateway reachability gate"
log "Evidence directory: $BASE"
log "Arca seed log: $BASE/seed.log"
log "Fixture gateway log: $BASE/gateway.log"
log "Fixture gateway state: $BASE/gateway-state.json"
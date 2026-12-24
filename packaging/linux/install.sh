#!/usr/bin/env bash
# Install or upgrade Arca on Linux (x86_64 or aarch64).
#
# This script is intentionally explicit: it never uses curl | bash, never
# deletes archive files, and preserves an existing configuration. Read it
# before running it with sudo.
#
# Quick start from a source checkout:
#   ./build.sh
#   sudo ARCA_BINARY=target/release/arcad ./packaging/linux/install.sh
#
# Install a published release (after the release assets exist):
#   sudo ARCA_VERSION=vX.Y.Z ./packaging/linux/install.sh
#
# See docs/INSTALL-LINUX.md for the full guide.
set -Eeuo pipefail
umask 077

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
if [[ -n "${ARCA_UNIT_TEMPLATE:-}" ]]; then
    UNIT_TEMPLATE="$ARCA_UNIT_TEMPLATE"
elif [[ -f "$SCRIPT_DIR/systemd/arcad.service.in" ]]; then
    # Layout of the published installer bundle.
    UNIT_TEMPLATE="$SCRIPT_DIR/systemd/arcad.service.in"
else
    # Layout of a source checkout: packaging/linux/../systemd/.
    UNIT_TEMPLATE="$SCRIPT_DIR/../systemd/arcad.service.in"
fi

ARCA_USER="${ARCA_USER:-arca}"
ARCA_GROUP="${ARCA_GROUP:-$ARCA_USER}"
ARCA_BIN="${ARCA_BIN:-/usr/local/bin/arcad}"
ARCA_CONFIG="${ARCA_CONFIG:-/etc/arca/arca.toml}"
ARCA_ENV_FILE="${ARCA_ENV_FILE:-/etc/arca/arca.env}"
ARCA_DATA_DIR="${ARCA_DATA_DIR:-/mnt/arca/archivio}"
ARCA_STATE_DIR="${ARCA_STATE_DIR:-/var/lib/arca}"
ARCA_MOUNT_POINT="${ARCA_MOUNT_POINT:-}"
ARCA_NAME="${ARCA_NAME:-$(hostname -s 2>/dev/null || printf 'Arca')}"
ARCA_BIND="${ARCA_BIND:-127.0.0.1:8080}"
ARCA_RUNNER_TOKEN="${ARCA_RUNNER_TOKEN:-}"
ARCA_ADMIN_TOKEN="${ARCA_ADMIN_TOKEN:-}"
ARCA_HF_TOKEN="${ARCA_HF_TOKEN:-}"
ARCA_DOWNLOAD_JOBS="${ARCA_DOWNLOAD_JOBS:-4}"
ARCA_RESERVE_GB="${ARCA_RESERVE_GB:-50}"
ARCA_SERVICE="${ARCA_SERVICE:-arcad}"
ARCA_SERVICE="${ARCA_SERVICE%.service}"
ARCA_SOURCE="${ARCA_BINARY:-}"
ARCA_SHA256="${ARCA_SHA256:-}"
ARCA_VERSION="${ARCA_VERSION:-}"
ARCA_REPO="${ARCA_REPO:-arca-localhub/ARCA}"
ARCA_NO_SYSTEMD="${ARCA_NO_SYSTEMD:-0}"
ARCA_START="${ARCA_START:-1}"
ARCA_HEALTH_SECS="${ARCA_HEALTH_SECS:-30}"
ARCA_DRY_RUN="${ARCA_DRY_RUN:-0}"
# Test-only escape hatch: install even when the archive mount point is not
# mounted. Production installs must fail closed instead of writing to the root
# filesystem, because the mount would later hide those files.
ARCA_ALLOW_UNMOUNTED="${ARCA_ALLOW_UNMOUNTED:-0}"

TMPDIR=""
cleanup() {
    if [[ -n "$TMPDIR" ]]; then
        rm -rf -- "$TMPDIR"
    fi
}
trap cleanup EXIT

log()  { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die()  { printf 'error: %s\n' "$*" >&2; exit 1; }

is_true() {
    case "${1,,}" in
        1|true|yes|on) return 0 ;;
        *) return 1 ;;
    esac
}

DRY_RUN=0
is_true "$ARCA_DRY_RUN" && DRY_RUN=1
NO_SYSTEMD=0
is_true "$ARCA_NO_SYSTEMD" && NO_SYSTEMD=1

if (( ! DRY_RUN )) && (( EUID != 0 )); then
    die "run this installer as root: sudo ARCA_BINARY=... $0"
fi

need() {
    command -v "$1" >/dev/null 2>&1 || die "required command not found: $1"
}

validate_path() {
    local name="$1" value="$2"
    [[ -n "$value" ]] || die "$name must not be empty"
    [[ "$value" == /* ]] || die "$name must be an absolute path: $value"
    [[ "$value" != "/" ]] || die "$name must not be /"
    if [[ "$value" == *[[:space:]]* || "$value" == *[[:cntrl:]]* ]]; then
        die "$name must not contain whitespace or control characters: $value"
    fi
    if [[ "$value" == *"%"* || "$value" == *'"'* || "$value" == *"'"* \
        || "$value" == *"\\"* || "$value" == *"*"* || "$value" == *"?"* ]]; then
        die "$name contains a character that is unsafe in a systemd unit: $value"
    fi
}

validate_token() {
    local name="$1" value="$2"
    if [[ "$value" == *[[:cntrl:]]* ]]; then
        die "$name must not contain control characters"
    fi
}

# Refuse top-level system directories. The installer creates directories and
# changes ownership recursively for the state directory; a typo must not hand
# /etc or /usr to the service account.
reject_system_path() {
    local name="$1" value="$2"
    case "$value" in
        /bin|/boot|/dev|/etc|/home|/lib|/lib32|/lib64|/media|/mnt|/opt|/proc|/root|/run|/sbin|/srv|/sys|/tmp|/usr|/usr/lib|/usr/local|/usr/share|/var|/var/cache|/var/lib|/var/log|/var/spool|/var/tmp)
            die "$name must not be a top-level system directory: $value"
            ;;
    esac
}

trim_trailing_slash() {
    local value="$1"
    while [[ "$value" == */ && "$value" != "/" ]]; do
        value="${value%/}"
    done
    printf '%s' "$value"
}

path_within() {
    local child="$1" parent="$2"
    [[ "$child" == "$parent" || "$child" == "$parent"/* ]]
}

ARCA_BIN="$(trim_trailing_slash "$ARCA_BIN")"
ARCA_CONFIG="$(trim_trailing_slash "$ARCA_CONFIG")"
ARCA_ENV_FILE="$(trim_trailing_slash "$ARCA_ENV_FILE")"
ARCA_DATA_DIR="$(trim_trailing_slash "$ARCA_DATA_DIR")"
ARCA_STATE_DIR="$(trim_trailing_slash "$ARCA_STATE_DIR")"
ARCA_MOUNT_POINT="$(trim_trailing_slash "$ARCA_MOUNT_POINT")"

validate_path "ARCA_BIN" "$ARCA_BIN"
validate_path "ARCA_CONFIG" "$ARCA_CONFIG"
validate_path "ARCA_ENV_FILE" "$ARCA_ENV_FILE"
validate_path "ARCA_DATA_DIR" "$ARCA_DATA_DIR"
validate_path "ARCA_STATE_DIR" "$ARCA_STATE_DIR"
reject_system_path "ARCA_BIN" "$ARCA_BIN"
reject_system_path "ARCA_CONFIG" "$ARCA_CONFIG"
reject_system_path "ARCA_ENV_FILE" "$ARCA_ENV_FILE"
reject_system_path "ARCA_DATA_DIR" "$ARCA_DATA_DIR"
reject_system_path "ARCA_STATE_DIR" "$ARCA_STATE_DIR"
! path_within "$ARCA_STATE_DIR" "$ARCA_DATA_DIR" \
    || die "ARCA_STATE_DIR must not be inside the archive directory"
! path_within "$ARCA_DATA_DIR" "$ARCA_STATE_DIR" \
    || die "ARCA_DATA_DIR must not be inside ARCA_STATE_DIR"
! path_within "$ARCA_CONFIG" "$ARCA_DATA_DIR" \
    || die "ARCA_CONFIG must not be inside the archive directory"
! path_within "$ARCA_ENV_FILE" "$ARCA_DATA_DIR" \
    || die "ARCA_ENV_FILE must not be inside the archive directory"
[[ "$(dirname -- "$ARCA_CONFIG")" != "/" ]] || die "ARCA_CONFIG must be inside a directory"
[[ "$(dirname -- "$ARCA_ENV_FILE")" != "/" ]] || die "ARCA_ENV_FILE must be inside a directory"
[[ "$(dirname -- "$ARCA_BIN")" != "/" ]] || die "ARCA_BIN must be inside a directory"

[[ "$ARCA_USER" =~ ^[a-z_][a-z0-9_-]*$ ]] || die "invalid ARCA_USER: $ARCA_USER"
[[ "$ARCA_GROUP" =~ ^[a-z_][a-z0-9_-]*$ ]] || die "invalid ARCA_GROUP: $ARCA_GROUP"
[[ "$ARCA_SERVICE" =~ ^[A-Za-z0-9_.@-]+$ ]] || die "invalid ARCA_SERVICE: $ARCA_SERVICE"
[[ "$ARCA_REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "invalid ARCA_REPO: $ARCA_REPO"

if [[ "$ARCA_BIND" =~ ^(\[[0-9A-Fa-f:]+\]|[A-Za-z0-9.-]+):([0-9]{1,5})$ ]]; then
    BIND_HOST="${BASH_REMATCH[1]}"
    BIND_PORT="${BASH_REMATCH[2]}"
else
    die "ARCA_BIND must be an IP or host name with a port, for example 127.0.0.1:8080"
fi
if (( BIND_PORT < 1 || BIND_PORT > 65535 )); then
    die "ARCA_BIND port must be between 1 and 65535"
fi
if (( BIND_PORT < 1024 )); then
    die "ARCA_BIND port $BIND_PORT requires root; use 8080 or put Arca behind a reverse proxy"
fi

case "$BIND_HOST" in
    127.*|localhost|"[::1]"|::1) LOOPBACK=1 ;;
    *) LOOPBACK=0 ;;
esac

[[ "$ARCA_DOWNLOAD_JOBS" =~ ^[0-9]+$ ]] || die "ARCA_DOWNLOAD_JOBS must be an integer"
(( ARCA_DOWNLOAD_JOBS >= 1 && ARCA_DOWNLOAD_JOBS <= 32 )) \
    || die "ARCA_DOWNLOAD_JOBS must be between 1 and 32"
[[ "$ARCA_RESERVE_GB" =~ ^[0-9]+([.][0-9]+)?$ ]] \
    || die "ARCA_RESERVE_GB must be a non-negative number"
[[ "$ARCA_HEALTH_SECS" =~ ^[0-9]+$ ]] || die "ARCA_HEALTH_SECS must be an integer"
(( ARCA_HEALTH_SECS >= 1 && ARCA_HEALTH_SECS <= 600 )) \
    || die "ARCA_HEALTH_SECS must be between 1 and 600"
[[ -n "$ARCA_NAME" ]] || ARCA_NAME="Arca"
if [[ "$ARCA_NAME" == *[[:cntrl:]]* ]]; then
    die "ARCA_NAME must not contain control characters"
fi

validate_token "ARCA_RUNNER_TOKEN" "$ARCA_RUNNER_TOKEN"
validate_token "ARCA_ADMIN_TOKEN" "$ARCA_ADMIN_TOKEN"
validate_token "ARCA_HF_TOKEN" "$ARCA_HF_TOKEN"

gen_token() {
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex 32
    elif [[ -r /dev/urandom ]]; then
        od -An -N32 -tx1 /dev/urandom | tr -d ' \n'
    else
        die "cannot generate a token: install openssl or provide ARCA_RUNNER_TOKEN/ARCA_ADMIN_TOKEN"
    fi
}

GENERATED_RUNNER=0
GENERATED_ADMIN=0
if (( LOOPBACK == 0 )); then
    if [[ -z "$ARCA_RUNNER_TOKEN" ]]; then
        ARCA_RUNNER_TOKEN="$(gen_token)"
        GENERATED_RUNNER=1
    fi
    if [[ -z "$ARCA_ADMIN_TOKEN" ]]; then
        ARCA_ADMIN_TOKEN="$(gen_token)"
        GENERATED_ADMIN=1
    fi
    if [[ "${#ARCA_RUNNER_TOKEN}" -lt 32 ]]; then
        warn "ARCA_RUNNER_TOKEN is short; use a long random value"
    fi
    if [[ "${#ARCA_ADMIN_TOKEN}" -lt 32 ]]; then
        warn "ARCA_ADMIN_TOKEN is short; use a long random value"
    fi
    if [[ "$ARCA_RUNNER_TOKEN" == "$ARCA_ADMIN_TOKEN" ]]; then
        warn "runner and admin tokens are identical; use two independent tokens"
    fi
fi

toml_escape() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    printf '%s' "$value"
}

sed_escape() {
    printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'
}

detect_target() {
    case "$(uname -s):$(uname -m)" in
        Linux:x86_64|Linux:amd64) printf 'x86_64-unknown-linux-gnu' ;;
        Linux:aarch64|Linux:arm64) printf 'aarch64-unknown-linux-gnu' ;;
        Linux:armv7l|Linux:armv6l)
            die "32-bit ARM is not supported by the published build; use 64-bit Raspberry Pi OS (aarch64) or build from source"
            ;;
        *) die "unsupported platform: $(uname -s) $(uname -m)" ;;
    esac
}

# Decide which mount point must be present before Arca is allowed to touch the
# archive. The default /mnt/arca/archivio is guarded by /mnt/arca. A path under
# /mnt or /media is always guarded by its first component, even when the
# directory currently exists on the root filesystem: that is exactly the case
# where writing would later be hidden by the mounted disk.
resolve_mount_point() {
    if [[ -n "$ARCA_MOUNT_POINT" ]]; then
        if [[ "$ARCA_MOUNT_POINT" == "/" ]]; then
            ARCA_MOUNT_POINT=""
            return
        fi
        validate_path "ARCA_MOUNT_POINT" "$ARCA_MOUNT_POINT"
        return
    fi

    local detected=""
    if command -v findmnt >/dev/null 2>&1; then
        detected="$(findmnt -n -o TARGET -T "$ARCA_DATA_DIR" 2>/dev/null | head -n1 || true)"
    fi
    if [[ -n "$detected" && "$detected" != "/" ]]; then
        ARCA_MOUNT_POINT="$detected"
        return
    fi

    local prefix rest first
    case "$ARCA_DATA_DIR" in
        /mnt/*)
            prefix="/mnt"
            rest="${ARCA_DATA_DIR#/mnt/}"
            ;;
        /media/*)
            prefix="/media"
            rest="${ARCA_DATA_DIR#/media/}"
            ;;
        *)
            ARCA_MOUNT_POINT=""
            return
            ;;
    esac

    first="${rest%%/*}"
    if [[ -z "$rest" || -z "$first" ]]; then
        ARCA_MOUNT_POINT="$prefix"
    else
        ARCA_MOUNT_POINT="$prefix/$first"
    fi
}

# A guard is active only when the selected mount point is currently mounted.
# In a dry run we still render the guard so the operator can review the unit.
GUARD_ACTIVE=0
decide_mount_guard() {
    [[ -n "$ARCA_MOUNT_POINT" ]] || return 0

    path_within "$ARCA_DATA_DIR" "$ARCA_MOUNT_POINT" \
        || die "ARCA_DATA_DIR must be inside ARCA_MOUNT_POINT ($ARCA_MOUNT_POINT)"

    if mountpoint -q "$ARCA_MOUNT_POINT"; then
        GUARD_ACTIVE=1
        return 0
    fi

    if (( DRY_RUN )); then
        GUARD_ACTIVE=1
        warn "$ARCA_MOUNT_POINT is not a mount point right now; a real install would refuse to continue"
        return 0
    fi

    if is_true "$ARCA_ALLOW_UNMOUNTED"; then
        warn "$ARCA_MOUNT_POINT is not a mount point; continuing because ARCA_ALLOW_UNMOUNTED=1"
        warn "this is for testing only: the service unit will not guard the archive mount"
        return 0
    fi

    die "$ARCA_MOUNT_POINT is not a mount point. Mount the archive disk first (sudo mount -a), check it with lsblk and findmnt, then rerun. For a test-only install set ARCA_ALLOW_UNMOUNTED=1."
}

render_config() {
    cat <<EOF
# Arca configuration generated by packaging/linux/install.sh.
# Keep this file private: it can contain runner, admin and Hugging Face tokens.
# Restart the service after editing it.

[server]
bind = "$(toml_escape "$ARCA_BIND")"
token = "$(toml_escape "$ARCA_RUNNER_TOKEN")"
refresh_secs = 30
cache = "$(toml_escape "$ARCA_STATE_DIR/arca-index.json")"

[admin]
token = "$(toml_escape "$ARCA_ADMIN_TOKEN")"
state_dir = "$(toml_escape "$ARCA_STATE_DIR")"

[engine]
hf_endpoint = "https://huggingface.co"
hf_token = "$(toml_escape "$ARCA_HF_TOKEN")"
hf_token_env = "HF_TOKEN"
download_jobs = ${ARCA_DOWNLOAD_JOBS}
reserve_gb = ${ARCA_RESERVE_GB}

[[volumes]]
id = "archivio"
root = "$(toml_escape "$ARCA_DATA_DIR")"
read_only = false

# Sharing is opt-in and disabled by default. Uncomment and review this block
# only when you intend to seed verified items on your LAN.
#
# [sharing]
# enabled = true
# mode = "lan"
# protocol = "tcp+utp"
# encryption = "prefer"
# listen = "0.0.0.0:6881"
#
# [sharing.discovery.dns_seed]
# enabled = false
#
# [sharing.discovery.dht]
# enabled = false
#
# [sharing.discovery.pex]
# enabled = false
EOF
}

render_unit() {
    local sed_args=(
        -e "s|@ARCA_USER@|$(sed_escape "$ARCA_USER")|g"
        -e "s|@ARCA_GROUP@|$(sed_escape "$ARCA_GROUP")|g"
        -e "s|@ARCA_BIN@|$(sed_escape "$ARCA_BIN")|g"
        -e "s|@ARCA_CONFIG@|$(sed_escape "$ARCA_CONFIG")|g"
        -e "s|@ARCA_ENV_FILE@|$(sed_escape "$ARCA_ENV_FILE")|g"
        -e "s|@ARCA_STATE_DIR@|$(sed_escape "$ARCA_STATE_DIR")|g"
        -e "s|@ARCA_DATA_DIR@|$(sed_escape "$ARCA_DATA_DIR")|g"
        -e "s|@ARCA_MOUNT_POINT@|$(sed_escape "$ARCA_MOUNT_POINT")|g"
    )
    if (( GUARD_ACTIVE == 0 )); then
        sed -e '/^# ARCA_MOUNT_GUARD_BEGIN$/,/^# ARCA_MOUNT_GUARD_END$/d' \
            "${sed_args[@]}" "$UNIT_TEMPLATE"
    else
        sed "${sed_args[@]}" "$UNIT_TEMPLATE"
    fi
}

resolve_mount_point
if (( ! NO_SYSTEMD || DRY_RUN )); then
    [[ -f "$UNIT_TEMPLATE" ]] || die "missing systemd template: $UNIT_TEMPLATE"
fi
need mountpoint
decide_mount_guard

if (( DRY_RUN )); then
    log "Dry run: no files will be written"
    printf '\n--- %s ---\n' "$ARCA_CONFIG"
    render_config
    printf '\n--- /etc/systemd/system/%s.service ---\n' "$ARCA_SERVICE"
    render_unit
    printf '\n'
    log "Data: $ARCA_DATA_DIR"
    log "State: $ARCA_STATE_DIR"
    if (( GUARD_ACTIVE )); then
        log "Mount guard: $ARCA_MOUNT_POINT"
    else
        log "Mount guard: none (the archive is allowed on the root filesystem)"
    fi
    if [[ -n "$ARCA_SOURCE" ]]; then
        log "Binary source: $ARCA_SOURCE"
    else
        log "Binary source: release $ARCA_REPO (target $(detect_target))"
    fi
    exit 0
fi

need install
need sed
need awk
need getent
need id
need useradd
need groupadd
need findmnt
need mountpoint
need readlink
need mktemp
need runuser
need stat

TMPDIR="$(mktemp -d)"
SOURCE_BIN=""

prepare_binary() {
    if [[ -n "$ARCA_SOURCE" ]]; then
        [[ -f "$ARCA_SOURCE" ]] || die "binary not found: $ARCA_SOURCE"
        SOURCE_BIN="$(readlink -f "$ARCA_SOURCE")"
        [[ -x "$SOURCE_BIN" ]] || die "binary is not executable: $SOURCE_BIN"
        if [[ -n "$ARCA_SHA256" ]]; then
            need sha256sum
            local actual
            actual="$(sha256sum "$SOURCE_BIN" | awk '{print $1}')"
            [[ "$actual" == "$ARCA_SHA256" ]] \
                || die "SHA256 mismatch for $SOURCE_BIN: expected $ARCA_SHA256, got $actual"
        fi
        log "Using local binary: $SOURCE_BIN"
        return
    fi

    need curl
    need tar
    need sha256sum

    local target version asset base
    target="$(detect_target)"
    if [[ -z "$ARCA_VERSION" ]]; then
        log "Resolving the latest release of $ARCA_REPO"
        local api json
        api="https://api.github.com/repos/$ARCA_REPO/releases/latest"
        json="$(curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-delay 2 "$api" 2>/dev/null)" \
            || die "cannot read $api; set ARCA_VERSION or ARCA_BINARY (private repositories need a local build)"
        version="$(printf '%s\n' "$json" \
            | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' \
            | head -n1 \
            | sed -E 's/.*"([^"]*)"$/\1/')"
        [[ -n "$version" ]] || die "cannot determine the latest release tag; set ARCA_VERSION"
    else
        version="$ARCA_VERSION"
        [[ "$version" == v* ]] || version="v$version"
    fi
    [[ "$version" =~ ^v[0-9A-Za-z._+-]+$ ]] || die "invalid release version: $version"

    local asset_version="${version#v}"
    asset="arcad-${asset_version}-${target}.tar.gz"
    base="https://github.com/$ARCA_REPO/releases/download/$version/$asset"
    log "Downloading $base"
    curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-delay 2 \
        -o "$TMPDIR/$asset" "$base" \
        || die "download failed; for a private repository build from source and set ARCA_BINARY"
    curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-delay 2 \
        -o "$TMPDIR/$asset.sha256" "$base.sha256" \
        || die "checksum download failed: $base.sha256"
    (cd "$TMPDIR" && sha256sum -c "$asset.sha256") \
        || die "checksum verification failed for $asset"
    tar -xzf "$TMPDIR/$asset" -C "$TMPDIR" arcad \
        || die "cannot extract arcad from $asset"
    SOURCE_BIN="$TMPDIR/arcad"
    [[ -x "$SOURCE_BIN" ]] || die "downloaded archive does not contain an executable arcad"
    log "Verified and extracted $asset"
}

prepare_binary

# Resolve an existing user's primary group before writing the unit.
if getent passwd "$ARCA_USER" >/dev/null 2>&1; then
    actual_group="$(id -gn "$ARCA_USER")"
    if [[ "$actual_group" != "$ARCA_GROUP" ]]; then
        warn "user $ARCA_USER already exists with primary group $actual_group; using that group"
        ARCA_GROUP="$actual_group"
    fi
fi

if (( ! NO_SYSTEMD )); then
    if ! command -v systemctl >/dev/null 2>&1 || [[ ! -d /run/systemd/system ]]; then
        warn "systemd was not detected; installing without a service"
        NO_SYSTEMD=1
    fi
fi

if (( ! NO_SYSTEMD )); then
    SERVICE_UNIT="/etc/systemd/system/$ARCA_SERVICE.service"
    if systemctl cat "$ARCA_SERVICE" >/dev/null 2>&1; then
        if systemctl is-active --quiet "$ARCA_SERVICE"; then
            log "Stopping $ARCA_SERVICE before replacing the binary"
            systemctl stop "$ARCA_SERVICE"
        fi
    fi
fi

if ! getent group "$ARCA_GROUP" >/dev/null 2>&1; then
    log "Creating system group $ARCA_GROUP"
    groupadd --system "$ARCA_GROUP"
fi

if ! getent passwd "$ARCA_USER" >/dev/null 2>&1; then
    NOLOGIN="$(command -v nologin || printf '/usr/sbin/nologin')"
    log "Creating system user $ARCA_USER"
    useradd --system \
        --gid "$ARCA_GROUP" \
        --home-dir "$ARCA_STATE_DIR" \
        --shell "$NOLOGIN" \
        --no-create-home \
        "$ARCA_USER"
fi

install -d -m 0750 -o root -g "$ARCA_GROUP" "$(dirname -- "$ARCA_CONFIG")"
install -d -m 0750 -o "$ARCA_USER" -g "$ARCA_GROUP" "$ARCA_STATE_DIR"
install -d -m 0750 -o "$ARCA_USER" -g "$ARCA_GROUP" "$ARCA_DATA_DIR"
install -d -m 0755 -o root -g root "$(dirname -- "$ARCA_BIN")"
chown -R "$ARCA_USER:$ARCA_GROUP" "$ARCA_STATE_DIR"

if [[ -e "$ARCA_DATA_DIR/manifest.json" ]]; then
    manifest_owner="$(stat -c '%U' "$ARCA_DATA_DIR/manifest.json" 2>/dev/null || true)"
    if [[ -n "$manifest_owner" && "$manifest_owner" != "$ARCA_USER" ]]; then
        warn "manifest.json is owned by $manifest_owner; if Arca must write it, run:"
        warn "  sudo chown -R $ARCA_USER:$ARCA_GROUP $ARCA_DATA_DIR"
    fi
fi

log "Installing binary to $ARCA_BIN"
install -m 0755 -o root -g root "$SOURCE_BIN" "$ARCA_BIN.tmp.$$"
mv -f "$ARCA_BIN.tmp.$$" "$ARCA_BIN"

CREATED_CONFIG=0
if [[ -e "$ARCA_CONFIG" ]]; then
    log "Keeping existing configuration: $ARCA_CONFIG"
else
    log "Writing configuration: $ARCA_CONFIG"
    config_tmp="$(mktemp "$TMPDIR/arca.toml.XXXXXX")"
    render_config > "$config_tmp"
    install -m 0640 -o root -g "$ARCA_GROUP" "$config_tmp" "$ARCA_CONFIG"
    CREATED_CONFIG=1
fi
chown root:"$ARCA_GROUP" "$ARCA_CONFIG"
chmod 0640 "$ARCA_CONFIG"

if [[ ! -e "$ARCA_ENV_FILE" ]]; then
    log "Writing service environment: $ARCA_ENV_FILE"
    env_tmp="$(mktemp "$TMPDIR/arca.env.XXXXXX")"
    cat > "$env_tmp" <<'EOF'
# Arca service environment. Keep this file private.
# Values here override the Environment= defaults in the unit file.
RUST_LOG=arcad=info,tower_http=warn
# HF_TOKEN=hf_...
# ARCA_TOKEN=...
# ARCA_ADMIN_TOKEN=...
EOF
    install -m 0640 -o root -g "$ARCA_GROUP" "$env_tmp" "$ARCA_ENV_FILE"
fi

if [[ "$CREATED_CONFIG" == 1 ]]; then
    log "Initializing the empty archive at $ARCA_DATA_DIR"
    runuser -u "$ARCA_USER" -- \
        "$ARCA_BIN" --config "$ARCA_CONFIG" init \
        --name "$ARCA_NAME" --data-dir "$ARCA_DATA_DIR"
fi

log "Validating the configuration"
runuser -u "$ARCA_USER" -- \
    "$ARCA_BIN" --config "$ARCA_CONFIG" info >/dev/null

if (( ! NO_SYSTEMD )); then
    log "Writing systemd unit: $SERVICE_UNIT"
    unit_tmp="$(mktemp "$TMPDIR/arcad.service.XXXXXX")"
    render_unit > "$unit_tmp"
    install -m 0644 -o root -g root "$unit_tmp" "$SERVICE_UNIT"

    if command -v systemd-analyze >/dev/null 2>&1; then
        systemd-analyze verify "$SERVICE_UNIT" >/dev/null 2>&1 \
            || warn "systemd-analyze reported a unit warning; check: systemd-analyze verify $SERVICE_UNIT"
    fi

    systemctl daemon-reload
    systemctl enable "$ARCA_SERVICE" >/dev/null

    if is_true "$ARCA_START"; then
        log "Starting $ARCA_SERVICE"
        if ! systemctl restart "$ARCA_SERVICE"; then
            warn "the service failed to start"
            systemctl --no-pager --full status "$ARCA_SERVICE" || true
            journalctl -u "$ARCA_SERVICE" -n 50 --no-pager || true
            exit 1
        fi
        if ! systemctl is-active --quiet "$ARCA_SERVICE"; then
            warn "the service is not active; a start condition is unmet or the process exited"
            systemctl --no-pager --full status "$ARCA_SERVICE" || true
            journalctl -u "$ARCA_SERVICE" -n 50 --no-pager || true
            exit 1
        fi
    else
        log "Service enabled but not started (ARCA_START=0)"
    fi
fi

if (( NO_SYSTEMD )); then
    log "Start manually with:"
    printf '  sudo -u %s %s --config %s serve\n' "$ARCA_USER" "$ARCA_BIN" "$ARCA_CONFIG"
fi

if (( ! NO_SYSTEMD )) && is_true "$ARCA_START" && command -v curl >/dev/null 2>&1; then
    health_host="$BIND_HOST"
    case "$health_host" in
        0.0.0.0|"::"|"[::]") health_host="127.0.0.1" ;;
        "[::1]"|"::1") health_host="[::1]" ;;
    esac
    healthy=0
    for ((i = 0; i < ARCA_HEALTH_SECS * 2; i++)); do
        if curl -fsS --max-time 2 "http://$health_host:$BIND_PORT/health" >/dev/null 2>&1; then
            healthy=1
            break
        fi
        sleep 0.5
    done
    if (( healthy == 1 )); then
        log "Health check passed"
    else
        warn "health check did not pass within ${ARCA_HEALTH_SECS}s; on a large archive the index may still be building"
        warn "inspect: journalctl -u $ARCA_SERVICE -n 50"
    fi
fi

display_host="$BIND_HOST"
case "$display_host" in
    0.0.0.0|"::"|"[::]")
        display_host="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"
        [[ -n "$display_host" ]] || display_host="127.0.0.1"
        ;;
esac

printf '\nArca is installed.\n'
printf '  Binary:  %s\n' "$ARCA_BIN"
printf '  Config:  %s\n' "$ARCA_CONFIG"
printf '  State:   %s\n' "$ARCA_STATE_DIR"
printf '  Archive: %s\n' "$ARCA_DATA_DIR"
if (( ! NO_SYSTEMD )); then
    printf '  Service: %s\n' "$ARCA_SERVICE"
    printf '  Logs:    journalctl -u %s -f\n' "$ARCA_SERVICE"
fi
printf '  URL:     http://%s:%s\n' "$display_host" "$BIND_PORT"
if (( GUARD_ACTIVE )); then
    printf '  Mount guard: %s (the service will not start unless it is a mount point)\n' "$ARCA_MOUNT_POINT"
else
    printf '  Mount guard: none (the archive is on the root filesystem)\n'
fi

if (( GENERATED_RUNNER == 1 )); then
    printf '\nGenerated runner token (store it now):\n  %s\n' "$ARCA_RUNNER_TOKEN"
fi
if (( GENERATED_ADMIN == 1 )); then
    printf '\nGenerated admin token (store it now):\n  %s\n' "$ARCA_ADMIN_TOKEN"
fi
if (( LOOPBACK == 1 )); then
    printf '\nThe admin plane is loopback-only. For LAN runners, rerun with\n'
    printf 'ARCA_BIND=0.0.0.0:8080 (tokens are generated automatically) and review\n'
    printf 'the security notes in docs/INSTALL-LINUX.md.\n'
else
    printf '\nTokens are stored in %s (mode 0640). Read them with:\n  sudo grep -E "token =" %s\n' \
        "$ARCA_CONFIG" "$ARCA_CONFIG"
fi

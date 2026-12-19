#!/usr/bin/env bash
# Remove the Arca service and binary from a Linux host.
#
# The archive is never deleted. Configuration, state and the service account
# are kept unless you ask for them explicitly:
#
#   sudo ./packaging/linux/uninstall.sh                  # service + binary
#   sudo ARCA_PURGE_CONFIG=1 ./packaging/linux/uninstall.sh
#   sudo ARCA_PURGE_STATE=1  ./packaging/linux/uninstall.sh
#   sudo ARCA_PURGE_CONFIG=1 ARCA_PURGE_STATE=1 ./packaging/linux/uninstall.sh
#
# See docs/INSTALL-LINUX.md. Read this script before running it.
set -Eeuo pipefail
umask 077

ARCA_USER="${ARCA_USER:-arca}"
ARCA_GROUP="${ARCA_GROUP:-$ARCA_USER}"
ARCA_BIN="${ARCA_BIN:-/usr/local/bin/arcad}"
ARCA_CONFIG="${ARCA_CONFIG:-/etc/arca/arca.toml}"
ARCA_ENV_FILE="${ARCA_ENV_FILE:-/etc/arca/arca.env}"
ARCA_STATE_DIR="${ARCA_STATE_DIR:-/var/lib/arca}"
ARCA_DATA_DIR="${ARCA_DATA_DIR:-/mnt/arca/archivio}"
ARCA_SERVICE="${ARCA_SERVICE:-arcad}"
ARCA_SERVICE="${ARCA_SERVICE%.service}"
ARCA_KEEP_BINARY="${ARCA_KEEP_BINARY:-0}"
ARCA_PURGE_CONFIG="${ARCA_PURGE_CONFIG:-0}"
ARCA_PURGE_STATE="${ARCA_PURGE_STATE:-0}"
ARCA_DRY_RUN="${ARCA_DRY_RUN:-0}"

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

if (( ! DRY_RUN )) && (( EUID != 0 )); then
    die "run this uninstaller as root: sudo $0"
fi

trim_trailing_slash() {
    local value="$1"
    while [[ "$value" == */ && "$value" != "/" ]]; do
        value="${value%/}"
    done
    printf '%s' "$value"
}

ARCA_BIN="$(trim_trailing_slash "$ARCA_BIN")"
ARCA_CONFIG="$(trim_trailing_slash "$ARCA_CONFIG")"
ARCA_ENV_FILE="$(trim_trailing_slash "$ARCA_ENV_FILE")"
ARCA_STATE_DIR="$(trim_trailing_slash "$ARCA_STATE_DIR")"
ARCA_DATA_DIR="$(trim_trailing_slash "$ARCA_DATA_DIR")"

[[ "$ARCA_SERVICE" =~ ^[A-Za-z0-9_.@-]+$ ]] || die "invalid ARCA_SERVICE: $ARCA_SERVICE"
[[ "$ARCA_BIN" == /* && "$ARCA_BIN" != "/" ]] || die "invalid ARCA_BIN: $ARCA_BIN"
[[ "$ARCA_CONFIG" == /* && "$ARCA_CONFIG" != "/" ]] || die "invalid ARCA_CONFIG: $ARCA_CONFIG"
[[ "$ARCA_ENV_FILE" == /* && "$ARCA_ENV_FILE" != "/" ]] || die "invalid ARCA_ENV_FILE: $ARCA_ENV_FILE"
[[ "$ARCA_STATE_DIR" == /* && "$ARCA_STATE_DIR" != "/" ]] || die "invalid ARCA_STATE_DIR: $ARCA_STATE_DIR"
[[ "$ARCA_DATA_DIR" == /* && "$ARCA_DATA_DIR" != "/" ]] || die "invalid ARCA_DATA_DIR: $ARCA_DATA_DIR"

# A recursive purge must never target a top-level system directory.
case "$ARCA_STATE_DIR" in
    /bin|/boot|/dev|/etc|/home|/lib|/lib32|/lib64|/media|/mnt|/opt|/proc|/root|/run|/sbin|/srv|/sys|/tmp|/usr|/usr/lib|/usr/local|/usr/share|/var|/var/cache|/var/lib|/var/log|/var/spool|/var/tmp)
        die "refusing to purge a top-level system directory: $ARCA_STATE_DIR"
        ;;
esac

remove_file() {
    local path="$1"
    if [[ -e "$path" || -L "$path" ]]; then
        if (( DRY_RUN )); then
            log "Would remove $path"
        else
            log "Removing $path"
            rm -f -- "$path"
        fi
    fi
}

remove_dir() {
    local path="$1"
    if [[ -d "$path" ]]; then
        if (( DRY_RUN )); then
            log "Would remove directory $path"
        else
            log "Removing directory $path"
            rm -rf -- "$path"
        fi
    fi
}

if command -v systemctl >/dev/null 2>&1 && [[ -d /run/systemd/system ]]; then
    if systemctl cat "$ARCA_SERVICE" >/dev/null 2>&1; then
        if (( DRY_RUN )); then
            log "Would stop and disable $ARCA_SERVICE"
        else
            log "Stopping and disabling $ARCA_SERVICE"
            systemctl stop "$ARCA_SERVICE" 2>/dev/null || true
            systemctl disable "$ARCA_SERVICE" >/dev/null 2>&1 || true
        fi
    fi
    remove_file "/etc/systemd/system/$ARCA_SERVICE.service"
    if (( ! DRY_RUN )); then
        systemctl daemon-reload
    fi
else
    warn "systemd not detected; only files will be removed"
fi

if is_true "$ARCA_KEEP_BINARY"; then
    log "Keeping binary: $ARCA_BIN (ARCA_KEEP_BINARY=1)"
else
    remove_file "$ARCA_BIN"
fi

if is_true "$ARCA_PURGE_CONFIG"; then
    remove_file "$ARCA_CONFIG"
    remove_file "$ARCA_ENV_FILE"
    if [[ -d "$(dirname -- "$ARCA_CONFIG")" ]]; then
        if (( DRY_RUN )); then
            log "Would remove $(dirname -- "$ARCA_CONFIG") if empty"
        else
            rmdir --ignore-fail-on-non-empty -- "$(dirname -- "$ARCA_CONFIG")" 2>/dev/null || true
        fi
    fi
else
    log "Keeping configuration: $ARCA_CONFIG"
    log "Keeping service environment: $ARCA_ENV_FILE"
fi

if is_true "$ARCA_PURGE_STATE"; then
    warn "state contains credentials, job history and the server lock"
    remove_dir "$ARCA_STATE_DIR"
else
    log "Keeping state: $ARCA_STATE_DIR"
fi

if (( DRY_RUN )); then
    printf '\nDry run complete: no files were removed.\n'
else
    printf '\nArca has been removed from the service manager.\n'
fi
printf 'The archive was not touched: %s\n' "$ARCA_DATA_DIR"
printf 'The service account %s:%s was not removed.\n' "$ARCA_USER" "$ARCA_GROUP"
printf 'If you are sure it is unused, remove it manually with:\n'
printf '  sudo userdel %s\n  sudo groupdel %s\n' "$ARCA_USER" "$ARCA_GROUP"

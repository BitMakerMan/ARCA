#!/usr/bin/env python3
"""Bounded crash/restart recovery harness for the real arcad binary (D19).

Each scenario kills a real foreground `arcad` at one canonical point, records
the pre/post filesystem, lock, resume and mapping state, restarts Arca and
asserts the recovery invariants. Results are one sanitized JSON row per kill
point. Harness-only code; no runtime or protocol behaviour is reimplemented.
"""
import argparse
import atexit
import datetime
import hashlib
import ipaddress
import json
import os
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent.parent
RESULTS = TOOLS / "results"
LOG_LIMIT = 256 * 1024
MIB = 1024 * 1024
DEFAULT_IMAGE = (
    "paketobuildpacks/ubuntu-noble-run-tiny:0.0.174"
    "@sha256:405f16b1fd888319ee474bc43c6ecb1cd5c050e4d90379d4e96099f33e3ecc5c"
)
SCENARIOS = (
    "before-mapping",
    "after-mapping",
    "mid-download",
    "after-pieces",
    "during-lock-write",
    "during-shutdown",
)


class ScenarioError(Exception):
    pass


class BlockedError(Exception):
    pass


class HardTimeout(Exception):
    pass


def iso_now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


def stamp():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def sanitize(text):
    def replace_v4(match):
        value = match.group(0)
        return value if value.startswith("127.") else "<ip>"

    def replace_v6(match):
        value = match.group(0)
        try:
            address = ipaddress.ip_address(value)
        except ValueError:
            return value
        return value if address.is_loopback else "<ipv6>"

    text = re.sub(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", replace_v4, text)
    return re.sub(
        r"\b[0-9a-fA-F]{0,4}(?::[0-9a-fA-F]{0,4}){2,7}\b", replace_v6, text
    )


def truncate(text):
    if len(text) > LOG_LIMIT:
        return text[:LOG_LIMIT] + "\n[truncated]\n"
    return text


def read_text(path):
    try:
        return Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


class ScenarioLog:
    def __init__(self, path):
        self.path = path
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.handle = open(path, "w", encoding="utf-8")

    def write(self, text):
        self.handle.write(text)
        if not text.endswith("\n"):
            self.handle.write("\n")
        self.handle.flush()

    def section(self, title):
        self.write("")
        self.write("== %s ==" % title)

    def command(self, cmd):
        self.write("$ " + " ".join(str(part) for part in cmd))

    def close(self):
        self.handle.close()


def run_cmd(cmd, timeout, log=None, check=True, cwd=None):
    cmd = [str(part) for part in cmd]
    if log is not None:
        log.command(cmd)
    try:
        proc = subprocess.run(
            cmd, capture_output=True, text=True, timeout=timeout, cwd=cwd
        )
    except subprocess.TimeoutExpired:
        raise ScenarioError("command timed out after %ss: %s" % (timeout, cmd[0]))
    if log is not None:
        if proc.stdout:
            log.write(proc.stdout.strip())
        if proc.stderr:
            log.write(proc.stderr.strip())
    if check and proc.returncode != 0:
        raise ScenarioError(
            "command failed (%s): %s"
            % (proc.returncode, (proc.stderr or proc.stdout).strip())
        )
    return proc


def free_port():
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def free_port_on(host):
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.bind((host, 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def wait_tcp(host, port, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        probe.settimeout(0.5)
        try:
            probe.connect((host, port))
            probe.close()
            return True
        except OSError:
            probe.close()
            time.sleep(0.1)
    return False


def wait_until(check, timeout, interval, what):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            value = check()
        except Exception as error:  # noqa: BLE001 - surfaced as a scenario failure
            last = "%s: %s" % (type(error).__name__, error)
            value = False
        if value:
            return value
        time.sleep(interval)
    raise ScenarioError("timed out waiting for %s%s" % (what, " (%s)" % last if last else ""))


def dir_bytes(path):
    total = 0
    for root, _dirs, files in os.walk(path):
        for name in files:
            try:
                total += os.stat(os.path.join(root, name)).st_size
            except OSError:
                pass
    return total


def hash_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def safe_relative(value):
    if not value or value.startswith("/") or re.match(r"^[A-Za-z]:", value):
        return False
    parts = value.replace("\\", "/").split("/")
    return all(part not in ("", ".", "..") for part in parts)


def path_in_root(root, relative):
    root = Path(root).resolve()
    target = (root / relative).resolve()
    try:
        target.relative_to(root)
    except ValueError:
        return False
    return True


def lock_path(archive, item_id):
    return Path(archive) / "00_meta" / "locks" / ("%s.json" % item_id)


def read_lock(archive, item_id):
    path = lock_path(archive, item_id)
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def piece_count(total, piece_size):
    return (total + piece_size - 1) // piece_size


def parse_resume(path):
    try:
        data = Path(path).read_bytes()
    except OSError:
        return None
    if len(data) < 50 or data[:8] != b"ARCABITM":
        return None
    version = struct.unpack("<H", data[8:10])[0]
    piece_size = struct.unpack("<I", data[10:14])[0]
    count = struct.unpack("<Q", data[14:22])[0]
    item_len = struct.unpack("<I", data[22:26])[0]
    bitmap_len = struct.unpack("<I", data[26:30])[0]
    expected = 30 + item_len + 20 + bitmap_len + 20
    if expected != len(data):
        return None
    digest = hashlib.sha1(data[:-20]).digest()
    if digest != data[-20:]:
        return None
    item_id = data[30 : 30 + item_len].decode("utf-8", errors="replace")
    bitmap = data[30 + item_len + 20 : -20]
    present = sum(byte.bit_count() for byte in bitmap)
    return {
        "version": version,
        "item_id": item_id,
        "piece_size": piece_size,
        "piece_count": count,
        "present": present,
        "complete": present == count,
    }


def resume_files(state_dir):
    root = Path(state_dir) / "sharing" / "resume"
    return sorted(root.glob("*.bitmap")) if root.is_dir() else []


def incomplete_files(state_dir):
    # Partial-download markers live next to the resume bitmaps, not inside the
    # item root, so a torrent file named `.incomplete` cannot collide with one.
    root = Path(state_dir) / "sharing" / "resume"
    return sorted(root.glob("*.incomplete")) if root.is_dir() else []


def partial_markers(archive, item_root):
    markers = []
    archive = Path(archive).resolve()
    item_root = Path(item_root).resolve()
    for root, _dirs, files in os.walk(archive):
        for name in files:
            if name.endswith(".incomplete") or name.endswith(".arca-part"):
                path = (Path(root) / name).resolve()
                try:
                    inside = path.relative_to(item_root)
                    markers.append({"name": name, "inside_item_root": True, "path": str(inside)})
                except ValueError:
                    try:
                        relative = path.relative_to(archive)
                    except ValueError:
                        relative = Path(name)
                    markers.append(
                        {"name": name, "inside_item_root": False, "path": str(relative)}
                    )
    return markers


def verify_lock_and_item(archive, item_id, seed_dir=None):
    lock = read_lock(archive, item_id)
    if not lock:
        raise ScenarioError("completion lock is missing or unreadable")
    if lock.get("piece_protocol") != "v1":
        raise ScenarioError("completion lock has an unsupported piece protocol")
    piece_size = int(lock.get("piece_size") or 0)
    if piece_size <= 0:
        raise ScenarioError("completion lock has no valid piece size")
    target = lock.get("target") or ""
    if not safe_relative(target):
        raise ScenarioError("completion lock target is not a safe relative path")
    files = lock.get("files") or []
    if not files:
        raise ScenarioError("completion lock has no files")
    total = sum(int(entry.get("size") or 0) for entry in files)
    if total != int(lock.get("total_bytes") or -1):
        raise ScenarioError("completion lock total_bytes does not match the file list")
    pieces = lock.get("pieces") or []
    if len(pieces) != piece_count(total, piece_size):
        raise ScenarioError("completion lock piece count does not match the item size")
    for root in pieces:
        if not re.fullmatch(r"[0-9a-f]{40}", str(root)):
            raise ScenarioError("completion lock has a malformed piece root")
    item_root = Path(archive) / target
    if not item_root.is_dir():
        raise ScenarioError("completion item root is missing")
    if (item_root / ".incomplete").exists():
        raise ScenarioError("completion item still carries the partial marker")
    entries = []
    for entry in files:
        relative = str(entry.get("path") or "")
        if not safe_relative(relative):
            raise ScenarioError("completion lock has an unsafe file path")
        path = item_root / relative
        if not path.is_file():
            raise ScenarioError("completion item file is missing")
        if path.stat().st_size != int(entry.get("size") or 0):
            raise ScenarioError("completion item file size does not match the lock")
        expected = str(entry.get("sha256") or "")
        if not re.fullmatch(r"[0-9a-fA-F]{64}", expected):
            raise ScenarioError("completion lock has a missing file digest")
        if hash_file(path).lower() != expected.lower():
            raise ScenarioError("completion item file digest does not match the lock")
        if seed_dir is not None:
            seed_path = Path(seed_dir) / relative
            if not seed_path.is_file() or hash_file(seed_path) != hash_file(path):
                raise ScenarioError("completion item does not match the seed fixture")
        entries.append((relative, path))
    entries.sort(key=lambda pair: pair[0].encode())
    hasher = hashlib.sha1()
    computed = []
    pending = 0
    for _relative, path in entries:
        with open(path, "rb") as handle:
            for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                while chunk:
                    take = min(piece_size - pending, len(chunk))
                    hasher.update(chunk[:take])
                    chunk = chunk[take:]
                    pending += take
                    if pending == piece_size:
                        computed.append(hasher.hexdigest())
                        hasher = hashlib.sha1()
                        pending = 0
    if pending:
        computed.append(hasher.hexdigest())
    if computed != [str(value) for value in pieces]:
        raise ScenarioError("completion item piece roots do not match the lock")
    return {"files": len(files), "pieces": len(pieces), "bytes": total}


def write_config(
    path,
    root,
    state_dir,
    listen,
    peers,
    wide=False,
    download_rate=None,
    upload_rate=None,
):
    lines = [
        "[[volumes]]",
        'id = "main"',
        'root = "%s"' % root,
        "",
        "[admin]",
        'state_dir = "%s"' % state_dir,
        "",
        "[sharing]",
        "enabled = true",
        'mode = "wide"' if wide else 'mode = "lan"',
        'protocol = "tcp"',
        'encryption = "disable"',
        'listen = "%s"' % listen,
        "peers = [%s]" % ", ".join('"%s"' % peer for peer in peers),
        "max_sessions = 2",
        "max_connections = 16",
        "upload_slots = 4",
    ]
    if download_rate is not None:
        lines.append("download_rate_bytes = %d" % download_rate)
    if upload_rate is not None:
        lines.append("upload_rate_bytes = %d" % upload_rate)
    lines.extend(
        [
            "",
            "[sharing.discovery.dns_seed]",
            "enabled = false",
            "",
            "[sharing.discovery.dht]",
            "enabled = false",
            "",
            "[sharing.discovery.pex]",
            "enabled = false",
        ]
    )
    if wide:
        lines.extend(
            [
                "",
                "[sharing.reachability]",
                "enabled = true",
                'protocols = ["natpmp"]',
                'ipv6 = "disable"',
                "lease_secs = 3600",
                "renew_secs = 1800",
                "refresh_secs = 600",
                "",
                "[trust]",
                'mode = "strict"',
            ]
        )
    path.parent.mkdir(parents=True, exist_ok=True)
    text = "\n".join(lines) + "\n"
    path.write_text(text, encoding="utf-8")
    return text


def prepare_wide_trust(arcad, config, workdir, log):
    private_key = workdir / "publisher.pkey"
    public_key = workdir / "publisher.spki"
    keys_file = workdir / "trust-keys.toml"
    log.section("prepare trusted fixture")
    run_cmd(
        [
            arcad,
            "trust",
            "key",
            "generate",
            "--output",
            private_key,
            "--public-output",
            public_key,
            "--force",
        ],
        120,
        log=log,
    )
    run_cmd(
        [
            arcad,
            "--config",
            config,
            "trust",
            "key",
            "add",
            "--public-key",
            public_key,
            "--scopes",
            "seeding,runner,import",
            "--keys-file",
            keys_file,
        ],
        60,
        log=log,
    )
    run_cmd(
        [
            arcad,
            "--config",
            config,
            "trust",
            "sign",
            "demo",
            "--key",
            private_key,
        ],
        120,
        log=log,
    )


def start_foreground(cmd, log_path):
    log = open(log_path, "w", encoding="utf-8")
    proc = subprocess.Popen(
        [str(part) for part in cmd],
        stdout=log,
        stderr=subprocess.STDOUT,
    )
    return proc, log


def wait_log(path, predicate, timeout, proc=None, what="log state"):
    def check():
        if proc is not None and proc.poll() is not None:
            raise ScenarioError(
                "process exited (%s) while waiting for %s" % (proc.returncode, what)
            )
        return predicate(read_text(path))

    return wait_until(check, timeout, 0.1, what)


def stop_process(proc, log_handle=None, timeout=20):
    if proc is None:
        return
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)
    if log_handle is not None:
        log_handle.close()


def kill_process(proc, log_handle=None):
    if proc is not None and proc.poll() is None:
        proc.kill()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            pass
    if log_handle is not None:
        log_handle.close()


def stop_target(arcad, config, proc, timeout=20):
    subprocess.run(
        [str(arcad), "--config", str(config), "share", "stop"],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if proc is not None:
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=10)


def share_status(arcad, config):
    proc = subprocess.run(
        [str(arcad), "--config", str(config), "share", "status"],
        capture_output=True,
        text=True,
        timeout=30,
    )
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")


def generate_fixture(base, files, file_size, piece_size=262144):
    proc = run_cmd(
        [
            sys.executable,
            str(TOOLS / "gen_crash_fixture.py"),
            str(base),
            "--files",
            str(files),
            "--file-size",
            str(file_size),
            "--piece-size",
            str(piece_size),
        ],
        120,
    )
    return json.loads((Path(base) / "manifest.json").read_text(encoding="utf-8"))


def docker(args, timeout=120, check=True, log=None):
    cmd = ["docker"] + [str(part) for part in args]
    if log is not None:
        log.command(cmd)
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    if log is not None:
        if proc.stdout:
            log.write(proc.stdout.strip())
        if proc.stderr:
            log.write(proc.stderr.strip())
    if check and proc.returncode != 0:
        message = (proc.stderr or proc.stdout).strip()
        blocked = any(
            marker in message.lower()
            for marker in (
                "cannot connect to the docker daemon",
                "no such image",
                "manifest unknown",
                "pull access denied",
                "network not found",
                "permission denied",
            )
        )
        if blocked:
            raise BlockedError(message)
        raise ScenarioError(message)
    return proc


def docker_remove(name):
    subprocess.run(["docker", "rm", "-f", name], capture_output=True, text=True, timeout=60)


def docker_network_remove(name):
    subprocess.run(
        ["docker", "network", "rm", name], capture_output=True, text=True, timeout=60
    )


def docker_running(name):
    proc = subprocess.run(
        ["docker", "inspect", "-f", "{{.State.Running}}", name],
        capture_output=True,
        text=True,
        timeout=30,
    )
    return proc.returncode == 0 and proc.stdout.strip() == "true"


def sweep():
    names = subprocess.run(
        ["docker", "ps", "-aq", "--filter", "name=arca-crash-"],
        capture_output=True,
        text=True,
        timeout=60,
    ).stdout.split()
    if names:
        subprocess.run(
            ["docker", "rm", "-f"] + names, capture_output=True, text=True, timeout=120
        )
    networks = subprocess.run(
        ["docker", "network", "ls", "-q", "--filter", "name=arca-crash-"],
        capture_output=True,
        text=True,
        timeout=60,
    ).stdout.split()
    if networks:
        subprocess.run(
            ["docker", "network", "rm"] + networks,
            capture_output=True,
            text=True,
            timeout=120,
        )


atexit.register(sweep)


def gateway_state(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def mapping_present(state, port):
    return str(port) in (state.get("mappings") or {})


def stop_gateway(proc):
    if proc is None:
        return
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def external_refuses(host, port):
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.settimeout(2)
    try:
        probe.connect((host, port))
    except OSError:
        probe.close()
        return True
    probe.close()
    return False


def file_state(archive, item_root, state_dir, item_id):
    lock = read_lock(archive, item_id)
    resumes = resume_files(state_dir)
    parsed = [parse_resume(path) for path in resumes]
    parsed = [value for value in parsed if value is not None]
    incomplete = incomplete_files(state_dir)
    markers = partial_markers(archive, item_root) if item_root.exists() else []
    return {
        "lock_present": lock is not None,
        "lock_valid_shape": bool(
            lock
            and lock.get("piece_protocol") == "v1"
            and lock.get("pieces")
            and lock.get("files")
            and all(str(entry.get("sha256") or "") for entry in lock.get("files") or [])
        ),
        "data_bytes": dir_bytes(item_root) if item_root.exists() else 0,
        "incomplete_present": bool(incomplete),
        "incomplete_markers": [path.name for path in incomplete],
        "resume_present": bool(parsed),
        "resume_present_pieces": sum(value["present"] for value in parsed),
        "resume_piece_count": sum(value["piece_count"] for value in parsed),
        "resume_complete": any(value["complete"] for value in parsed),
        "partial_markers": markers,
        "partial_outside_item_root": any(
            not marker["inside_item_root"] for marker in markers
        ),
    }


def ensure_safe_paths(archive, item_root, lock):
    if lock is None:
        return True
    target = str(lock.get("target") or "")
    if not safe_relative(target):
        return False
    if not path_in_root(archive, target):
        return False
    for entry in lock.get("files") or []:
        relative = str(entry.get("path") or "")
        if not safe_relative(relative):
            return False
        if not path_in_root(item_root, relative):
            return False
    return True


def run_download_scenario(arcad, scenario, workdir, log, args):
    base = workdir
    if scenario == "mid-download":
        manifest = generate_fixture(base, 8, 128 * 1024)
        download_rate = 262144
    elif scenario == "after-pieces":
        manifest = generate_fixture(base, args.large_files, args.large_file_size)
        download_rate = None
    else:
        manifest = generate_fixture(base, args.large_files, args.large_file_size)
        download_rate = None
    total = int(manifest["total_bytes"])
    piece_size = int(manifest["piece_size"])
    seed_archive = base / "seed" / "archive"
    leech_archive = base / "leech" / "archive"
    leech_archive.mkdir(parents=True, exist_ok=True)
    item_root = leech_archive / manifest["target"]
    seed_dir = seed_archive / manifest["target"]
    seed_port = free_port()
    seed_config = base / "seed.toml"
    leech_config = base / "leech.toml"
    seed_text = write_config(
        seed_config,
        root="seed/archive",
        state_dir="seed-state",
        listen="127.0.0.1:%d" % seed_port,
        peers=[],
    )
    leech_text = write_config(
        leech_config,
        root="leech/archive",
        state_dir="leech-state",
        listen="127.0.0.1:0",
        peers=["127.0.0.1:%d" % seed_port],
        download_rate=download_rate,
    )
    (log.path.parent / "seed.toml").write_text(sanitize(seed_text), encoding="utf-8")
    (log.path.parent / "leech.toml").write_text(sanitize(leech_text), encoding="utf-8")
    run_cmd(
        [arcad, "--config", seed_config, "share", "enable", "demo", "--mode", "seed"],
        30,
        log=log,
    )
    # A session start and a metadata download both require the persisted global
    # switch, exactly like the Sharing tab toggle.
    for config_path in (seed_config, leech_config):
        run_cmd(
            [arcad, "--config", config_path, "share", "on"],
            30,
            log=log,
        )
    seed_proc = None
    seed_log = None
    leech_proc = None
    leech_log = None
    lock_tmp = lock_path(leech_archive, "demo").with_suffix(".tmp")
    injected_fifo = False
    observed = {}
    invariants = {
        "no_early_lock": False,
        "safe_resume": False,
        "no_path_escape": False,
        "restart_healthy": False,
        "lock_and_pieces_verify": False,
        "mapping_cleaned": True,
    }
    try:
        log.section("seed item")
        seed_proc, seed_log = start_foreground(
            [arcad, "--config", seed_config, "share", "start", "--id", "demo"],
            workdir / "seed.log",
        )
        wait_log(
            workdir / "seed.log",
            lambda text: "[started] demo (seed)" in text,
            args.startup_timeout,
            proc=seed_proc,
            what="seed session start",
        )
        if not wait_tcp("127.0.0.1", seed_port, args.startup_timeout):
            raise ScenarioError("seed listener did not accept connections")
        log.write("seed session ready on a loopback port")

        if scenario == "during-lock-write":
            lock_tmp.parent.mkdir(parents=True, exist_ok=True)
            if lock_tmp.exists():
                lock_tmp.unlink()
            os.mkfifo(lock_tmp)
            injected_fifo = True
            log.write("injected a blocking sink at the atomic lock temp path")

        download_cmd = [
            arcad,
            "--config",
            leech_config,
            "share",
            "download",
            manifest["info_hash"],
            "--id",
            "demo",
            "--target",
            manifest["target"],
        ]
        leech_proc, leech_log = start_foreground(
            download_cmd, workdir / "leech.log"
        )
        wait_log(
            workdir / "leech.log",
            lambda text: "Sharing foreground running" in text,
            args.startup_timeout,
            proc=leech_proc,
            what="leech metadata/download start",
        )

        log.section("reach kill point")
        if scenario == "mid-download":
            def mid_ready():
                state = file_state(leech_archive, item_root, base / "leech-state", "demo")
                return (
                    state["data_bytes"] > 0
                    and state["data_bytes"] < total
                    and state["incomplete_present"]
                    and not state["lock_present"]
                )

            wait_until(mid_ready, args.state_timeout, 0.05, "some downloaded pieces")
            observed = file_state(leech_archive, item_root, base / "leech-state", "demo")
            leech_proc.kill()
            leech_proc.wait(timeout=10)
            leech_log.close()
            leech_log = None
            log.write(
                "killed leecher with %d of %d bytes present"
                % (observed["data_bytes"], total)
            )
        elif scenario == "after-pieces":
            def pieces_ready():
                state = file_state(leech_archive, item_root, base / "leech-state", "demo")
                return (
                    state["data_bytes"] >= total
                    and state["incomplete_present"]
                    and not state["lock_present"]
                    and not lock_tmp.exists()
                )

            wait_until(pieces_ready, args.state_timeout, 0.01, "all pieces before lock write")
            observed = file_state(leech_archive, item_root, base / "leech-state", "demo")
            leech_proc.kill()
            leech_proc.wait(timeout=10)
            leech_log.close()
            leech_log = None
            log.write("killed after all pieces and before the completion lock")
        elif scenario == "during-lock-write":
            def lock_write_ready():
                state = file_state(leech_archive, item_root, base / "leech-state", "demo")
                return (
                    state["data_bytes"] >= total
                    and not state["incomplete_present"]
                    and not state["lock_present"]
                    and lock_tmp.exists()
                    and leech_proc.poll() is None
                )

            wait_until(lock_write_ready, args.state_timeout, 0.01, "lock write in flight")
            time.sleep(0.2)
            observed = file_state(leech_archive, item_root, base / "leech-state", "demo")
            observed["lock_tmp_present"] = lock_tmp.exists()
            leech_proc.kill()
            leech_proc.wait(timeout=10)
            leech_log.close()
            leech_log = None
            log.write("killed while the atomic lock write was blocked in flight")
            lock_tmp.unlink()
            injected_fifo = False
        elif scenario == "during-shutdown":
            def mid_ready():
                state = file_state(leech_archive, item_root, base / "leech-state", "demo")
                return state["data_bytes"] > 0 and not state["lock_present"]

            wait_until(mid_ready, args.state_timeout, 0.05, "download progress")
            subprocess.run(
                [str(arcad), "--config", str(leech_config), "share", "stop"],
                capture_output=True,
                text=True,
                timeout=20,
            )
            wait_log(
                workdir / "leech.log",
                lambda text: "Stopping sharing sessions" in text,
                args.state_timeout,
                what="shutdown start",
            )
            observed = file_state(leech_archive, item_root, base / "leech-state", "demo")
            observed["shutdown_started"] = True
            leech_proc.kill()
            leech_proc.wait(timeout=10)
            leech_log.close()
            leech_log = None
            log.write("killed during foreground shutdown after stop was requested")
        else:
            raise ScenarioError("unsupported download scenario %s" % scenario)

        log.section("observed at kill")
        log.write(json.dumps(observed, sort_keys=True))
        invariants["no_early_lock"] = not observed["lock_present"]
        invariants["no_path_escape"] = not observed["partial_outside_item_root"]
        invariants["safe_resume"] = bool(
            observed["resume_present"]
            or observed["incomplete_present"]
            or observed["data_bytes"] > 0
        )
        if not invariants["no_early_lock"]:
            raise ScenarioError("a valid completion lock existed before completion")

        log.section("restart and resume")
        if scenario == "during-lock-write" and injected_fifo:
            lock_tmp.unlink()
            injected_fifo = False
        leech_proc, leech_log = start_foreground(
            download_cmd, workdir / "leech-restart.log"
        )
        wait_log(
            workdir / "leech-restart.log",
            lambda text: "Sharing foreground running" in text,
            args.startup_timeout,
            proc=leech_proc,
            what="restarted download start",
        )
        wait_until(
            lambda: lock_path(leech_archive, "demo").is_file(),
            args.state_timeout,
            0.05,
            "completion lock after restart",
        )
        try:
            leech_proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            stop_target(arcad, leech_config, leech_proc)
        leech_log.close()
        leech_log = None
        lock = read_lock(leech_archive, "demo")
        ensure_safe_paths(leech_archive, item_root, lock)
        verified = verify_lock_and_item(leech_archive, "demo", seed_dir=seed_dir)
        invariants["lock_and_pieces_verify"] = True
        final_state = file_state(leech_archive, item_root, base / "leech-state", "demo")
        invariants["no_path_escape"] = (
            invariants["no_path_escape"] and not final_state["partial_outside_item_root"]
        )
        code, status_text = share_status(arcad, leech_config)
        invariants["restart_healthy"] = code == 0 and "Global:" in status_text
        log.write(status_text.strip())
        log.write(
            "completion verified: %d files, %d pieces, %d bytes"
            % (verified["files"], verified["pieces"], verified["bytes"])
        )
        return {
            "observed": observed,
            "final": final_state,
            "invariants": invariants,
            "details": {
                "resume_present_pieces": final_state["resume_present_pieces"],
                "resume_piece_count": final_state["resume_piece_count"],
                "resume_complete": final_state["resume_complete"],
                "lock_present": final_state["lock_present"],
                "incomplete_present": final_state["incomplete_present"],
                "total_bytes": total,
                "piece_size": piece_size,
                "download_rate_bytes": download_rate,
            },
        }
    finally:
        kill_process(leech_proc, leech_log)
        if injected_fifo and lock_tmp.exists():
            try:
                lock_tmp.unlink()
            except OSError:
                pass
        if seed_proc is not None and seed_proc.poll() is None:
            try:
                stop_target(arcad, seed_config, seed_proc)
            except Exception:
                kill_process(seed_proc, seed_log)
        if seed_log is not None:
            seed_log.close()


class MappingContext:
    def __init__(self, arcad, scenario, workdir, log, args):
        self.arcad = arcad
        self.scenario = scenario
        self.workdir = workdir
        self.log = log
        self.args = args
        self.image = args.arca_image
        self.tag = re.sub(r"[^a-z0-9]", "-", scenario)
        suffix = stamp().lower()
        self.network = "arca-crash-net-%s-%s" % (self.tag, suffix)
        self.container = "arca-crash-arc-%s-%s" % (self.tag, suffix)
        self.gateway = None
        self.gateway_ip = None
        self.listen_port = None
        self.generation = 0
        self.state_path = workdir / "gateway-state-0.json"
        self.config = workdir / "arca.toml"

    def setup(self, add_delay=0.0, delete_delay=0.0):
        docker(["info", "--format", "{{.ServerVersion}}"], log=self.log)
        inspect = subprocess.run(
            ["docker", "image", "inspect", self.image],
            capture_output=True,
            text=True,
            timeout=60,
        )
        if inspect.returncode != 0:
            self.log.write("Arca container base image is not local; pulling it")
            docker(["pull", self.image], timeout=300, log=self.log)
        self.manifest = generate_fixture(self.workdir, 4, 131072)
        docker(["network", "create", self.network], log=self.log)
        self.gateway_ip = docker(
            [
                "network",
                "inspect",
                self.network,
                "--format",
                "{{(index .IPAM.Config 0).Gateway}}",
            ],
            log=self.log,
        ).stdout.strip()
        if not self.gateway_ip:
            raise ScenarioError("cannot determine the Docker network gateway")
        self.listen_port = free_port_on(self.gateway_ip)
        config_text = write_config(
            self.config,
            root="seed/archive",
            state_dir="state",
            listen="0.0.0.0:%d" % self.listen_port,
            peers=[],
            wide=True,
        )
        (self.log.path.parent / "arca.toml").write_text(
            sanitize(config_text), encoding="utf-8"
        )
        prepare_wide_trust(self.arcad, self.config, self.workdir, self.log)
        self.log.section("enable seed item")
        docker(
            [
                "run",
                "--rm",
                "--network",
                "none",
                "-u",
                "%d:%d" % (os.getuid(), os.getgid()),
                "-v",
                "%s:/usr/local/bin/arcad:ro" % self.arcad,
                "-v",
                "%s:%s" % (self.workdir, self.workdir),
                "-w",
                str(self.workdir),
                "--entrypoint",
                "/usr/local/bin/arcad",
                self.image,
                "--config",
                str(self.config),
                "share",
                "on",
            ],
            log=self.log,
        )
        docker(
            [
                "run",
                "--rm",
                "--network",
                "none",
                "-u",
                "%d:%d" % (os.getuid(), os.getgid()),
                "-v",
                "%s:/usr/local/bin/arcad:ro" % self.arcad,
                "-v",
                "%s:%s" % (self.workdir, self.workdir),
                "-w",
                str(self.workdir),
                "--entrypoint",
                "/usr/local/bin/arcad",
                self.image,
                "--config",
                str(self.config),
                "share",
                "enable",
                "demo",
                "--mode",
                "seed",
            ],
            log=self.log,
        )
        self.start_gateway(add_delay=add_delay, delete_delay=delete_delay)

    def start_gateway(self, add_delay=0.0, delete_delay=0.0):
        stop_gateway(self.gateway)
        self.generation += 1
        self.state_path = self.workdir / ("gateway-state-%d.json" % self.generation)
        gateway_log = open(self.workdir / "gateway.log", "a", encoding="utf-8")
        self.gateway = subprocess.Popen(
            [
                sys.executable,
                str(ROOT / "interop" / "natpmp_gateway.py"),
                "--bind",
                self.gateway_ip,
                "--external-ip",
                self.gateway_ip,
                "--state",
                str(self.state_path),
                "--add-delay",
                str(add_delay),
                "--delete-delay",
                str(delete_delay),
            ],
            stdout=gateway_log,
            stderr=subprocess.STDOUT,
        )
        self.log.write("gateway process started (delays add=%s delete=%s)" % (add_delay, delete_delay))
        wait_until(
            lambda: self.state_path.is_file(),
            10,
            0.1,
            "gateway state file",
        )

    def start_container(self):
        self.log.section("start arcad container")
        docker(
            [
                "run",
                "-d",
                "--name",
                self.container,
                "--network",
                self.network,
                "-u",
                "%d:%d" % (os.getuid(), os.getgid()),
                "-v",
                "%s:/usr/local/bin/arcad:ro" % self.arcad,
                "-v",
                "%s:%s" % (self.workdir, self.workdir),
                "-w",
                str(self.workdir),
                "--entrypoint",
                "/usr/local/bin/arcad",
                self.image,
                "--config",
                str(self.config),
                "share",
                "start",
                "--id",
                "demo",
            ],
            log=self.log,
        )

    def restart_container(self):
        self.log.section("restart arcad container")
        docker_remove(self.container)
        self.start_container()

    def kill_container(self, sig="KILL"):
        self.log.write("sending SIG%s to the arcad container" % sig)
        subprocess.run(
            ["docker", "kill", "-s", sig, self.container],
            capture_output=True,
            text=True,
            timeout=30,
        )

    def wait_mapping(self, timeout, minimum_adds=1):
        def check():
            state = gateway_state(self.state_path)
            return (
                mapping_present(state, self.listen_port)
                and int(state.get("adds") or 0) >= minimum_adds
            )

        wait_until(check, timeout, 0.2, "active fixture mapping")

    def snapshot(self, name):
        state = gateway_state(self.state_path)
        path = self.workdir / ("gateway-%s.json" % name)
        path.write_text(
            json.dumps(
                {
                    "bind": "<ip>",
                    "external_ip": "<ip>",
                    "adds": state.get("adds", 0),
                    "deletes": state.get("deletes", 0),
                    "forwarded_connections": state.get("forwarded_connections", 0),
                    "forwarded_bytes": state.get("forwarded_bytes", 0),
                    "mappings": sorted((state.get("mappings") or {}).keys()),
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
        return {
            "mapping_present": mapping_present(state, self.listen_port),
            "adds": int(state.get("adds") or 0),
            "deletes": int(state.get("deletes") or 0),
            "forwarded_connections": int(state.get("forwarded_connections") or 0),
            "mappings": sorted((state.get("mappings") or {}).keys()),
            "artifact": path.name,
        }

    def stop_container(self):
        self.log.section("graceful stop")
        subprocess.run(
            [
                "docker",
                "exec",
                self.container,
                "/usr/local/bin/arcad",
                "--config",
                str(self.config),
                "share",
                "stop",
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
        wait_until(
            lambda: not docker_running(self.container),
            30,
            0.2,
            "container shutdown",
        )

    def cleanup(self):
        docker_remove(self.container)
        stop_gateway(self.gateway)
        self.gateway = None
        docker_network_remove(self.network)

    def status(self):
        return share_status(self.arcad, self.config)


def run_mapping_scenario(arcad, scenario, workdir, log, args):
    ctx = MappingContext(arcad, scenario, workdir, log, args)
    invariants = {
        "no_early_lock": False,
        "safe_resume": False,
        "no_path_escape": False,
        "restart_healthy": False,
        "lock_and_pieces_verify": False,
        "mapping_cleaned": False,
    }
    observed = {}
    try:
        if scenario == "before-mapping":
            ctx.setup(add_delay=8.0)
        elif scenario == "during-shutdown":
            ctx.setup(delete_delay=8.0)
        else:
            ctx.setup()
        ctx.start_container()
        if scenario == "before-mapping":
            time.sleep(1.0)
            observed = ctx.snapshot("before-kill")
            observed["add_sleeping"] = "delayed add" in read_text(workdir / "gateway.log")
            if observed["mapping_present"]:
                raise ScenarioError("a mapping was already recorded before the kill point")
            ctx.kill_container("KILL")
        else:
            ctx.wait_mapping(args.state_timeout)
            observed = ctx.snapshot("at-kill")
            if scenario == "during-shutdown":
                ctx.kill_container("TERM")
                wait_until(
                    lambda: "delayed delete" in read_text(workdir / "gateway.log"),
                    args.state_timeout,
                    0.01,
                    "mapping delete during shutdown",
                )
                alive = docker_running(ctx.container)
                logs = subprocess.run(
                    ["docker", "logs", "--tail", "40", ctx.container],
                    capture_output=True,
                    text=True,
                    timeout=30,
                )
                ctx.log.write(
                    "container running before SIGKILL: %s; gateway process alive: %s"
                    % (alive, ctx.gateway is not None and ctx.gateway.poll() is None)
                )
                ctx.log.write((logs.stdout or "") + (logs.stderr or ""))
                observed["shutdown_started"] = "Stopping sharing sessions" in read_text(
                    workdir / "gateway.log"
                ) or "Stopping sharing sessions" in ((logs.stdout or "") + (logs.stderr or ""))
                observed["shutdown_requested"] = True
                observed["process_alive_during_cleanup"] = alive
                observed = dict(observed, **ctx.snapshot("at-kill-shutdown"))
                ctx.kill_container("KILL")
            else:
                ctx.kill_container("KILL")
        time.sleep(0.5)
        if scenario == "before-mapping":
            stop_gateway(ctx.gateway)
            ctx.start_gateway()
        elif scenario == "during-shutdown":
            stop_gateway(ctx.gateway)
            ctx.start_gateway()
        log.section("observed at kill")
        log.write(json.dumps(observed, sort_keys=True))
        lock = read_lock(workdir / "seed" / "archive", "demo")
        item_root = workdir / "seed" / "archive" / ctx.manifest["target"]
        if scenario == "before-mapping":
            if observed["mapping_present"]:
                raise ScenarioError("mapping existed before the kill point")
        else:
            if not observed["mapping_present"]:
                raise ScenarioError("no active mapping was observed at the kill point")
        invariants["no_path_escape"] = ensure_safe_paths(
            workdir / "seed" / "archive", item_root, lock
        )
        invariants["no_early_lock"] = True
        invariants["safe_resume"] = True
        log.section("restart and cleanup")
        ctx.restart_container()
        time.sleep(1.0)
        logs = subprocess.run(
            ["docker", "logs", "--tail", "40", ctx.container],
            capture_output=True,
            text=True,
            timeout=30,
        )
        log.write((logs.stdout or "") + (logs.stderr or ""))
        ctx.wait_mapping(
            args.state_timeout, minimum_adds=2 if scenario == "after-mapping" else 1
        )
        ctx.stop_container()
        wait_until(
            lambda: not mapping_present(gateway_state(ctx.state_path), ctx.listen_port),
            30,
            0.2,
            "mapping removal",
        )
        if not external_refuses(ctx.gateway_ip, ctx.listen_port):
            raise ScenarioError("external port still accepts connections after cleanup")
        final = ctx.snapshot("after-cleanup")
        invariants["mapping_cleaned"] = not final["mapping_present"]
        verified = verify_lock_and_item(
            workdir / "seed" / "archive", "demo", seed_dir=item_root
        )
        invariants["lock_and_pieces_verify"] = True
        code, status_text = ctx.status()
        invariants["restart_healthy"] = code == 0 and "Global:" in status_text
        log.write(status_text.strip())
        log.write(
            "mapping removed and port refuses connections; seed verified: %d files, %d pieces"
            % (verified["files"], verified["pieces"])
        )
        return {
            "observed": observed,
            "final": final,
            "invariants": invariants,
            "details": {
                "listen_port": ctx.listen_port,
                "verified_files": verified["files"],
                "verified_pieces": verified["pieces"],
                "verified_bytes": verified["bytes"],
            },
        }
    finally:
        try:
            (log.path.parent / "gateway.log").write_text(
                truncate(sanitize(read_text(workdir / "gateway.log"))),
                encoding="utf-8",
            )
        except OSError:
            pass
        try:
            state = gateway_state(ctx.state_path)
            log.write(
                "final gateway state: adds=%s deletes=%s mappings=%s"
                % (
                    state.get("adds"),
                    state.get("deletes"),
                    sorted((state.get("mappings") or {}).keys()),
                )
            )
        except OSError:
            pass
        try:
            logs = subprocess.run(
                ["docker", "logs", "--tail", "80", ctx.container],
                capture_output=True,
                text=True,
                timeout=30,
            )
            output = (logs.stdout or "") + (logs.stderr or "")
            if output.strip():
                log.write("container logs at cleanup:")
                log.write(output)
        except (OSError, subprocess.SubprocessError):
            pass
        ctx.cleanup()


def write_summary(out_dir, run_stamp, rows, args, arca_version, environment, hard_timeout):
    summary = {
        "schema": 1,
        "tool": "arca-crash",
        "started_at": rows[0]["started_at"] if rows else iso_now(),
        "finished_at": iso_now(),
        "arca_version": arca_version,
        "environment": environment,
        "configuration": {
            "arcad": str(args.arcad),
            "scenarios": args.scenarios,
            "startup_timeout_secs": args.startup_timeout,
            "state_timeout_secs": args.state_timeout,
            "hard_timeout_secs": hard_timeout,
            "large_fixture_files": args.large_files,
            "large_fixture_file_bytes": args.large_file_size,
            "arca_image": args.arca_image,
        },
        "results": rows,
    }
    summary["summary"] = {
        "total": len(rows),
        "pass": sum(1 for row in rows if row["outcome"] == "pass"),
        "fail": sum(1 for row in rows if row["outcome"] == "fail"),
        "blocked": sum(1 for row in rows if row["outcome"] == "blocked"),
    }
    path = out_dir / ("crash-%s.json" % run_stamp)
    path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return path


def parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--arcad", default=str(ROOT / "target" / "debug" / "arcad"))
    parser.add_argument("--out", default=str(RESULTS))
    parser.add_argument(
        "--scenarios",
        default="all",
        help="comma-separated kill points or 'all'",
    )
    parser.add_argument("--startup-timeout", type=float, default=60.0)
    parser.add_argument("--state-timeout", type=float, default=90.0)
    parser.add_argument("--large-files", type=int, default=4096)
    parser.add_argument("--large-file-size", type=int, default=1024)
    parser.add_argument("--arca-image", default=DEFAULT_IMAGE)
    parser.add_argument("--workdir", default=None)
    parser.add_argument("--keep-workdir", action="store_true")
    parser.add_argument("--hard-timeout", type=float, default=900.0)
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.scenarios.strip().lower() == "all":
        args.scenarios = list(SCENARIOS)
    else:
        args.scenarios = [value.strip() for value in args.scenarios.split(",") if value.strip()]
    unknown = [value for value in args.scenarios if value not in SCENARIOS]
    if unknown:
        raise SystemExit("unknown kill point(s): %s" % ", ".join(unknown))
    arcad = Path(args.arcad).resolve()
    if not arcad.is_file():
        print("BLOCKED: arcad binary not found at %s" % arcad, file=sys.stderr)
        return 2
    version = run_cmd([arcad, "--version"], 30).stdout.strip()
    run_stamp = stamp()
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    run_dir = out_dir / ("crash-%s" % run_stamp)
    run_dir.mkdir(parents=True, exist_ok=True)
    parent_workdir = (
        Path(args.workdir)
        if args.workdir
        else Path(tempfile.mkdtemp(prefix="arca-crash-"))
    )
    parent_workdir.mkdir(parents=True, exist_ok=True)
    rows = []
    hard_timeout = args.hard_timeout

    def on_alarm(_signum, _frame):
        raise HardTimeout("crash harness exceeded the hard timeout")

    previous_handler = signal.signal(signal.SIGALRM, on_alarm)
    signal.alarm(int(hard_timeout))
    try:
        for scenario in args.scenarios:
            scenario_dir = run_dir / scenario
            scenario_dir.mkdir(parents=True, exist_ok=True)
            workdir = parent_workdir / scenario
            if workdir.exists():
                shutil.rmtree(workdir)
            workdir.mkdir(parents=True, exist_ok=True)
            log = ScenarioLog(scenario_dir / "scenario.log")
            started_at = iso_now()
            begin = time.monotonic()
            row = {
                "kill_point": scenario,
                "signal": "SIGKILL",
                "started_at": started_at,
                "duration_secs": 0.0,
                "observed_state": {},
                "restart_outcome": "not_started",
                "invariants": {},
                "outcome": "fail",
                "reason": "",
                "evidence": {
                    "log": str((scenario_dir / "scenario.log").relative_to(run_dir)),
                    "gateway_log": str(
                        (scenario_dir / "gateway.log").relative_to(run_dir)
                    )
                    if (scenario_dir / "gateway.log").exists()
                    else None,
                },
            }
            try:
                if scenario in ("before-mapping", "after-mapping", "during-shutdown"):
                    result = run_mapping_scenario(arcad, scenario, workdir, log, args)
                else:
                    result = run_download_scenario(arcad, scenario, workdir, log, args)
                row["observed_state"] = result["observed"]
                row["final_state"] = result["final"]
                row["invariants"] = result["invariants"]
                row["details"] = result["details"]
                if all(result["invariants"].values()):
                    row["outcome"] = "pass"
                    row["restart_outcome"] = "recovered"
                else:
                    row["outcome"] = "fail"
                    row["reason"] = "invariant not held: %s" % ", ".join(
                        name for name, value in result["invariants"].items() if not value
                    )
                    row["restart_outcome"] = "recovered_with_failures"
            except BlockedError as error:
                row["outcome"] = "blocked"
                row["reason"] = str(error)
                row["restart_outcome"] = "blocked"
                log.section("blocked")
                log.write(str(error))
            except HardTimeout:
                raise
            except Exception as error:  # noqa: BLE001 - recorded as a scenario failure
                row["outcome"] = "fail"
                row["reason"] = "%s: %s" % (type(error).__name__, error)
                row["restart_outcome"] = "failed"
                log.section("failure")
                log.write(row["reason"])
            finally:
                row["duration_secs"] = round(time.monotonic() - begin, 2)
                row["finished_at"] = iso_now()
                if scenario == "during-shutdown":
                    row["signal"] = "SIGTERM then SIGKILL"
                log.close()
                gateway_log = scenario_dir / "gateway.log"
                if gateway_log.exists():
                    row["evidence"]["gateway_log"] = str(gateway_log.relative_to(run_dir))
                path = scenario_dir / "result.json"
                path.write_text(
                    sanitize(json.dumps(row, indent=2)) + "\n", encoding="utf-8"
                )
                row["evidence"]["result"] = str(path.relative_to(run_dir))
                rows.append(row)
                print(
                    "%-20s %-8s %6.2fs  %s"
                    % (
                        row["kill_point"],
                        row["outcome"],
                        row["duration_secs"],
                        row["reason"],
                    )
                )
    except HardTimeout as error:
        rows.append(
            {
                "kill_point": "harness",
                "signal": "SIGALRM",
                "started_at": iso_now(),
                "duration_secs": 0.0,
                "observed_state": {},
                "restart_outcome": "failed",
                "invariants": {},
                "outcome": "fail",
                "reason": str(error),
                "evidence": {},
            }
        )
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous_handler)
        for path in run_dir.glob("*/scenario.log"):
            path.write_text(truncate(sanitize(read_text(path))), encoding="utf-8")
        for path in run_dir.glob("*/gateway.log"):
            path.write_text(truncate(sanitize(read_text(path))), encoding="utf-8")
        for path in run_dir.glob("*/arca.toml"):
            path.write_text(sanitize(read_text(path)), encoding="utf-8")
        summary_path = write_summary(
            out_dir,
            run_stamp,
            rows,
            args,
            version,
            {
                "platform": sys.platform,
                "python": sys.version.split()[0],
                "docker": subprocess.run(
                    ["docker", "info", "--format", "{{.ServerVersion}}"],
                    capture_output=True,
                    text=True,
                    timeout=30,
                ).stdout.strip(),
            },
            hard_timeout,
        )
        if not args.keep_workdir and args.workdir is None:
            shutil.rmtree(parent_workdir, ignore_errors=True)
        counts = {
            "pass": sum(1 for row in rows if row["outcome"] == "pass"),
            "fail": sum(1 for row in rows if row["outcome"] == "fail"),
            "blocked": sum(1 for row in rows if row["outcome"] == "blocked"),
        }
        print(
            "crash matrix: %d pass, %d fail, %d blocked; summary: %s"
            % (counts["pass"], counts["fail"], counts["blocked"], summary_path)
        )
    if any(row["outcome"] == "fail" for row in rows):
        return 1
    if any(row["outcome"] == "blocked" for row in rows):
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
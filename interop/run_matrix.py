#!/usr/bin/env python3
"""Pinned external-client interoperability matrix driver (D16/D17/D24/D25).

Runs qBittorrent and Transmission against the local Arca binary for the 16
required cells, records one machine-readable result row per cell, and writes
bounded, sanitized evidence under interop/results/.
"""
import argparse
import atexit
import base64
import datetime
import hashlib
import json
import os
import re
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESULTS = ROOT / "interop" / "results"
LOG_LIMIT = 256 * 1024
ENCRYPTION = {"disable": 0, "prefer": 1, "require": 2}


def client_encryption(arca_mode):
    return 0 if arca_mode == "disable" else 1


class BlockedError(Exception):
    pass


class CellFailure(Exception):
    pass


class CellTimeout(Exception):
    pass


def iso_now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


def expiry_date(days=60):
    return (datetime.date.today() + datetime.timedelta(days=days)).isoformat()


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sanitize(text):
    text = re.sub(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "<ip>", text)
    text = re.sub(r"\b(?:[0-9a-fA-F]{0,4}:){2,7}[0-9a-fA-F]{0,4}\b", "<ipv6>", text)
    return text


def truncate(text):
    if len(text) > LOG_LIMIT:
        return text[:LOG_LIMIT] + "\n[truncated]\n"
    return text


def free_port():
    tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    tcp.bind(("127.0.0.1", 0))
    port = tcp.getsockname()[1]
    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        udp.bind(("127.0.0.1", port))
    except OSError:
        tcp.close()
        udp.close()
        return free_port()
    tcp.close()
    udp.close()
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
            time.sleep(0.2)
    return False


class CellLog:
    def __init__(self, cell_dir):
        self.path = cell_dir / "cell.log"
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.handle = open(self.path, "w", encoding="utf-8")

    def write(self, text):
        self.handle.write(text)
        if not text.endswith("\n"):
            self.handle.write("\n")
        self.handle.flush()

    def section(self, title):
        self.write("")
        self.write("=== %s ===" % title)

    def close(self):
        self.handle.close()


def run_cmd(cmd, timeout, log=None, env=None, cwd=None, check=False):
    cmd = [str(part) for part in cmd]
    if log:
        log.write("$ " + " ".join(shlex.quote(part) for part in cmd))
    try:
        proc = subprocess.run(
            cmd, capture_output=True, text=True, timeout=timeout, env=env, cwd=cwd
        )
    except subprocess.TimeoutExpired:
        raise CellTimeout("command timed out after %ss: %s" % (timeout, cmd[0]))
    if log:
        if proc.stdout:
            log.write(proc.stdout.strip())
        if proc.stderr:
            log.write(proc.stderr.strip())
    if check and proc.returncode != 0:
        raise BlockedError(
            "command failed (%s): %s" % (proc.returncode, (proc.stderr or proc.stdout).strip())
        )
    return proc


def docker(args, timeout=120, log=None, check=True):
    proc = run_cmd(["docker"] + list(args), timeout, log=log)
    if check and proc.returncode != 0:
        message = (proc.stderr or proc.stdout).strip()
        blocked = any(
            marker in message.lower()
            for marker in (
                "cannot connect to the docker daemon",
                "no such image",
                "manifest unknown",
                "pull access denied",
                "port is already allocated",
                "address already in use",
            )
        )
        if blocked:
            raise BlockedError(message)
        raise CellFailure(message)
    return proc


def docker_rm(name):
    subprocess.run(
        ["docker", "rm", "-f", name], capture_output=True, text=True, timeout=60
    )


def docker_network_rm(name):
    subprocess.run(
        ["docker", "network", "rm", name], capture_output=True, text=True, timeout=60
    )


def sweep():
    containers = subprocess.run(
        ["docker", "ps", "-aq", "--filter", "name=arca-interop-"],
        capture_output=True,
        text=True,
        timeout=60,
    )
    ids = containers.stdout.split()
    if ids:
        subprocess.run(
            ["docker", "rm", "-f"] + ids, capture_output=True, text=True, timeout=120
        )
    networks = subprocess.run(
        ["docker", "network", "ls", "-q", "--filter", "name=arca-interop-"],
        capture_output=True,
        text=True,
        timeout=60,
    )
    net_ids = networks.stdout.split()
    if net_ids:
        subprocess.run(
            ["docker", "network", "rm"] + net_ids,
            capture_output=True,
            text=True,
            timeout=120,
        )


atexit.register(sweep)


def remove_if_running(proc):
    if proc is None:
        return
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)


def verify_tree(seed_dir, output_dir, log):
    seed_dir = Path(seed_dir)
    output_dir = Path(output_dir)
    for name in sorted(os.listdir(seed_dir)):
        source = seed_dir / name
        target = output_dir / name
        if not target.is_file():
            raise CellFailure("missing output file %s" % name)
        if sha256_file(source) != sha256_file(target):
            raise CellFailure("content mismatch for %s" % name)
    log.write("content verified: %s" % ", ".join(sorted(os.listdir(seed_dir))))


def gen_fixture(base, log):
    proc = run_cmd(
        [sys.executable, str(ROOT / "interop" / "gen_fixture.py"), str(base)],
        30,
        log=log,
    )
    if proc.returncode != 0:
        raise CellFailure("fixture generation failed")
    return proc.stdout.strip()


def write_arca_config(path, protocol, encryption, listen, peers, wide=False):
    lines = [
        "[[volumes]]",
        'id = "main"',
        'root = "archive"',
        "",
        "[sharing]",
        "enabled = true",
        'mode = "wide"' if wide else 'mode = "lan"',
        'protocol = "%s"' % protocol,
        'encryption = "%s"' % encryption,
        'listen = "%s"' % listen,
        "peers = [%s]" % ", ".join('"%s"' % peer for peer in peers),
        "max_sessions = 2",
        "max_connections = 16",
        "upload_slots = 4",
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
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text("\n".join(lines) + "\n", encoding="utf-8")


def prepare_wide_trust(arcad, config, base, log):
    seed_dir = Path(base) / "seed"
    private_key = seed_dir / "publisher.pkey"
    public_key = seed_dir / "publisher.spki"
    keys_file = seed_dir / "trust-keys.toml"
    log.section("prepare trusted fixture")
    commands = [
        (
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
        ),
        (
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
        ),
        (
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
        ),
    ]
    for cmd, timeout in commands:
        proc = run_cmd(cmd, timeout, log=log)
        if proc.returncode != 0:
            raise CellFailure(
                "trust fixture preparation failed: %s"
                % (proc.stderr or proc.stdout).strip()
            )


class ArcaProcess:
    def __init__(self, arcad, base, protocol, encryption, listen_port, peers, log):
        self.arcad = str(arcad)
        self.base = Path(base)
        self.protocol = protocol
        self.encryption = encryption
        self.listen_port = listen_port
        self.peers = peers
        self.log = log
        self.config = self.base / "seed" / "arca.toml"
        self.process = None

    def start(self, timeout=30):
        write_arca_config(
            self.config,
            self.protocol,
            self.encryption,
            "127.0.0.1:%d" % self.listen_port,
            self.peers,
        )
        run_cmd(
            [self.arcad, "--config", self.config, "share", "on"],
            30,
            log=self.log,
        )
        run_cmd(
            [self.arcad, "--config", self.config, "share", "enable", "demo", "--mode", "seed"],
            30,
            log=self.log,
        )
        log_path = self.base / "seed.log"
        self.handle = open(log_path, "w", encoding="utf-8")
        self.process = subprocess.Popen(
            [self.arcad, "--config", str(self.config), "share", "start", "--id", "demo"],
            stdout=self.handle,
            stderr=subprocess.STDOUT,
        )
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                break
            text = log_path.read_text(encoding="utf-8", errors="replace")
            if "Sharing foreground running" in text:
                time.sleep(0.4)
                return
            time.sleep(0.2)
        text = log_path.read_text(encoding="utf-8", errors="replace")
        raise CellFailure("Arca seed did not start: %s" % text.strip()[-500:])

    def stop(self):
        if self.process is None:
            return
        run_cmd(
            [self.arcad, "--config", self.config, "share", "stop"],
            15,
            log=self.log,
        )
        try:
            self.process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            remove_if_running(self.process)
        self.handle.close()
        self.process = None


class QbtClient:
    def __init__(self, image, base, protocol, encryption, log):
        self.image = image
        self.base = Path(base)
        self.protocol = protocol
        self.encryption = encryption
        self.log = log
        self.webui_port = free_port()
        self.peer_port = free_port()
        self.name = "arca-interop-qbt-" + base.name
        self.config_dir = self.base / "qbt-config"
        self.data_dir = self.base / "qbt-data"

    def start(self, timeout=90):
        config = (
            "[LegalNotice]\nAccepted=true\n\n"
            "[BitTorrent]\n"
            "Session\\DefaultSavePath=/downloads\n"
            "Session\\Port=%d\n"
            "Session\\TempPathEnabled=false\n"
            "Session\\QueueingSystemEnabled=false\n"
            "Session\\Encryption=%d\n"
            "Session\\DHTEnabled=false\n"
            "Session\\LSDEnabled=false\n\n"
            "[WebUI]\n"
            "Port=%d\n"
            "LocalHostAuth=false\n"
            "CSRFProtection=false\n"
            "HostHeaderValidation=false\n"
        ) % (
            self.peer_port,
            client_encryption(self.encryption),
            self.webui_port,
        )
        conf_path = self.config_dir / "qBittorrent" / "config" / "qBittorrent.conf"
        conf_path.parent.mkdir(parents=True, exist_ok=True)
        conf_path.write_text(config, encoding="utf-8")
        self.data_dir.mkdir(parents=True, exist_ok=True)
        docker_rm(self.name)
        docker(
            [
                "run",
                "-d",
                "--name",
                self.name,
                "--network",
                "host",
                "-v",
                "%s:/config" % self.config_dir,
                "-v",
                "%s:/downloads" % self.data_dir,
                "-e",
                "QBT_LEGAL_NOTICE=confirm",
                self.image,
            ],
            log=self.log,
        )
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                self.call("/api/v2/app/version")
                return
            except (urllib.error.URLError, OSError, ValueError):
                time.sleep(1)
        raise CellFailure("qBittorrent Web API did not start")

    def call(self, path, data=None, form=None):
        url = "http://127.0.0.1:%d%s" % (self.webui_port, path)
        if form is not None:
            args = ["curl", "-fsS", "-X", "POST", url]
            for key, value in form:
                args.extend(["-F", "%s=%s" % (key, value)])
            proc = subprocess.run(args, capture_output=True, text=True, timeout=30)
            if proc.returncode != 0:
                raise OSError(proc.stderr.strip())
            return proc.stdout
        if data is not None:
            request = urllib.request.Request(
                url, data=urllib.parse.urlencode(data).encode()
            )
        else:
            request = urllib.request.Request(url)
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.read().decode()

    def version(self):
        return self.call("/api/v2/app/version").strip()

    def add_torrent(self, torrent_path, savepath):
        self.call(
            "/api/v2/torrents/add",
            form=[
                ("torrents", "@" + str(torrent_path)),
                ("savepath", savepath),
                ("paused", "false"),
                ("autoTMM", "false"),
            ],
        )

    def add_magnet(self, info_hash, savepath):
        self.call(
            "/api/v2/torrents/add",
            form=[
                ("urls", "magnet:?xt=urn:btih:" + info_hash),
                ("savepath", savepath),
                ("paused", "false"),
                ("autoTMM", "false"),
            ],
        )

    def add_peer(self, peer):
        self.call(
            "/api/v2/torrents/addPeers",
            data={"hashes": self.info_hash, "peers": peer},
        )

    def progress(self):
        data = json.loads(
            self.call("/api/v2/torrents/info?hashes=" + self.info_hash)
        )
        if not data:
            return None
        return data[0].get("progress")

    def wait_progress(self, timeout):
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            last = self.progress()
            if last == 1:
                return
            time.sleep(1)
        raise CellFailure("qBittorrent did not complete the transfer (last progress %s)" % last)

    def stop(self):
        docker_rm(self.name)


class TrRpc:
    def __init__(self, port):
        self.url = "http://127.0.0.1:%d/transmission/rpc" % port
        self.sid = None

    def call(self, method, arguments=None):
        payload = json.dumps({"method": method, "arguments": arguments or {}}).encode()
        for _ in range(2):
            headers = {"Content-Type": "application/json"}
            if self.sid:
                headers["X-Transmission-Session-Id"] = self.sid
            request = urllib.request.Request(self.url, data=payload, headers=headers)
            try:
                with urllib.request.urlopen(request, timeout=30) as response:
                    return json.loads(response.read().decode())
            except urllib.error.HTTPError as error:
                if error.code == 409:
                    self.sid = error.headers.get("X-Transmission-Session-Id")
                    continue
                raise
        raise OSError("Transmission RPC session negotiation failed")


class TransmissionClient:
    def __init__(self, image, base, protocol, encryption, log):
        self.image = image
        self.base = Path(base)
        self.protocol = protocol
        self.encryption = encryption
        self.log = log
        self.rpc_port = free_port()
        self.peer_port = free_port()
        self.name = "arca-interop-tr-" + base.name
        self.network = "arca-interop-net-" + base.name
        self.config_dir = self.base / "tr-config"
        self.data_dir = self.base / "tr-downloads"
        self.rpc = TrRpc(self.rpc_port)
        self.container_ip = None
        self.info_hash = None

    def start(self, timeout=90):
        docker_network_rm(self.network)
        docker(["network", "create", self.network], log=self.log)
        settings = {
            "dht-enabled": False,
            "lpd-enabled": False,
            "pex-enabled": False,
            "encryption": client_encryption(self.encryption),
            "utp-enabled": True,
            "port-forwarding-enabled": False,
            "rpc-authentication-required": False,
            "rpc-bind-address": "0.0.0.0",
            "rpc-enabled": True,
            "rpc-host-whitelist-enabled": False,
            "rpc-port": self.rpc_port,
            "rpc-whitelist-enabled": False,
            "download-dir": "/downloads",
            "incomplete-dir-enabled": False,
            "peer-port": self.peer_port,
            "peer-port-random-on-start": False,
            "rename-partial-files": False,
            "start-added-torrents": True,
            "queueing-enabled": False,
        }
        self.config_dir.mkdir(parents=True, exist_ok=True)
        self.data_dir.mkdir(parents=True, exist_ok=True)
        (self.config_dir / "settings.json").write_text(
            json.dumps(settings, indent=2) + "\n", encoding="utf-8"
        )
        docker_rm(self.name)
        docker(
            [
                "run",
                "-d",
                "--name",
                self.name,
                "--network",
                self.network,
                "-p",
                "127.0.0.1:%d:%d" % (self.rpc_port, self.rpc_port),
                "-v",
                "%s:/config" % self.config_dir,
                "-v",
                "%s:/downloads" % self.data_dir,
                "-e",
                "PUID=%d" % os.getuid(),
                "-e",
                "PGID=%d" % os.getgid(),
                "-e",
                "TZ=UTC",
                self.image,
            ],
            log=self.log,
        )
        self.container_ip = docker(
            [
                "inspect",
                "-f",
                "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
                self.name,
            ],
            log=self.log,
        ).stdout.strip()
        if not self.container_ip:
            raise CellFailure("Transmission container has no network address")
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                self.rpc.call("session-get")
                return
            except (urllib.error.URLError, OSError, ValueError):
                time.sleep(1)
        raise CellFailure("Transmission RPC did not start")

    def version(self):
        return self.rpc.call("session-get")["arguments"]["version"]

    def add_metainfo(self, torrent_bytes):
        return self.rpc.call(
            "torrent-add",
            {
                "metainfo": base64.b64encode(torrent_bytes).decode(),
                "download-dir": "/downloads",
                "paused": False,
            },
        )

    def add_magnet(self, info_hash):
        return self.rpc.call(
            "torrent-add",
            {
                "filename": "magnet:?xt=urn:btih:" + info_hash,
                "download-dir": "/downloads",
                "paused": False,
            },
        )

    def torrent(self):
        data = self.rpc.call(
            "torrent-get",
            {
                "fields": [
                    "hashString",
                    "name",
                    "percentDone",
                    "metadataPercentComplete",
                    "peersConnected",
                ]
            },
        )
        torrents = data["arguments"]["torrents"]
        if not torrents:
            return None
        if self.info_hash:
            for torrent in torrents:
                if torrent.get("hashString") == self.info_hash:
                    return torrent
        return torrents[0]

    def wait_progress(self, timeout, require_metadata):
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            last = self.torrent()
            if last is not None:
                if require_metadata and last.get("metadataPercentComplete") != 1:
                    time.sleep(1)
                    continue
                if last.get("percentDone") == 1:
                    return
            time.sleep(1)
        raise CellFailure("Transmission did not complete the transfer (last %s)" % last)

    def stop(self):
        docker_rm(self.name)
        docker_network_rm(self.network)


def make_announce_torrent(torrent_path, announce_url):
    data = Path(torrent_path).read_bytes()
    if not data.startswith(b"d"):
        raise CellFailure("unexpected torrent encoding")
    url = announce_url.encode()
    entry = b"8:announce" + str(len(url)).encode() + b":" + url
    return b"d" + entry + data[1:]


class Runner:
    def __init__(self, manifest, arcad, out_dir, log):
        self.manifest = manifest
        self.arcad = Path(arcad).resolve()
        self.out_dir = Path(out_dir)
        self.log = log
        self.run_id = self.out_dir.name
        self.report = {
            "schema": 1,
            "started_at": iso_now(),
            "finished_at": None,
            "arca_version": None,
            "docker_version": None,
            "clients": {},
            "cells": [],
            "accepted_risks": [],
            "summary": {},
        }

    def preflight(self):
        if not self.arcad.is_file():
            raise BlockedError("arcad binary not found at %s" % self.arcad)
        proc = run_cmd([self.arcad, "--version"], 30, log=self.log)
        self.report["arca_version"] = proc.stdout.strip()
        docker_info = run_cmd(
            ["docker", "version", "--format", "{{.Server.Version}}"], 30, log=self.log
        )
        if docker_info.returncode != 0:
            raise BlockedError((docker_info.stderr or "Docker is not available").strip())
        self.report["docker_version"] = docker_info.stdout.strip()
        for key, client in self.manifest["clients"].items():
            entry = {
                "name": client["name"],
                "adapter": client["adapter"],
                "image": client["image"],
                "digest": client["image"].split("@", 1)[-1],
                "pinned_version": client["version"],
                "observed_version": None,
                "available": True,
                "blocked_reason": None,
            }
            inspect = run_cmd(
                ["docker", "image", "inspect", client["image"]], 60, log=self.log
            )
            if inspect.returncode != 0:
                pull = run_cmd(
                    ["docker", "pull", client["image"]],
                    self.manifest["defaults"].get("pull_timeout_secs", 300),
                    log=self.log,
                )
                if pull.returncode != 0:
                    entry["available"] = False
                    entry["blocked_reason"] = (
                        "cannot pull %s: %s"
                        % (client["image"], (pull.stderr or pull.stdout).strip())
                    )
            self.report["clients"][key] = entry

    def cell_dir(self, cell):
        path = self.out_dir / "cells" / cell["id"]
        path.mkdir(parents=True, exist_ok=True)
        return path

    def run_cell(self, cell):
        client_key = cell["client"]
        client = self.manifest["clients"][client_key]
        entry = self.report["clients"][client_key]
        base = self.cell_dir(cell)
        cell_log = CellLog(base)
        started = time.monotonic()
        observed_version = None
        try:
            if not entry["available"]:
                raise BlockedError(entry["blocked_reason"])
            if cell["feature"] == "transfer":
                observed_version = self.run_transfer(cell, client, base, cell_log)
            elif cell["feature"] == "metadata":
                observed_version = self.run_metadata(cell, client, base, cell_log)
            elif cell["feature"] == "nat":
                observed_version = self.run_nat(cell, client, base, cell_log)
            else:
                raise CellFailure("unknown feature %s" % cell["feature"])
            outcome = "pass"
            detail = "cell passed"
        except BlockedError as error:
            outcome = "blocked"
            detail = str(error)
        except CellTimeout as error:
            outcome = "fail"
            detail = "timeout: %s" % error
        except CellFailure as error:
            outcome = "fail"
            detail = str(error)
        except Exception as error:
            outcome = "fail"
            detail = "%s: %s" % (type(error).__name__, error)
        finally:
            cell_log.close()
        entry["observed_version"] = observed_version or entry["observed_version"]
        self.sanitize_cell(base, client["image"] if entry["available"] else None)
        row = {
            "cell_id": cell["id"],
            "client": client_key,
            "client_name": client["name"],
            "image": client["image"],
            "digest": entry["digest"],
            "pinned_version": client["version"],
            "client_version": observed_version or entry["observed_version"],
            "arca_version": self.report["arca_version"],
            "transport": cell["transport"],
            "encryption": cell["encryption"],
            "feature": cell["feature"],
            "required": cell.get("required", True),
            "outcome": outcome,
            "duration_secs": round(time.monotonic() - started, 1),
            "evidence": str(base.relative_to(self.out_dir)),
            "detail": detail,
        }
        self.report["cells"].append(row)
        self.log.write(
            "%-40s %-7s %5.1fs %s"
            % (cell["id"], outcome, row["duration_secs"], detail)
        )
        self.write_report()
        return row

    def run_transfer(self, cell, client, base, log):
        log.section("fixture")
        info_hash = gen_fixture(base, log)
        log.write("info hash: " + info_hash)
        listen_port = free_port()
        adapter = client["adapter"]
        if adapter == "qbittorrent":
            qbt = QbtClient(
                client["image"], base, cell["transport"], cell["encryption"], log
            )
            qbt.start()
            qbt.info_hash = info_hash
            version = qbt.version()
            arca = ArcaProcess(
                self.arcad,
                base,
                cell["transport"],
                cell["encryption"],
                listen_port,
                [],
                log,
            )
            try:
                arca.start()
                log.section("client transfer")
                qbt.add_torrent(base / "demo.torrent", "/downloads/a")
                qbt.add_peer("127.0.0.1:%d" % listen_port)
                qbt.wait_progress(
                    self.manifest["defaults"].get("transfer_timeout_secs", 120)
                )
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    base / "qbt-data" / "a" / "demo",
                    log,
                )
            finally:
                arca.stop()
                qbt.stop()
            return version
        if adapter == "transmission":
            tr = TransmissionClient(
                client["image"], base, cell["transport"], cell["encryption"], log
            )
            tr.start()
            tr.info_hash = info_hash
            version = tr.version()
            tr.add_metainfo((base / "demo.torrent").read_bytes())
            arca = ArcaProcess(
                self.arcad,
                base,
                cell["transport"],
                cell["encryption"],
                listen_port,
                ["%s:%d" % (tr.container_ip, tr.peer_port)],
                log,
            )
            try:
                arca.start()
                log.section("client transfer")
                tr.wait_progress(
                    self.manifest["defaults"].get("transfer_timeout_secs", 120),
                    require_metadata=False,
                )
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    base / "tr-downloads" / "demo",
                    log,
                )
            finally:
                arca.stop()
                tr.stop()
            return version
        raise CellFailure("unknown client adapter %s" % adapter)

    def run_metadata(self, cell, client, base, log):
        log.section("fixture")
        info_hash = gen_fixture(base, log)
        log.write("info hash: " + info_hash)
        listen_port = free_port()
        adapter = client["adapter"]
        if adapter == "qbittorrent":
            qbt = QbtClient(
                client["image"], base, cell["transport"], cell["encryption"], log
            )
            qbt.start()
            qbt.info_hash = info_hash
            version = qbt.version()
            arca = ArcaProcess(
                self.arcad,
                base,
                cell["transport"],
                cell["encryption"],
                listen_port,
                [],
                log,
            )
            try:
                arca.start()
                log.section("client metadata")
                qbt.add_magnet(info_hash, "/downloads/a")
                qbt.add_peer("127.0.0.1:%d" % listen_port)
                qbt.wait_progress(
                    self.manifest["defaults"].get("metadata_timeout_secs", 180)
                )
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    base / "qbt-data" / "a" / "demo",
                    log,
                )
            finally:
                arca.stop()
                qbt.stop()
            return version
        if adapter == "transmission":
            tr = TransmissionClient(
                client["image"], base, cell["transport"], cell["encryption"], log
            )
            tr.start()
            tr.info_hash = info_hash
            version = tr.version()
            tr.add_magnet(info_hash)
            arca = ArcaProcess(
                self.arcad,
                base,
                cell["transport"],
                cell["encryption"],
                listen_port,
                ["%s:%d" % (tr.container_ip, tr.peer_port)],
                log,
            )
            try:
                arca.start()
                log.section("client metadata")
                tr.wait_progress(
                    self.manifest["defaults"].get("metadata_timeout_secs", 180),
                    require_metadata=True,
                )
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    base / "tr-downloads" / "demo",
                    log,
                )
            finally:
                arca.stop()
                tr.stop()
            return version
        raise CellFailure("unknown client adapter %s" % adapter)

    def run_nat(self, cell, client, base, log):
        log.section("fixture")
        info_hash = gen_fixture(base, log)
        log.write("info hash: " + info_hash)
        network = "arca-interop-nat-" + base.name
        arca_name = "arca-interop-arca-" + base.name
        client_name = "arca-interop-natclient-" + base.name
        gateway_proc = None
        tracker_proc = None
        arca_started = False
        docker_network_rm(network)
        docker(["network", "create", network], log=log)
        gateway_ip = docker(
            [
                "network",
                "inspect",
                network,
                "--format",
                "{{(index .IPAM.Config 0).Gateway}}",
            ],
            log=log,
        ).stdout.strip()
        subnet = docker(
            [
                "network",
                "inspect",
                network,
                "--format",
                "{{(index .IPAM.Config 0).Subnet}}",
            ],
            log=log,
        ).stdout.strip()
        if not gateway_ip:
            raise CellFailure("cannot determine the Docker network gateway")
        listen_port = free_port_on(gateway_ip)
        external_port = listen_port
        config = base / "seed" / "arca.toml"
        write_arca_config(
            config,
            cell["transport"],
            cell["encryption"],
            "0.0.0.0:%d" % listen_port,
            [],
            wide=True,
        )
        prepare_wide_trust(self.arcad, config, base, log)
        state_path = base / "gateway-state.json"
        gateway_proc = subprocess.Popen(
            [
                sys.executable,
                str(ROOT / "interop" / "natpmp_gateway.py"),
                "--bind",
                gateway_ip,
                "--external-ip",
                gateway_ip,
                "--state",
                str(state_path),
            ],
            stdout=open(base / "gateway.log", "w", encoding="utf-8"),
            stderr=subprocess.STDOUT,
        )
        time.sleep(1)
        arca_image = self.manifest["arca"]["base_image"]
        version = None
        try:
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
                    "%s:%s" % (base, base),
                    "-w",
                    str(base),
                    "--entrypoint",
                    "/usr/local/bin/arcad",
                    arca_image,
                    "--config",
                    str(config),
                    "share",
                    "on",
                ],
                log=log,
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
                    "%s:%s" % (base, base),
                    "-w",
                    str(base),
                    "--entrypoint",
                    "/usr/local/bin/arcad",
                    arca_image,
                    "--config",
                    str(config),
                    "share",
                    "enable",
                    "demo",
                    "--mode",
                    "seed",
                ],
                log=log,
            )
            docker(
                [
                    "run",
                    "-d",
                    "--name",
                    arca_name,
                    "--network",
                    network,
                    "-u",
                    "%d:%d" % (os.getuid(), os.getgid()),
                    "-v",
                    "%s:/usr/local/bin/arcad:ro" % self.arcad,
                    "-v",
                    "%s:%s" % (base, base),
                    "-w",
                    str(base),
                    "--entrypoint",
                    "/usr/local/bin/arcad",
                    arca_image,
                    "--config",
                    str(config),
                    "share",
                    "start",
                    "--id",
                    "demo",
                ],
                log=log,
            )
            arca_started = True
            self.wait_state(state_path, lambda state: str(listen_port) in state.get("mappings", {}), 40, log, "mapping was not created")
            log.write("mapping active for port %d" % listen_port)
            adapter = client["adapter"]
            data_dir = base / ("qbt-data" if adapter == "qbittorrent" else "tr-downloads")
            if adapter == "qbittorrent":
                version = self.run_nat_qbt(
                    client, base, network, gateway_ip, subnet, client_name,
                    listen_port, info_hash, cell["encryption"], cell["transport"], log,
                )
            elif adapter == "transmission":
                tracker_proc, torrent_bytes = self.start_nat_tracker(
                    base, gateway_ip, external_port
                )
                version = self.run_nat_transmission(
                    client, base, network, client_name, external_port,
                    torrent_bytes, info_hash, cell["encryption"], log,
                )
            else:
                raise CellFailure("unknown client adapter %s" % adapter)
            log.section("verify transfer")
            if adapter == "qbittorrent":
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    data_dir / "a" / "demo",
                    log,
                )
            else:
                verify_tree(
                    base / "seed" / "archive" / "01_modelli" / "demo",
                    data_dir / "demo",
                    log,
                )
            self.wait_state(
                state_path,
                lambda state: state.get("forwarded_connections", 0) > 0,
                20,
                log,
                "mapped endpoint was not used",
            )
            log.write("mapped endpoint forwarded at least one connection")
            log.section("cleanup")
            docker(
                [
                    "exec",
                    arca_name,
                    "/usr/local/bin/arcad",
                    "--config",
                    str(config),
                    "share",
                    "cleanup",
                    "--id",
                    "demo",
                ],
                log=log,
            )
            self.wait_state(
                state_path,
                lambda state: state.get("deletes", 0) > 0,
                20,
                log,
                "mapping delete was not observed",
            )
            self.wait_state(
                state_path,
                lambda state: str(listen_port) not in state.get("mappings", {}),
                20,
                log,
                "mapping still present after cleanup",
            )
            probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            probe.settimeout(2)
            try:
                probe.connect((gateway_ip, listen_port))
            except OSError:
                pass
            else:
                probe.close()
                raise CellFailure("mapped port still accepts connections after cleanup")
            probe.close()
            log.write("mapping removed and external port refuses connections")
            return version
        finally:
            if arca_started:
                run_cmd(
                    [
                        "docker",
                        "exec",
                        arca_name,
                        "/usr/local/bin/arcad",
                        "--config",
                        str(config),
                        "share",
                        "stop",
                    ],
                    15,
                    log=log,
                )
                for _ in range(100):
                    status = subprocess.run(
                        [
                            "docker",
                            "inspect",
                            "-f",
                            "{{.State.Running}}",
                            arca_name,
                        ],
                        capture_output=True,
                        text=True,
                        timeout=30,
                    )
                    if status.stdout.strip() == "false":
                        break
                    time.sleep(0.2)
            docker_rm(arca_name)
            docker_rm(client_name)
            docker_network_rm(network)
            if gateway_proc is not None:
                remove_if_running(gateway_proc)
            if tracker_proc is not None:
                remove_if_running(tracker_proc)

    def start_nat_tracker(self, base, gateway_ip, external_port):
        port = free_port()
        proc = subprocess.Popen(
            [
                sys.executable,
                str(ROOT / "interop" / "tracker_fixture.py"),
                "--bind",
                gateway_ip,
                "--port",
                str(port),
                "--peer-host",
                gateway_ip,
                "--peer-port",
                str(external_port),
            ],
            stdout=open(base / "tracker.log", "w", encoding="utf-8"),
            stderr=subprocess.STDOUT,
        )
        time.sleep(1)
        torrent = make_announce_torrent(
            base / "demo.torrent", "http://%s:%d/announce" % (gateway_ip, port)
        )
        return proc, torrent

    def run_nat_qbt(
        self, client, base, network, gateway_ip, subnet, name, port, info_hash,
        encryption, transport, log,
    ):
        webui = free_port()
        peer_port = free_port()
        config_dir = base / "qbt-config"
        data_dir = base / "qbt-data"
        config = (
            "[LegalNotice]\nAccepted=true\n\n"
            "[BitTorrent]\n"
            "Session\\DefaultSavePath=/downloads\n"
            "Session\\Port=%d\n"
            "Session\\TempPathEnabled=false\n"
            "Session\\QueueingSystemEnabled=false\n"
            "Session\\Encryption=%d\n"
            "Session\\DHTEnabled=false\n"
            "Session\\LSDEnabled=false\n\n"
            "[WebUI]\n"
            "Port=18080\n"
            "LocalHostAuth=false\n"
            "CSRFProtection=false\n"
            "HostHeaderValidation=false\n"
            "AuthSubnetWhitelist=%s\n"
            "AuthSubnetWhitelistEnabled=true\n"
        ) % (
            peer_port,
            client_encryption(encryption),
            subnet,
        )
        conf_path = config_dir / "qBittorrent" / "config" / "qBittorrent.conf"
        conf_path.parent.mkdir(parents=True, exist_ok=True)
        conf_path.write_text(config, encoding="utf-8")
        data_dir.mkdir(parents=True, exist_ok=True)
        docker(
            [
                "run",
                "-d",
                "--name",
                name,
                "--network",
                network,
                "-p",
                "127.0.0.1:%d:18080" % webui,
                "-v",
                "%s:/config" % config_dir,
                "-v",
                "%s:/downloads" % data_dir,
                "-e",
                "QBT_LEGAL_NOTICE=confirm",
                client["image"],
            ],
            log=log,
        )
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            try:
                urllib.request.urlopen(
                    "http://127.0.0.1:%d/api/v2/app/version" % webui, timeout=5
                ).read()
                break
            except (urllib.error.URLError, OSError):
                time.sleep(1)
        else:
            raise CellFailure("qBittorrent Web API did not start (NAT)")
        version = urllib.request.urlopen(
            "http://127.0.0.1:%d/api/v2/app/version" % webui, timeout=5
        ).read().decode().strip()
        curl = [
            "curl",
            "-fsS",
            "-X",
            "POST",
            "http://127.0.0.1:%d/api/v2/torrents/add" % webui,
            "-F",
            "torrents=@%s" % (base / "demo.torrent"),
            "-F",
            "savepath=/downloads/a",
            "-F",
            "paused=false",
            "-F",
            "autoTMM=false",
        ]
        subprocess.run(curl, capture_output=True, text=True, timeout=30)
        subprocess.run(
            [
                "curl",
                "-fsS",
                "-X",
                "POST",
                "http://127.0.0.1:%d/api/v2/torrents/addPeers" % webui,
                "--data-urlencode",
                "hashes=" + info_hash,
                "--data-urlencode",
                "peers=%s:%d" % (gateway_ip, port),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
        deadline = time.monotonic() + self.manifest["defaults"].get("nat_timeout_secs", 240)
        last = None
        while time.monotonic() < deadline:
            try:
                data = json.loads(
                    urllib.request.urlopen(
                        "http://127.0.0.1:%d/api/v2/torrents/info?hashes=%s"
                        % (webui, info_hash),
                        timeout=10,
                    ).read().decode()
                )
                last = data[0].get("progress") if data else None
            except (urllib.error.URLError, OSError, ValueError):
                last = None
            if last == 1:
                break
            time.sleep(1)
        else:
            raise CellFailure(
                "qBittorrent did not complete the transfer via the mapped endpoint (last %s)"
                % last
            )
        return version

    def run_nat_transmission(
        self, client, base, network, name, port, torrent_bytes, info_hash,
        encryption, log,
    ):
        rpc_port = free_port()
        peer_port = free_port()
        config_dir = base / "tr-config"
        data_dir = base / "tr-downloads"
        settings = {
            "dht-enabled": False,
            "lpd-enabled": False,
            "pex-enabled": False,
            "encryption": client_encryption(encryption),
            "utp-enabled": True,
            "port-forwarding-enabled": False,
            "rpc-authentication-required": False,
            "rpc-bind-address": "0.0.0.0",
            "rpc-enabled": True,
            "rpc-host-whitelist-enabled": False,
            "rpc-port": rpc_port,
            "rpc-whitelist-enabled": False,
            "download-dir": "/downloads",
            "incomplete-dir-enabled": False,
            "peer-port": peer_port,
            "peer-port-random-on-start": False,
            "rename-partial-files": False,
            "start-added-torrents": True,
            "queueing-enabled": False,
        }
        config_dir.mkdir(parents=True, exist_ok=True)
        data_dir.mkdir(parents=True, exist_ok=True)
        (config_dir / "settings.json").write_text(
            json.dumps(settings, indent=2) + "\n", encoding="utf-8"
        )
        docker(
            [
                "run",
                "-d",
                "--name",
                name,
                "--network",
                network,
                "-p",
                "127.0.0.1:%d:%d" % (rpc_port, rpc_port),
                "-v",
                "%s:/config" % config_dir,
                "-v",
                "%s:/downloads" % data_dir,
                "-e",
                "PUID=%d" % os.getuid(),
                "-e",
                "PGID=%d" % os.getgid(),
                "-e",
                "TZ=UTC",
                client["image"],
            ],
            log=log,
        )
        rpc = TrRpc(rpc_port)
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            try:
                rpc.call("session-get")
                break
            except (urllib.error.URLError, OSError, ValueError):
                time.sleep(1)
        else:
            raise CellFailure("Transmission RPC did not start (NAT)")
        version = rpc.call("session-get")["arguments"]["version"]
        rpc.call(
            "torrent-add",
            {
                "metainfo": base64.b64encode(torrent_bytes).decode(),
                "download-dir": "/downloads",
                "paused": False,
            },
        )
        deadline = time.monotonic() + self.manifest["defaults"].get("nat_timeout_secs", 240)
        last = None
        while time.monotonic() < deadline:
            try:
                torrents = rpc.call(
                    "torrent-get",
                    {"fields": ["hashString", "percentDone", "metadataPercentComplete"]},
                )["arguments"]["torrents"]
            except (urllib.error.URLError, OSError, ValueError):
                torrents = []
            last = None
            for torrent in torrents:
                if torrent.get("hashString") == info_hash:
                    last = torrent
                    break
            if last and last.get("percentDone") == 1:
                break
            time.sleep(1)
        else:
            raise CellFailure(
                "Transmission did not complete the transfer via the mapped endpoint (last %s)"
                % last
            )
        return version

    def wait_state(self, path, predicate, timeout, log, message):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                state = json.loads(Path(path).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                state = {}
            if predicate(state):
                return
            time.sleep(0.2)
        raise CellFailure(message)

    def make_cell_writable(self, base, image):
        if not image:
            return
        try:
            subprocess.run(
                [
                    "docker",
                    "run",
                    "--rm",
                    "-v",
                    "%s:/work" % base,
                    "--entrypoint",
                    "/bin/sh",
                    image,
                    "-c",
                    "chmod -R a+rwX /work",
                ],
                capture_output=True,
                text=True,
                timeout=120,
            )
        except (OSError, subprocess.SubprocessError):
            pass

    def sanitize_cell(self, base, image=None):
        base = Path(base)
        pruned = [
            base / relative
            for relative in (
                "qbt-data",
                "tr-downloads",
                "qbt-config/qBittorrent/data",
                "tr-config/torrents",
                "tr-config/resume",
                "seed/archive",
                "down/archive",
            )
        ]
        self.make_cell_writable(base, image)
        for path in pruned:
            shutil.rmtree(path, ignore_errors=True)
        sensitive = ("password", "secret", "token", "api-key", "apikey")
        for path in base.rglob("*"):
            if not path.is_file():
                continue
            if any(path.is_relative_to(root) for root in pruned):
                continue
            if path.suffix not in {".log", ".txt", ".conf", ".json", ".toml"}:
                continue
            if path.suffix == ".json":
                try:
                    data = json.loads(path.read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    continue
                if isinstance(data, dict):
                    for key in list(data):
                        if any(marker in key.lower() for marker in sensitive):
                            data.pop(key)
                try:
                    path.write_text(
                        truncate(sanitize(json.dumps(data, indent=2))) + "\n",
                        encoding="utf-8",
                    )
                except OSError:
                    continue
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                continue
            lines = [
                line
                for line in text.splitlines()
                if not any(marker in line.lower() for marker in sensitive)
            ]
            try:
                path.write_text(
                    truncate(sanitize("\n".join(lines))) + "\n", encoding="utf-8"
                )
            except OSError:
                continue

    def accepted_risks(self):
        risks = []
        for row in self.report["cells"]:
            if row["outcome"] == "pass":
                continue
            risks.append(
                {
                    "gate": "interop:%s" % row["cell_id"],
                    "owner_role": "release engineering",
                    "rationale": row["detail"],
                    "evidence": row["evidence"],
                    "expiry": expiry_date(60),
                }
            )
        return risks

    def finish(self):
        self.report["finished_at"] = iso_now()
        counts = {"pass": 0, "fail": 0, "blocked": 0}
        for row in self.report["cells"]:
            counts[row["outcome"]] = counts.get(row["outcome"], 0) + 1
        self.report["summary"] = counts
        self.report["accepted_risks"] = self.accepted_risks()
        self.write_report()
        return counts

    def write_report(self):
        self.out_dir.mkdir(parents=True, exist_ok=True)
        path = self.out_dir.parent / (self.out_dir.name + ".json")
        path.write_text(json.dumps(self.report, indent=2) + "\n", encoding="utf-8")


class TimeLimit:
    def __init__(self, seconds):
        self.seconds = seconds

    def __enter__(self):
        def handler(signum, frame):
            raise CellTimeout("cell exceeded %ss" % self.seconds)

        self.previous = signal.signal(signal.SIGALRM, handler)
        signal.setitimer(signal.ITIMER_REAL, self.seconds)
        return self

    def __exit__(self, exc_type, exc, tb):
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, self.previous)
        return False


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", default=str(ROOT / "interop" / "matrix.toml"))
    parser.add_argument("--arcad", default=str(ROOT / "target" / "debug" / "arcad"))
    parser.add_argument("--out", default=None)
    parser.add_argument("--client", default=None)
    parser.add_argument("--cell", default=None)
    parser.add_argument("--feature", default=None)
    args = parser.parse_args()
    manifest = tomllib.loads(Path(args.manifest).read_text(encoding="utf-8"))
    stamp = datetime.datetime.now().strftime("%Y%m%dT%H%M%SZ")
    out_dir = Path(args.out) if args.out else RESULTS / ("matrix-" + stamp)
    if out_dir.suffix == ".json":
        out_dir = out_dir.with_suffix("")
    out_dir = out_dir.resolve()
    RESULTS.mkdir(parents=True, exist_ok=True)
    out_dir.mkdir(parents=True, exist_ok=True)
    log = CellLog(out_dir)
    runner = Runner(manifest, args.arcad, out_dir, log)
    log.write("matrix run %s" % out_dir.name)
    try:
        runner.preflight()
    except BlockedError as error:
        log.write("BLOCKED: " + str(error))
        runner.report["finished_at"] = iso_now()
        runner.report["summary"] = {"pass": 0, "fail": 0, "blocked": len(manifest["cells"])}
        cells = []
        for cell in manifest["cells"]:
            client = manifest["clients"][cell["client"]]
            cells.append(
                {
                    "cell_id": cell["id"],
                    "client": cell["client"],
                    "client_name": client["name"],
                    "image": client["image"],
                    "digest": client["image"].split("@", 1)[-1],
                    "pinned_version": client["version"],
                    "client_version": None,
                    "arca_version": runner.report["arca_version"],
                    "transport": cell["transport"],
                    "encryption": cell["encryption"],
                    "feature": cell["feature"],
                    "required": cell.get("required", True),
                    "outcome": "blocked",
                    "duration_secs": 0,
                    "evidence": "cells/",
                    "detail": str(error),
                }
            )
        runner.report["cells"] = cells
        runner.report["accepted_risks"] = runner.accepted_risks()
        runner.write_report()
        log.close()
        return 2
    cells = manifest["cells"]
    if args.client:
        cells = [cell for cell in cells if cell["client"] == args.client]
    if args.feature:
        cells = [cell for cell in cells if cell["feature"] == args.feature]
    if args.cell:
        cells = [cell for cell in cells if cell["id"] == args.cell]
    if not cells:
        log.write("no cells selected")
        log.close()
        return 1
    for cell in cells:
        timeout = manifest["defaults"].get(
            "%s_timeout_secs" % cell["feature"], 180
        )
        try:
            with TimeLimit(timeout):
                runner.run_cell(cell)
        except CellTimeout as error:
            runner.report["cells"].append(
                {
                    "cell_id": cell["id"],
                    "client": cell["client"],
                    "client_name": manifest["clients"][cell["client"]]["name"],
                    "image": manifest["clients"][cell["client"]]["image"],
                    "digest": manifest["clients"][cell["client"]]["image"].split("@", 1)[-1],
                    "pinned_version": manifest["clients"][cell["client"]]["version"],
                    "client_version": None,
                    "arca_version": runner.report["arca_version"],
                    "transport": cell["transport"],
                    "encryption": cell["encryption"],
                    "feature": cell["feature"],
                    "required": cell.get("required", True),
                    "outcome": "fail",
                    "duration_secs": round(timeout, 1),
                    "evidence": "cells/" + cell["id"],
                    "detail": "timeout: %s" % error,
                }
            )
            runner.write_report()
    counts = runner.finish()
    log.write("summary: " + json.dumps(counts, sort_keys=True))
    log.close()
    if counts.get("fail", 0):
        return 1
    if counts.get("blocked", 0):
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
#!/usr/bin/env python3
"""Bounded soak/scale driver for the Arca sharing runtime (D18/D26).

Launches a real `arcad share start` process with many seeded items, drives real
plain-TCP peer connections and upload requests with a synthetic peer driver,
samples /proc for the target process, enforces ceilings and writes a JSON
summary plus a timeseries snapshot. Harness-only code; nothing here changes the
runtime or protocol.
"""
import argparse
import datetime
import json
import math
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent.parent
RESULTS = TOOLS / "results"
MIB = 1024 * 1024
LOG_LIMIT = 256 * 1024
CLOCK_TICKS = os.sysconf("SC_CLK_TCK")


class HardTimeout(Exception):
    pass


class BlockedError(Exception):
    pass


def iso_now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


def stamp():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def sanitize(text):
    def replace(match):
        value = match.group(0)
        return value if value.startswith("127.") else "<ip>"

    text = re.sub(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", replace, text)
    return re.sub(r"\b(?:[0-9a-fA-F]{0,4}:){2,7}[0-9a-fA-F]{0,4}\b", "<ipv6>", text)


def truncate(text):
    if len(text) > LOG_LIMIT:
        return text[:LOG_LIMIT] + "\n[truncated]\n"
    return text


def run(cmd, timeout, log=None, check=True):
    cmd = [str(part) for part in cmd]
    if log is not None:
        log.write("$ " + " ".join(cmd) + "\n")
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("command timed out after %ss: %s" % (timeout, cmd[0]))
    if log is not None:
        if proc.stdout:
            log.write(proc.stdout)
        if proc.stderr:
            log.write(proc.stderr)
    if check and proc.returncode != 0:
        raise RuntimeError(
            "command failed (%s): %s"
            % (proc.returncode, (proc.stderr or proc.stdout).strip())
        )
    return proc


def read_text(path):
    try:
        return Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def cpu_seconds(pid):
    text = read_text("/proc/%d/stat" % pid)
    if not text:
        return None
    end = text.rfind(")")
    if end < 0:
        return None
    fields = text[end + 2 :].split()
    if len(fields) < 13:
        return None
    utime = int(fields[11])
    stime = int(fields[12])
    return (utime + stime) / CLOCK_TICKS


def process_children(pid):
    children = set()
    task_dir = "/proc/%d/task" % pid
    try:
        tasks = os.listdir(task_dir)
    except OSError:
        return children
    for task in tasks:
        text = read_text(os.path.join(task_dir, task, "children"))
        for value in text.split():
            if value.isdigit():
                children.add(int(value))
    return children


def collect_pids(pid):
    seen = []
    queue = [pid]
    while queue:
        current = queue.pop()
        if current in seen:
            continue
        if not os.path.isdir("/proc/%d" % current):
            continue
        seen.append(current)
        queue.extend(process_children(current))
    return seen


def socket_inodes(pid):
    inodes = set()
    base = "/proc/%d/fd" % pid
    try:
        entries = os.listdir(base)
    except OSError:
        return inodes, 0
    for entry in entries:
        try:
            target = os.readlink(os.path.join(base, entry))
        except OSError:
            continue
        if target.startswith("socket:["):
            inodes.add(target[8:-1])
    return inodes, len(entries)


def socket_states(pid, inodes):
    established = 0
    listeners = 0
    if not inodes:
        return established, listeners
    for table in ("tcp", "tcp6"):
        text = read_text("/proc/%d/net/%s" % (pid, table))
        for line in text.splitlines()[1:]:
            parts = line.split()
            if len(parts) < 10:
                continue
            if parts[9] not in inodes:
                continue
            if parts[3] == "01":
                established += 1
            elif parts[3] == "0A":
                listeners += 1
    return established, listeners


def disk_bytes(path):
    total = 0
    for root, _dirs, files in os.walk(path):
        for name in files:
            try:
                total += os.stat(os.path.join(root, name)).st_size
            except OSError:
                pass
    return total


def sample_process(pid, workdir, driver):
    pids = collect_pids(pid)
    if not pids:
        return None
    rss_kib = 0
    fds = 0
    cpu = 0.0
    threads = 0
    sockets = set()
    for current in pids:
        status = read_text("/proc/%d/status" % current)
        for line in status.splitlines():
            if line.startswith("VmRSS:"):
                rss_kib += int(line.split()[1])
            elif line.startswith("Threads:"):
                threads += int(line.split()[1])
        inodes, count = socket_inodes(current)
        sockets.update(inodes)
        fds += count
        value = cpu_seconds(current)
        if value is not None:
            cpu += value
    established, listeners = socket_states(pid, sockets)
    return {
        "rss_bytes": rss_kib * 1024,
        "fds": fds,
        "threads": threads,
        "cpu_seconds": cpu,
        "established": established,
        "listeners": listeners,
        "disk_bytes": disk_bytes(workdir),
        "peer_active": driver.stats()["active_connections"],
        "peer_bytes": driver.stats()["bytes_received"],
        "peer_requests": driver.stats()["requests_sent"],
        "peer_pieces": driver.stats()["pieces_received"],
    }


def write_config(path, archive, peers, args):
    lines = [
        "[[volumes]]",
        'id = "main"',
        'root = "%s"' % archive,
        "",
        "[sharing]",
        "enabled = true",
        'mode = "lan"',
        'protocol = "tcp"',
        'encryption = "disable"',
        'listen = "127.0.0.1:0"',
        "peers = [%s]" % ", ".join('"%s"' % peer for peer in peers),
        "max_sessions = %d" % args.sessions,
        "max_connections = %d" % args.effective_max_connections,
        "upload_slots = %d" % args.effective_upload_slots,
        "download_rate_bytes = %d" % args.download_rate_bytes,
        "upload_rate_bytes = %d" % args.upload_rate_bytes,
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
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return "\n".join(lines) + "\n"


def count_started(text, sessions):
    started = re.findall(r"^\[started\] (\S+) \((\w+)\)$", text, re.MULTILINE)
    return started


def wait_for_text(path, marker, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        text = read_text(path)
        if marker in text:
            return text
        time.sleep(0.2)
    return read_text(path)


def stop_target(arcad, config, process, log):
    run([arcad, "--config", config, "share", "stop"], 20, log=log, check=False)
    try:
        process.wait(timeout=30)
    except subprocess.TimeoutExpired:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=10)


def analyze_growth(samples, warmup, duration):
    effective = [sample for sample in samples if sample["elapsed"] >= warmup]
    if len(effective) < 4:
        return {
            "ok": False,
            "bounded": False,
            "reason": "too few post-warmup samples",
            "samples": len(effective),
        }
    window = max(30.0, duration * 0.15)
    early = [sample for sample in effective if sample["elapsed"] <= warmup + window]
    late = [sample for sample in effective if sample["elapsed"] >= duration - window]
    if not early:
        early = effective[: max(1, len(effective) // 4)]
    if not late:
        late = effective[-max(1, len(effective) // 4):]

    def median(rows, key):
        return statistics.median([row[key] for row in rows])

    early_rss = median(early, "rss_bytes")
    late_rss = median(late, "rss_bytes")
    early_fds = median(early, "fds")
    late_fds = median(late, "fds")
    rss_limit = max(64 * MIB, early_rss * 0.5)
    fd_limit = max(128, early_fds * 0.5)
    rss_delta = late_rss - early_rss
    fd_delta = late_fds - early_fds
    rising = sum(
        1
        for previous, current in zip(effective, effective[1:])
        if current["rss_bytes"] >= previous["rss_bytes"]
    )
    fraction = rising / max(1, len(effective) - 1)
    bounded = rss_delta <= rss_limit and fd_delta <= fd_limit
    return {
        "ok": bounded,
        "bounded": bounded,
        "early_window_secs": window,
        "early_rss_bytes": int(early_rss),
        "late_rss_bytes": int(late_rss),
        "rss_delta_bytes": int(rss_delta),
        "rss_delta_limit_bytes": int(rss_limit),
        "early_fds": int(early_fds),
        "late_fds": int(late_fds),
        "fd_delta": int(fd_delta),
        "fd_delta_limit": int(fd_limit),
        "rss_rising_fraction": round(fraction, 3),
    }


def analyze_cpu(samples):
    peak = 0.0
    for previous, current in zip(samples, samples[1:]):
        delta_time = current["elapsed"] - previous["elapsed"]
        if delta_time <= 0:
            continue
        percent = (current["cpu_seconds"] - previous["cpu_seconds"]) / delta_time * 100.0
        peak = max(peak, percent)
    return peak


def build_summary(args, report, samples, failures, started, driver_stats):
    peak_rss = max((sample["rss_bytes"] for sample in samples), default=0)
    peak_fds = max((sample["fds"] for sample in samples), default=0)
    peak_threads = max((sample["threads"] for sample in samples), default=0)
    peak_established = max((sample["established"] for sample in samples), default=0)
    peak_listeners = max((sample["listeners"] for sample in samples), default=0)
    peak_disk = max((sample["disk_bytes"] for sample in samples), default=0)
    peak_cpu = analyze_cpu(samples)
    growth = analyze_growth(samples, args.warmup, args.duration)
    first_elapsed = samples[0]["elapsed"] if samples else 0.0
    last_elapsed = samples[-1]["elapsed"] if samples else 0.0
    span = max(0.001, last_elapsed - first_elapsed)
    observed_rate = (driver_stats.get("bytes_received", 0) - samples[0]["peer_bytes"]) / span if samples else 0.0
    target_peers = args.sessions * args.peer_ports

    ceilings = {
        "rss": {
            "ceiling_bytes": args.max_rss_mib * MIB,
            "peak_bytes": peak_rss,
            "ok": peak_rss <= args.max_rss_mib * MIB,
        },
        "fds": {"ceiling": args.max_fds, "peak": peak_fds, "ok": peak_fds <= args.max_fds},
        "cpu": {
            "ceiling_percent": args.max_cpu_percent,
            "peak_percent": round(peak_cpu, 2),
            "ok": peak_cpu <= args.max_cpu_percent,
        },
        "connections": {
            "target_peer_connections": target_peers,
            "ceiling_established": args.max_established,
            "peak_established": peak_established,
            "ok": peak_established <= args.max_established
            and peak_established >= max(1, target_peers // 2),
        },
        "sessions": {
            "expected": args.sessions,
            "started": len(started),
            "peak_listeners": peak_listeners,
            "ok": len(started) == args.sessions and peak_listeners <= args.sessions + 4,
        },
        "rate": {
            "configured_upload_bytes_per_sec": args.upload_rate_bytes,
            "configured_upload_bytes_per_sec_total": args.upload_rate_bytes * args.sessions,
            "observed_upload_bytes_per_sec": round(observed_rate, 1),
            "ok": observed_rate
            <= max(1.0, args.upload_rate_bytes * args.sessions * 1.5)
            and driver_stats.get("bytes_received", 0) > 0,
        },
        "disk": {
            "ceiling_bytes": args.max_disk_mib * MIB,
            "peak_bytes": peak_disk,
            "ok": peak_disk <= args.max_disk_mib * MIB,
        },
        "progress": {
            "bytes_received": driver_stats.get("bytes_received", 0),
            "pieces_received": driver_stats.get("pieces_received", 0),
            "requests_sent": driver_stats.get("requests_sent", 0),
            "max_in_flight_per_peer": args.max_in_flight,
            "ok": driver_stats.get("bytes_received", 0) > 0
            and driver_stats.get("pieces_received", 0) > 0
            and not report.get("hang", False),
        },
        "growth": growth,
    }
    for name, value in ceilings.items():
        if not value.get("ok", False):
            failures.append("ceiling not held: %s" % name)
    if not growth.get("bounded", False):
        failures.append("unbounded growth detected")

    return {
        "schema": 1,
        "tool": "arca-soak",
        "started_at": report.get("started_at"),
        "finished_at": iso_now(),
        "duration_secs": report.get("duration_secs", args.duration),
        "configuration": {
            "sessions": args.sessions,
            "target_peer_connections": target_peers,
            "peer_listener_ports": args.peer_ports,
            "peers": report.get("peers", []),
            "max_sessions": args.sessions,
            "max_connections": args.effective_max_connections,
            "upload_slots": args.effective_upload_slots,
            "download_rate_bytes": args.download_rate_bytes,
            "upload_rate_bytes": args.upload_rate_bytes,
            "protocol": "tcp",
            "encryption": "disable",
            "sample_interval_secs": args.sample_interval,
            "warmup_secs": args.warmup,
            "hang_window_secs": args.hang_window,
            "max_in_flight_per_peer": args.max_in_flight,
            "ceilings": {
                "rss_mib": args.max_rss_mib,
                "fds": args.max_fds,
                "cpu_percent": args.max_cpu_percent,
                "established": args.max_established,
                "disk_mib": args.max_disk_mib,
            },
        },
        "arca_version": report.get("arca_version"),
        "environment": report.get("environment"),
        "measurements": {
            "peak_rss_bytes": peak_rss,
            "peak_rss_mib": round(peak_rss / MIB, 2),
            "peak_fds": peak_fds,
            "peak_threads": peak_threads,
            "peak_cpu_percent": round(peak_cpu, 2),
            "peak_established_connections": peak_established,
            "peak_listener_sockets": peak_listeners,
            "peak_disk_bytes": peak_disk,
            "sessions_started": len(started),
            "sessions_expected": args.sessions,
            "peer_driver": driver_stats,
        },
        "ceilings": ceilings,
        "samples": len(samples),
        "verdict": "pass" if not failures else "fail",
        "failures": sorted(set(failures)),
        "accepted_risks": report.get("accepted_risks", []),
    }


def write_artifacts(out_dir, run_stamp, summary, samples, config_text, log_text):
    out_dir.mkdir(parents=True, exist_ok=True)
    summary_path = out_dir / ("soak-%s.json" % run_stamp)
    timeseries_path = out_dir / ("soak-%s.timeseries.json" % run_stamp)
    config_path = out_dir / ("soak-%s.config.toml" % run_stamp)
    log_path = out_dir / ("soak-%s.log" % run_stamp)
    summary["timeseries"] = timeseries_path.name
    summary["config_snapshot"] = config_path.name
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    timeseries_path.write_text(
        json.dumps(
            {
                "schema": 1,
                "run": run_stamp,
                "interval_secs": summary["configuration"]["sample_interval_secs"],
                "samples": samples,
            },
            indent=1,
        )
        + "\n",
        encoding="utf-8",
    )
    config_path.write_text(sanitize(config_text), encoding="utf-8")
    log_path.write_text(truncate(sanitize(log_text)), encoding="utf-8")
    return summary_path, timeseries_path, config_path, log_path


def parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--arcad", default=str(ROOT / "target" / "debug" / "arcad"))
    parser.add_argument("--duration", type=float, default=1800.0)
    parser.add_argument("--peers", type=int, default=128)
    parser.add_argument("--sessions", type=int, default=16)
    parser.add_argument("--peer-ports", type=int, default=0)
    parser.add_argument("--max-connections", type=int, default=0)
    parser.add_argument("--upload-slots", type=int, default=0)
    parser.add_argument("--max-in-flight", type=int, default=8)
    parser.add_argument("--download-rate-bytes", type=int, default=65536)
    parser.add_argument("--upload-rate-bytes", type=int, default=65536)
    parser.add_argument("--sample-interval", type=float, default=5.0)
    parser.add_argument("--warmup", type=float, default=0.0)
    parser.add_argument("--startup-timeout", type=float, default=90.0)
    parser.add_argument("--connect-timeout", type=float, default=90.0)
    parser.add_argument("--hang-window", type=float, default=180.0)
    parser.add_argument("--hard-timeout-margin", type=float, default=180.0)
    parser.add_argument("--max-rss-mib", type=float, default=1024.0)
    parser.add_argument("--max-fds", type=int, default=4096)
    parser.add_argument("--max-cpu-percent", type=float, default=350.0)
    parser.add_argument("--max-established", type=int, default=512)
    parser.add_argument("--max-disk-mib", type=float, default=512.0)
    parser.add_argument("--workdir", default=None)
    parser.add_argument("--keep-workdir", action="store_true")
    parser.add_argument("--out", default=str(RESULTS))
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.sessions < 1 or args.peers < 1:
        raise SystemExit("sessions and peers must be positive")
    args.peer_ports = args.peer_ports or max(1, math.ceil(args.peers / args.sessions))
    target_peers = args.sessions * args.peer_ports
    args.effective_max_connections = args.max_connections or max(16, args.peer_ports)
    args.effective_upload_slots = args.upload_slots or max(args.peer_ports, 8)
    if args.effective_max_connections < args.peer_ports:
        raise SystemExit("max_connections must be at least peer_ports")
    args.duration = max(5.0, args.duration)
    if args.warmup <= 0:
        args.warmup = max(20.0, min(args.duration * 0.1, 180.0))
    if args.warmup >= args.duration:
        args.warmup = max(1.0, args.duration * 0.25)
    if args.hang_window > args.duration:
        args.hang_window = max(10.0, args.duration * 0.5)

    arcad = Path(args.arcad).resolve()
    if not arcad.is_file():
        print("BLOCKED: arcad binary not found at %s" % arcad, file=sys.stderr)
        return 2

    run_stamp = stamp()
    out_dir = Path(args.out)
    workdir = Path(tempfile.mkdtemp(prefix="arca-soak-")) if not args.workdir else Path(args.workdir)
    workdir.mkdir(parents=True, exist_ok=True)
    archive = workdir / "archive"
    config = workdir / "arca.toml"
    target_log = workdir / "soak-target.log"
    harness_log = []
    process = None
    driver = None
    failures = []
    samples = []
    started = []
    driver_stats = {}
    report = {"started_at": iso_now(), "duration_secs": args.duration, "peers": []}
    hard_timeout = args.startup_timeout + args.duration + args.hard_timeout_margin

    def on_alarm(_signum, _frame):
        raise HardTimeout("soak exceeded the hard timeout")

    previous_handler = signal.signal(signal.SIGALRM, on_alarm)
    signal.alarm(int(hard_timeout))
    begin = time.monotonic()
    log_handle = None
    try:
        version = run([arcad, "--version"], 30).stdout.strip()
        report["arca_version"] = version
        report["environment"] = {
            "platform": sys.platform,
            "python": sys.version.split()[0],
            "cpu_count": os.cpu_count(),
        }
        log_handle = open(target_log, "w", encoding="utf-8")

        fixtures = run(
            [
                sys.executable,
                str(TOOLS / "gen_soak_fixture.py"),
                str(workdir),
                "--items",
                str(args.sessions),
            ],
            120,
        )
        harness_log.append(fixtures.stdout.strip())
        manifest = json.loads((workdir / "fixtures.json").read_text(encoding="utf-8"))
        if len(manifest["items"]) != args.sessions:
            raise RuntimeError("fixture generator produced the wrong item count")

        from peer_driver import PeerDriver, free_ports

        ports = free_ports(args.peer_ports)
        peers = ["127.0.0.1:%d" % port for port in ports]
        report["peers"] = peers
        config_text = write_config(config, archive, peers, args)

        for item in manifest["items"]:
            proc = run(
                [arcad, "--config", config, "share", "enable", item["id"], "--mode", "seed"],
                30,
                check=False,
            )
            harness_log.append(proc.stdout.strip())
            if proc.returncode != 0:
                raise RuntimeError(
                    "cannot enable %s: %s" % (item["id"], (proc.stderr or proc.stdout).strip())
                )

        # Starting a session also requires the persisted global switch. This is
        # the same permission an operator grants in the Sharing tab.
        proc = run([arcad, "--config", config, "share", "on"], 30, check=False)
        harness_log.append(proc.stdout.strip())
        if proc.returncode != 0:
            raise RuntimeError(
                "cannot enable global sharing: %s"
                % (proc.stderr or proc.stdout).strip()
            )

        process = subprocess.Popen(
            [str(arcad), "--config", str(config), "share", "start"],
            stdout=log_handle,
            stderr=subprocess.STDOUT,
        )
        text = wait_for_text(target_log, "Sharing foreground running", args.startup_timeout)
        started = count_started(text, args.sessions)
        if len(started) != args.sessions:
            failures.append(
                "only %d of %d sessions started" % (len(started), args.sessions)
            )
        if process.poll() is not None:
            failures.append("target process exited during startup")
            raise RuntimeError("arcad share start exited during startup")

        driver = PeerDriver(ports, max_in_flight=args.max_in_flight)
        driver.start()
        connect_deadline = time.monotonic() + args.connect_timeout
        while time.monotonic() < connect_deadline:
            if driver.stats()["active_connections"] >= max(1, target_peers // 2):
                break
            time.sleep(0.5)

        start = time.monotonic()
        deadline = start + args.duration
        next_sample = start
        last_progress = 0
        last_progress_at = start
        hang = False
        while time.monotonic() < deadline:
            now = time.monotonic()
            if process.poll() is not None:
                failures.append("target process exited during the soak")
                break
            sample = sample_process(process.pid, workdir, driver)
            if sample is None:
                failures.append("target process disappeared during the soak")
                break
            sample["elapsed"] = round(now - start, 3)
            samples.append(sample)
            if sample["peer_bytes"] > last_progress:
                last_progress = sample["peer_bytes"]
                last_progress_at = now
            elif (
                now - start > args.warmup
                and now - last_progress_at > args.hang_window
                and sample["peer_active"] > 0
            ):
                hang = True
                failures.append(
                    "no peer upload progress for %.0fs" % (now - last_progress_at)
                )
                break
            if sample["rss_bytes"] > args.max_rss_mib * MIB:
                failures.append("RSS ceiling exceeded during the run")
                break
            if sample["fds"] > args.max_fds:
                failures.append("FD ceiling exceeded during the run")
                break
            next_sample += args.sample_interval
            sleep_for = min(next_sample - time.monotonic(), deadline - time.monotonic())
            if sleep_for > 0:
                time.sleep(sleep_for)
        report["hang"] = hang
        report["duration_secs"] = round(time.monotonic() - start, 1)
    except HardTimeout as error:
        failures.append(str(error))
    except BlockedError as error:
        print("BLOCKED: %s" % error, file=sys.stderr)
        return 2
    except Exception as error:
        failures.append("%s: %s" % (type(error).__name__, error))
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous_handler)
        if driver is not None:
            driver_stats = driver.stats()
            driver.stop()
        if process is not None and process.poll() is None and process.returncode is None:
            try:
                stop_target(arcad, config, process, None)
            except Exception as error:
                failures.append("cannot stop the target cleanly: %s" % error)
                try:
                    process.kill()
                    process.wait(timeout=10)
                except Exception:
                    pass
        if process is not None and process.poll() is None:
            try:
                process.kill()
                process.wait(timeout=10)
            except Exception:
                pass
        if log_handle is not None:
            log_handle.close()
        if driver is not None and not driver_stats:
            driver_stats = driver.stats()

    log_text = read_text(target_log)
    harness_log.append(log_text)
    config_text = read_text(config)
    if not samples:
        failures.append("no resource samples were collected")
    summary = build_summary(args, report, samples, failures, started, driver_stats)
    summary_path, timeseries_path, config_path, log_path = write_artifacts(
        out_dir, run_stamp, summary, samples, config_text, "\n".join(harness_log)
    )
    if not args.keep_workdir and args.workdir is None:
        shutil.rmtree(workdir, ignore_errors=True)

    print(
        "duration %.1fs  peak_rss %.1f MiB  peak_fds %d  peak_cpu %.1f%%  "
        "sessions %d/%d  peers peak %d  upload %.0f B/s  verdict %s"
        % (
            summary["duration_secs"],
            summary["measurements"]["peak_rss_mib"],
            summary["measurements"]["peak_fds"],
            summary["measurements"]["peak_cpu_percent"],
            summary["measurements"]["sessions_started"],
            args.sessions,
            summary["measurements"]["peak_established_connections"],
            summary["ceilings"]["rate"]["observed_upload_bytes_per_sec"],
            summary["verdict"],
        )
    )
    print("summary: %s" % summary_path)
    print("timeseries: %s" % timeseries_path)
    if summary["failures"]:
        for failure in summary["failures"]:
            print("FAIL: %s" % failure)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
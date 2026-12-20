#!/usr/bin/env python3
"""Deterministic NAT-PMP fixture gateway for the Docker reachability gate.

This is a test fixture, not a router. It listens on the Docker bridge gateway
address, answers NAT-PMP external-address and TCP mapping requests, and forwards
each mapped TCP port to the source container's internal listener. That makes a
mapped endpoint reachable from another container and lets the acceptance script
prove cleanup removes it.

Usage:
  natpmp_gateway.py --bind 172.17.0.1 --external-ip 172.17.0.1 --state state.json
"""
import argparse
import json
import os
import select
import signal
import socket
import struct
import sys
import threading
import time

NATPMP_PORT = 5351
VERSION = 0
OP_EXTERNAL = 0
OP_MAP_UDP = 1
OP_MAP_TCP = 2
RESPONSE_FLAG = 0x80


class Gateway:
    def __init__(self, bind, external_ip, state_path, add_delay=0.0, delete_delay=0.0):
        self.bind = bind
        self.external_ip = external_ip
        self.state_path = state_path
        self.add_delay = add_delay
        self.delete_delay = delete_delay
        self.lock = threading.Lock()
        self.mappings = {}
        self.adds = 0
        self.deletes = 0
        self.forwarded_connections = 0
        self.forwarded_bytes = 0
        self.stopping = threading.Event()
        self.save()

    def snapshot(self):
        return {
            "bind": self.bind,
            "external_ip": self.external_ip,
            "adds": self.adds,
            "deletes": self.deletes,
            "forwarded_connections": self.forwarded_connections,
            "forwarded_bytes": self.forwarded_bytes,
            "mappings": {
                str(port): {
                    "target": forward.target_label(),
                    "protocol": forward.protocol,
                    "connections": forward.connections,
                    "bytes": forward.bytes,
                }
                for port, forward in self.mappings.items()
            },
        }

    def save(self):
        with self.lock:
            payload = self.snapshot()
            temporary = self.state_path + ".tmp"
            with open(temporary, "w", encoding="utf-8") as handle:
                json.dump(payload, handle, sort_keys=True)
            os.replace(temporary, self.state_path)

    def bump_connection(self):
        with self.lock:
            self.forwarded_connections += 1

    def bump_bytes(self, count):
        with self.lock:
            self.forwarded_bytes += count

    def run(self):
        udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        udp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        udp.bind((self.bind, NATPMP_PORT))
        udp.settimeout(0.2)
        while not self.stopping.is_set():
            try:
                data, peer = udp.recvfrom(1500)
            except socket.timeout:
                continue
            except OSError:
                break
            try:
                response = self.handle(data, peer)
            except Exception as error:  # noqa: BLE001 - fixture reports, never crashes the gate
                print(f"gateway: bad request from {peer}: {error}", file=sys.stderr)
                continue
            if response is not None:
                udp.sendto(response, peer)
        udp.close()

    def handle(self, data, peer):
        if len(data) < 2 or data[0] != VERSION:
            return None
        opcode = data[1]
        if opcode == OP_EXTERNAL:
            return self.external_response()
        if opcode not in (OP_MAP_TCP, OP_MAP_UDP):
            return self.map_response(opcode, 5, 0, 0, 0)
        if len(data) < 12:
            return None
        internal = struct.unpack("!H", data[4:6])[0]
        external = struct.unpack("!H", data[6:8])[0]
        lifetime = struct.unpack("!I", data[8:12])[0]
        if opcode == OP_MAP_UDP:
            return self.map_response(opcode, 5, internal, external, lifetime)
        if lifetime == 0:
            if self.delete_delay > 0:
                print(f"gateway: delayed delete port {external}", flush=True)
                time.sleep(self.delete_delay)
            self.remove_mapping(external)
            return self.map_response(opcode, 0, internal, external, 0)
        if internal == 0 or external == 0:
            return self.map_response(opcode, 2, internal, external, lifetime)
        if self.add_delay > 0:
            print(f"gateway: delayed add port {external}", flush=True)
            time.sleep(self.add_delay)
        self.remove_mapping(external)
        try:
            forward = Forward(self, external, (peer[0], internal))
        except OSError:
            return self.map_response(opcode, 4, internal, external, lifetime)
        with self.lock:
            self.mappings[external] = forward
            self.adds += 1
        self.save()
        print(f"gateway: mapped port {external}", flush=True)
        response = self.map_response(opcode, 0, internal, external, lifetime)
        return response

    def remove_mapping(self, external):
        with self.lock:
            forward = self.mappings.get(external)
        if forward is not None:
            # Close the listener before the mapping leaves the dictionary.
            # Forward.serve() saves the state file as it copies bytes, and the
            # acceptance script treats that file as the source of truth: it
            # must never report a port as removed while the port still accepts
            # connections.
            forward.stop()
        with self.lock:
            if self.mappings.pop(external, None) is not None:
                self.deletes += 1
                print(f"gateway: removed port {external}", flush=True)
        self.save()

    def external_response(self):
        response = bytearray(12)
        response[0] = VERSION
        response[1] = RESPONSE_FLAG | OP_EXTERNAL
        struct.pack_into("!I", response, 4, int(time.time()) & 0xFFFFFFFF)
        response[8:12] = socket.inet_aton(self.external_ip)
        return bytes(response)

    def map_response(self, opcode, result, internal, external, lifetime):
        response = bytearray(16)
        response[0] = VERSION
        response[1] = RESPONSE_FLAG | opcode
        struct.pack_into("!H", response, 2, result)
        struct.pack_into("!I", response, 4, int(time.time()) & 0xFFFFFFFF)
        struct.pack_into("!H", response, 8, internal)
        struct.pack_into("!H", response, 10, external)
        struct.pack_into("!I", response, 12, lifetime)
        return bytes(response)

    def stop(self):
        self.stopping.set()
        with self.lock:
            forwards = list(self.mappings.values())
            self.mappings.clear()
        for forward in forwards:
            forward.stop()
        self.save()


class Forward:
    def __init__(self, gateway, external_port, target):
        self.gateway = gateway
        self.external_port = external_port
        self.target = target
        self.protocol = "tcp"
        self.connections = 0
        self.bytes = 0
        self.stopping = threading.Event()
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        for attempt in range(40):
            try:
                self.listener.bind((gateway.bind, external_port))
                break
            except OSError:
                if attempt == 39:
                    self.listener.close()
                    raise
                time.sleep(0.05)
        self.listener.listen(16)
        self.listener.settimeout(0.2)
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def target_label(self):
        return f"{self.target[0]}:{self.target[1]}"

    def run(self):
        while not self.stopping.is_set():
            try:
                client, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            if self.stopping.is_set():
                client.close()
                break
            threading.Thread(target=self.serve, args=(client,), daemon=True).start()

    def serve(self, client):
        upstream = None
        try:
            upstream = socket.create_connection(self.target, timeout=3)
        except OSError:
            client.close()
            return
        with self.gateway.lock:
            self.connections += 1
        self.gateway.bump_connection()
        peers = [client, upstream]
        try:
            while not self.stopping.is_set():
                readable, _, _ = select.select(peers, [], [], 0.2)
                for source in readable:
                    data = source.recv(65536)
                    if not data:
                        return
                    destination = upstream if source is client else client
                    destination.sendall(data)
                    self.bytes += len(data)
                    self.gateway.bump_bytes(len(data))
                    self.gateway.save()
        except OSError:
            return
        finally:
            client.close()
            upstream.close()

    def stop(self):
        self.stopping.set()
        # On Linux, close() from another thread does not wake a thread blocked
        # in accept(): the kernel keeps the socket in LISTEN until accept()
        # returns, so a probe can still connect after cleanup. Wait for the
        # accept loop to leave before closing the listening socket.
        self.thread.join(timeout=1.0)
        try:
            self.listener.close()
        except OSError:
            pass


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bind", required=True)
    parser.add_argument("--external-ip", required=True)
    parser.add_argument("--state", required=True)
    parser.add_argument("--add-delay", type=float, default=0.0)
    parser.add_argument("--delete-delay", type=float, default=0.0)
    args = parser.parse_args()
    gateway = Gateway(
        args.bind, args.external_ip, args.state, args.add_delay, args.delete_delay
    )

    def shutdown(_signum, _frame):
        gateway.stop()
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, shutdown)
    signal.signal(signal.SIGINT, shutdown)
    print(
        f"gateway: NAT-PMP {args.bind}:{NATPMP_PORT} external {args.external_ip}",
        flush=True,
    )
    gateway.run()
    gateway.stop()


if __name__ == "__main__":
    main()
#!/usr/bin/env python3
"""Synthetic plain-TCP BitTorrent peer driver for the bounded soak harness.

Each listener echoes the info hash Arca sends, then behaves like an interested
leecher: it waits for an unchoke and continuously requests one valid block.
This produces real inbound peer connections and real upload traffic without
shipping a second BitTorrent implementation. Counters are aggregated only.
"""
import asyncio
import struct
import threading
import time

HANDSHAKE_LEN = 68
PROTOCOL = b"BitTorrent protocol"
KEEP_ALIVE = b"\x00\x00\x00\x00"
INTERESTED = b"\x00\x00\x00\x01\x02"
BLOCK_SIZE = 16 * 1024
READ_TIMEOUT = 1.0


def encode_handshake(info_hash, peer_id):
    return (
        bytes([len(PROTOCOL)])
        + PROTOCOL
        + b"\x00" * 8
        + info_hash
        + peer_id
    )


def encode_request(index, begin, length):
    body = struct.pack(">BIII", 6, index, begin, length)
    return struct.pack(">I", len(body)) + body


def peer_id_for(port, sequence):
    return b"-SOAK01-" + struct.pack(">II", port & 0xFFFFFFFF, sequence & 0xFFFFFFFF) + b"\x00" * 4


class PeerDriver:
    def __init__(self, ports, max_in_flight=8):
        self.ports = list(ports)
        self.max_in_flight = max(1, int(max_in_flight))
        self._lock = threading.Lock()
        self._counters = {
            "active_connections": 0,
            "total_accepted": 0,
            "bytes_received": 0,
            "requests_sent": 0,
            "pieces_received": 0,
            "connection_errors": 0,
            "unchokes": 0,
        }
        self._sequence = 0
        self._ready = threading.Event()
        self._thread = None
        self._loop = None
        self._async_stop = None
        self._error = None

    def _bump(self, key, amount=1):
        with self._lock:
            self._counters[key] += amount

    def _next_sequence(self):
        with self._lock:
            self._sequence += 1
            return self._sequence

    def start(self, timeout=10.0):
        self._thread = threading.Thread(target=self._run, name="soak-peer-driver", daemon=True)
        self._thread.start()
        if not self._ready.wait(timeout):
            raise RuntimeError("peer driver did not become ready")
        if self._error is not None:
            raise RuntimeError(self._error)

    def _run(self):
        loop = asyncio.new_event_loop()
        self._loop = loop
        try:
            loop.run_until_complete(self._serve())
        except Exception as error:  # surfaced through start()
            self._error = "peer driver failed: %s" % error
            self._ready.set()
        finally:
            loop.close()

    async def _serve(self):
        self._async_stop = asyncio.Event()
        servers = []
        try:
            for port in self.ports:
                servers.append(
                    await asyncio.start_server(self._handle, "127.0.0.1", port, backlog=256)
                )
        finally:
            self._ready.set()
        try:
            await self._async_stop.wait()
        finally:
            for server in servers:
                server.close()
            for server in servers:
                await server.wait_closed()
            current = asyncio.current_task()
            pending = [task for task in asyncio.all_tasks() if task is not current]
            for task in pending:
                task.cancel()
            if pending:
                await asyncio.gather(*pending, return_exceptions=True)

    def stop(self, timeout=10.0):
        if self._loop is not None and self._async_stop is not None:
            try:
                self._loop.call_soon_threadsafe(self._async_stop.set)
            except RuntimeError:
                pass
        if self._thread is not None:
            self._thread.join(timeout)

    def stats(self):
        with self._lock:
            return dict(self._counters)

    async def _handle(self, reader, writer):
        self._bump("active_connections")
        self._bump("total_accepted")
        sequence = self._next_sequence()
        try:
            handshake = await asyncio.wait_for(reader.readexactly(HANDSHAKE_LEN), timeout=10.0)
            if len(handshake) != HANDSHAKE_LEN or handshake[0] != len(PROTOCOL):
                self._bump("connection_errors")
                return
            info_hash = handshake[28:48]
            sockname = writer.get_extra_info("sockname") or (None, 0)
            port = sockname[1] if len(sockname) > 1 else 0
            writer.write(encode_handshake(info_hash, peer_id_for(port, sequence)))
            writer.write(INTERESTED)
            await writer.drain()
            in_flight = 0
            unchoked = False
            while not self._async_stop.is_set():
                if unchoked and in_flight < self.max_in_flight:
                    while unchoked and in_flight < self.max_in_flight:
                        writer.write(encode_request(0, 0, BLOCK_SIZE))
                        in_flight += 1
                        self._bump("requests_sent")
                    await writer.drain()
                try:
                    header = await asyncio.wait_for(reader.readexactly(4), timeout=READ_TIMEOUT)
                except asyncio.TimeoutError:
                    continue
                length = struct.unpack(">I", header)[0]
                if length == 0:
                    continue
                if length > 2 * 1024 * 1024:
                    self._bump("connection_errors")
                    break
                body = await asyncio.wait_for(reader.readexactly(length), timeout=10.0)
                if not body:
                    continue
                message_id = body[0]
                if message_id == 1:
                    unchoked = True
                    self._bump("unchokes")
                elif message_id == 0:
                    unchoked = False
                elif message_id == 7:
                    if in_flight > 0:
                        in_flight -= 1
                    if len(body) >= 9:
                        self._bump("bytes_received", len(body) - 9)
                        self._bump("pieces_received")
        except (asyncio.IncompleteReadError, ConnectionError, asyncio.TimeoutError):
            pass
        except Exception:
            self._bump("connection_errors")
        finally:
            try:
                writer.close()
                await writer.wait_closed()
            except Exception:
                pass
            self._bump("active_connections", -1)


def free_ports(count):
    import socket

    sockets = []
    ports = []
    try:
        for _ in range(count):
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            sock.bind(("127.0.0.1", 0))
            ports.append(sock.getsockname()[1])
            sockets.append(sock)
    finally:
        for sock in sockets:
            sock.close()
    return ports


if __name__ == "__main__":
    import sys

    count = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    driver = PeerDriver(free_ports(count))
    driver.start()
    try:
        while True:
            time.sleep(5)
            print(driver.stats(), flush=True)
    except KeyboardInterrupt:
        driver.stop()
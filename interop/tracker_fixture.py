#!/usr/bin/env python3
"""Minimal deterministic HTTP tracker fixture for client interop cells.

It always returns one configured peer endpoint for any info hash. It is a test
helper, not a tracker implementation.
"""
import argparse
import http.server
import socket
import struct
import sys


def bstr(value):
    if isinstance(value, str):
        value = value.encode()
    return str(len(value)).encode() + b":" + value


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path.endswith("/scrape"):
            body = b"d5:filesdee"
        else:
            peers = socket.inet_aton(self.server.peer_host) + struct.pack(
                "!H", self.server.peer_port
            )
            body = b"d8:intervali5e12:min intervali5e5:peers" + bstr(peers) + b"e"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        sys.stderr.write("tracker: " + (fmt % args) + "\n")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--peer-host", required=True)
    parser.add_argument("--peer-port", type=int, required=True)
    args = parser.parse_args()
    server = http.server.HTTPServer((args.bind, args.port), Handler)
    server.peer_host = args.peer_host
    server.peer_port = args.peer_port
    print("tracker listening on %s:%d -> %s:%d" % (
        args.bind, args.port, args.peer_host, args.peer_port), flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
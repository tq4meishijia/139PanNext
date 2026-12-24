#!/usr/bin/env python3
"""Deterministic throttled local HTTP fixture server for real-window E2E tests.

- Binds only 127.0.0.1 on an ephemeral port (no external network needed).
- Streams deterministic pseudo-random bytes generated from (seed, 64KiB block index)
  with a tiny bounded LRU cache; never loads a whole file into memory.
- Supports HEAD, full GET (200), single-range GET (206) and invalid range (416).
- ``throttle_kbps`` is an *aggregate* per-fixture byte budget across all concurrent
  connections, so aria2's 4-way split cannot accidentally multiply the fixture rate.

Standalone self-test (does NOT start Tauri):
  python local_http.py --selftest
"""
from __future__ import annotations

import argparse
import hashlib
import json
import random
import re
import sys
import threading
import time
import urllib.error
import urllib.request
from functools import lru_cache
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

BLOCK_SIZE = 64 * 1024
SEND_CHUNK = 16 * 1024


class _AggregateRateLimiter:
    """Smooth reservation-based aggregate byte limiter shared by all connections."""

    def __init__(self, bytes_per_sec: int) -> None:
        self.bytes_per_sec = int(bytes_per_sec)
        self.burst_bytes = max(65536.0, self.bytes_per_sec * 0.05)
        self._tokens = self.burst_bytes
        self._last_ts = time.monotonic()
        self._lock = threading.Lock()

    def reserve(self, num_bytes: int) -> None:
        if self.bytes_per_sec <= 0 or num_bytes <= 0:
            return
        with self._lock:
            now = time.monotonic()
            self._tokens = min(
                self.burst_bytes,
                self._tokens + (now - self._last_ts) * self.bytes_per_sec,
            )
            self._last_ts = now
            self._tokens -= num_bytes
            # Negative balance represents debt: later reservations wait proportionally
            # longer, so all concurrent connections share one aggregate byte budget.
            delay = (-self._tokens / self.bytes_per_sec) if self._tokens < 0 else 0.0
        if delay > 0:
            time.sleep(delay)


class _Fixture:
    def __init__(self, path: str, size: int, seed: int, throttle_kbps: int) -> None:
        if size < 0:
            raise ValueError("fixture size must be >= 0")
        self.path = path if path.startswith("/") else "/" + path
        self.size = int(size)
        self.seed = int(seed)
        self.throttle_kbps = int(throttle_kbps)
        self.limiter = _AggregateRateLimiter(self.throttle_kbps * 1024)
        self.bytes_sent = 0
        self.request_count = 0
        self._stats_lock = threading.Lock()
        self.sha256 = self._compute_sha256()

    @lru_cache(maxsize=64)
    def block_at(self, index: int) -> bytes:
        # Independent random stream per 64KiB block; deterministic for any Range offset.
        rng = random.Random((self.seed << 48) ^ (index * 0x9E3779B97F4A7C15))
        return rng.randbytes(BLOCK_SIZE)

    def iter_bytes(self, start: int, end: int):
        """Yield bytes in [start, end) without holding the file in memory."""
        pos = start
        while pos < end:
            block_index, offset = divmod(pos, BLOCK_SIZE)
            block = self.block_at(block_index)
            take = min(len(block) - offset, end - pos, SEND_CHUNK)
            piece = block[offset : offset + take]
            self.limiter.reserve(len(piece))
            yield piece
            pos += take

    def _compute_sha256(self) -> str:
        # Hash generation must never consume network bandwidth credits.
        digest = hashlib.sha256()
        pos = 0
        while pos < self.size:
            block_index, offset = divmod(pos, BLOCK_SIZE)
            block = self.block_at(block_index)
            take = min(BLOCK_SIZE - offset, self.size - pos)
            digest.update(block[offset : offset + take])
            pos += take
        return digest.hexdigest()

    def record_request(self, sent: int) -> None:
        with self._stats_lock:
            self.request_count += 1
            self.bytes_sent += sent

    def stats(self) -> dict:
        with self._stats_lock:
            return {
                "path": self.path,
                "size": self.size,
                "sha256": self.sha256,
                "throttleKbps": self.throttle_kbps,
                "bytesSent": self.bytes_sent,
                "requestCount": self.request_count,
            }


class _Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "PannextE2EFixture/1.0"

    def log_message(self, format: str, *args) -> None:  # noqa: A002 - stdlib signature
        if getattr(self.server, "verbose", False):  # type: ignore[attr-defined]
            sys.stderr.write("[local_http] " + (format % args) + "\n")

    def _fixture(self) -> _Fixture | None:
        path_only = urlsplit(self.path).path
        return self.server.fixtures.get(path_only)  # type: ignore[attr-defined]

    def _parse_range(self, header: str | None, size: int) -> tuple[int, int] | None | str:
        """Return (start, inclusive_end), None for full body, or 'invalid'."""
        if not header:
            return None
        match = re.fullmatch(r"bytes=(\d*)-(\d*)", header.strip())
        if not match or size == 0:
            return "invalid"
        first, last = match.group(1), match.group(2)
        if not first and not last:
            return "invalid"
        if not first:
            # Suffix range: last N bytes.
            suffix_len = int(last)
            if suffix_len <= 0:
                return "invalid"
            start = max(0, size - suffix_len)
            return start, size - 1
        start = int(first)
        if start >= size:
            return "invalid"
        end = int(last) if last else size - 1
        if end < start:
            return "invalid"
        return start, min(end, size - 1)

    def _serve(self, head_only: bool) -> None:
        fixture = self._fixture()
        if fixture is None:
            body = b"not found"
            self.send_response(404)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if not head_only:
                self.wfile.write(body)
            return

        rng = self._parse_range(self.headers.get("Range"), fixture.size)
        if rng == "invalid":
            self.send_response(416)
            self.send_header("Content-Range", f"bytes */{fixture.size}")
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        if rng is None:
            status, start, end = 200, 0, fixture.size - 1
        else:
            status, (start, end) = 206, rng
        length = max(0, end - start + 1)

        try:
            self.send_response(status)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(length))
            if status == 206:
                self.send_header("Content-Range", f"bytes {start}-{end}/{fixture.size}")
            self.end_headers()
            if head_only:
                return
            sent = 0
            if length > 0:
                for piece in fixture.iter_bytes(start, end + 1):
                    self.wfile.write(piece)
                    sent += len(piece)
            self.wfile.flush()
            fixture.record_request(sent)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, OSError):
            # Pause/cancel from aria2 or an aborted probe is expected during E2E.
            self.close_connection = True

    def do_GET(self) -> None:  # noqa: N802 - stdlib handler name
        self._serve(head_only=False)

    def do_HEAD(self) -> None:  # noqa: N802 - stdlib handler name
        self._serve(head_only=True)


class _FixtureHTTPServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, addr) -> None:
        super().__init__(addr, _Handler)
        self.fixtures: dict[str, _Fixture] = {}
        self.verbose = False


class LocalContentServer:
    """Manage deterministic local fixture files and their URLs."""

    def __init__(self, host: str = "127.0.0.1", port: int = 0, verbose: bool = False) -> None:
        if host != "127.0.0.1":
            raise ValueError("E2E fixture server may only bind 127.0.0.1")
        self._httpd = _FixtureHTTPServer((host, port))
        self._httpd.verbose = verbose
        self.host = host
        self.port = self._httpd.server_address[1]
        self.base_url = f"http://{host}:{self.port}"
        self._thread: threading.Thread | None = None
        self._lock = threading.Lock()

    def __enter__(self) -> "LocalContentServer":
        return self.start()

    def __exit__(self, exc_type, exc, tb) -> None:
        self.shutdown()

    def start(self) -> "LocalContentServer":
        with self._lock:
            if self._thread is None or not self._thread.is_alive():
                self._thread = threading.Thread(
                    target=self._httpd.serve_forever,
                    kwargs={"poll_interval": 0.1},
                    name="e2e-local-http",
                    daemon=True,
                )
                self._thread.start()
        return self

    def add_file(self, path: str, size_bytes: int, seed: int = 139, throttle_kbps: int = 0) -> dict:
        fixture = _Fixture(path, size_bytes, seed, throttle_kbps)
        with self._lock:
            if fixture.path in self._httpd.fixtures:
                raise ValueError(f"Duplicate fixture path: {fixture.path}")
            self._httpd.fixtures[fixture.path] = fixture
        return {
            "url": self.base_url + fixture.path,
            "size": fixture.size,
            "sha256": fixture.sha256,
            "throttleKbps": fixture.throttle_kbps,
            "name": fixture.path.rsplit("/", 1)[-1],
        }

    def fixture_stats(self) -> list[dict]:
        return [f.stats() for f in self._httpd.fixtures.values()]

    def shutdown(self) -> None:
        with self._lock:
            try:
                self._httpd.shutdown()
            finally:
                self._httpd.server_close()
            if self._thread is not None:
                self._thread.join(timeout=5)
                self._thread = None


def sha256_file(path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_selftest() -> dict:
    """Verify 200, HEAD, Range 206/416, SHA256 and aggregate throttle behavior."""
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    results: dict = {}
    with LocalContentServer() as srv:
        small = srv.add_file("/self-small.bin", 256 * 1024, seed=11, throttle_kbps=0)
        ranged = srv.add_file("/self-range.bin", 4 * 1024 * 1024, seed=22, throttle_kbps=2048)
        srv.start()

        full_resp = opener.open(small["url"], timeout=5)
        full_body = full_resp.read()
        assert full_resp.status == 200
        assert full_resp.headers.get("Accept-Ranges") == "bytes"
        assert len(full_body) == small["size"]
        assert hashlib.sha256(full_body).hexdigest() == small["sha256"]
        results["fullGet200"] = True

        head_req = urllib.request.Request(small["url"], method="HEAD")
        with opener.open(head_req, timeout=5) as head_resp:
            assert head_resp.status == 200
            assert int(head_resp.headers["Content-Length"]) == small["size"]
            assert head_resp.read() == b""
        results["headHeaders"] = True

        req = urllib.request.Request(ranged["url"], headers={"Range": "bytes=100-1099"})
        with opener.open(req, timeout=5) as resp:
            part = resp.read()
            assert resp.status == 206
            assert resp.headers["Content-Range"] == f"bytes 100-1099/{ranged['size']}"
            assert len(part) == 1000
            # Cross-check byte identity against deterministic generator slice.
            fixture = next(f for f in srv._httpd.fixtures.values() if f.path == "/self-range.bin")
            expected = fixture.block_at(0)[100:1100]
            assert part == expected
        results["rangeGet206"] = True

        suffix_req = urllib.request.Request(ranged["url"], headers={"Range": f"bytes=-{64}"})
        with opener.open(suffix_req, timeout=5) as resp:
            suffix = resp.read()
            assert resp.status == 206 and len(suffix) == 64
            assert resp.headers["Content-Range"] == f"bytes {ranged['size'] - 64}-{ranged['size'] - 1}/{ranged['size']}"

        bad_req = urllib.request.Request(ranged["url"], headers={"Range": f"bytes={ranged['size'] + 10}-"})
        try:
            opener.open(bad_req, timeout=5)
            raise AssertionError("Expected HTTP 416 for out-of-range offset")
        except urllib.error.HTTPError as exc:
            assert exc.code == 416
            assert exc.headers.get("Content-Range") == f"bytes */{ranged['size']}"
        results["invalidRange416"] = True

        # Two concurrent 2MiB halves at an aggregate 2048 KiB/s budget must take ~2s total,
        # proving the budget is shared rather than doubled by parallel connections.
        half = ranged["size"] // 2
        errors: list[BaseException] = []

        def fetch_half(start: int, end: int) -> None:
            try:
                rq = urllib.request.Request(ranged["url"], headers={"Range": f"bytes={start}-{end}"})
                with opener.open(rq, timeout=20) as rp:
                    data = rp.read()
                    assert rp.status == 206 and len(data) == end - start + 1
            except BaseException as exc:  # noqa: BLE001 - report worker failure in main thread
                errors.append(exc)

        t0 = time.monotonic()
        threads = [
            threading.Thread(target=fetch_half, args=(0, half - 1)),
            threading.Thread(target=fetch_half, args=(half, ranged["size"] - 1)),
        ]
        for th in threads:
            th.start()
        for th in threads:
            th.join(timeout=25)
        elapsed = time.monotonic() - t0
        assert not errors, f"Parallel range fetch failed: {errors!r}"
        assert 1.5 <= elapsed <= 5.0, f"Aggregate throttle out of expected window: {elapsed:.3f}s"
        results["aggregateThrottle"] = {
            "parallelRanges": 2,
            "totalMiB": 4,
            "budgetKbps": 2048,
            "elapsedSec": round(elapsed, 3),
            "sharedAcrossConnections": True,
        }

    srv.shutdown()
    results["gracefulShutdown"] = True
    return results


def main() -> int:
    if sys.stdout.encoding and sys.stdout.encoding.lower() != "utf-8":
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--selftest", action="store_true", help="Run local-only self-test and exit")
    args = parser.parse_args()
    if args.selftest:
        print(json.dumps(run_selftest(), ensure_ascii=False, indent=2))
        return 0
    parser.error("Specify --selftest (or import LocalContentServer from run_e2e.py)")
    return 2


if __name__ == "__main__":
    raise SystemExit(main())

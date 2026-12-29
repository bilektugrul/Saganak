"""Serves made-up files that arrive quickly up to a point and slowly after it, so downloads stay half done."""

import mimetypes
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MB = 1 << 20
CHUNK = 64 << 10
# name: size in MB, percent that arrives quickly, MB/s after that
FILES = {
    "lecture-notes-2026.pdf": (24, 100, 0),
    "city-plan.dwg": (118, 100, 0),
    "mountain-hike-4k.mp4": (936, 54, 0.01),
    "map-data-europe.zip": (842, 22, 1.3),
    "linux-26.10-desktop-amd64.iso": (2052, 38, 3.4),
    "sky-documentary-episode-1.mp4": (1403, 61, 5.2),
    "conference-opening-session.mkv": (3277, 0, 1),
}


class Pace:
    def __init__(self, size, percent, rate):
        self.size = size * MB
        self.quick = self.size * percent // 100
        self.rate = rate * MB
        self.next = 0.0
        self.lock = threading.Lock()

    def take(self, count):
        with self.lock:
            if self.quick > 0:
                self.quick -= count
                return
            if self.rate == 0:
                return
            now = time.monotonic()
            self.next = max(self.next, now) + count / self.rate
            wait = self.next - now
        time.sleep(wait)


PACES = {name: Pace(*file) for name, file in FILES.items()}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_HEAD(self):
        self.answer(False)

    def do_GET(self):
        self.answer(True)

    def answer(self, body):
        pace = PACES.get(self.path.strip("/"))
        if pace is None:
            self.send_error(404)
            return
        start, end = 0, pace.size - 1
        asked = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if asked:
            start = int(asked[1])
            end = min(end, int(asked[2])) if asked[2] else end
        self.send_response(206 if asked else 200)
        if asked:
            self.send_header("Content-Range", f"bytes {start}-{end}/{pace.size}")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Type", mimetypes.guess_type(self.path)[0] or "application/octet-stream")
        self.send_header("ETag", '"1"')
        self.send_header("Content-Length", str(end - start + 1))
        self.end_headers()
        left = end - start + 1 if body else 0
        try:
            while left > 0:
                count = min(left, CHUNK)
                pace.take(count)
                self.wfile.write(bytes(count))
                left -= count
        except OSError:
            self.close_connection = True

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("", 80), Handler).serve_forever()

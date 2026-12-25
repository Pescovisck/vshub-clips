"""Stands in for Google and YouTube, to try publishing without an account.

  python devtest/youtube_server.py [--drop]

Build the app against it (never hand such a build out; it says it's a test):

  $env:VSHUB_YOUTUBE_CLIENT_ID = "test"
  $env:VSHUB_PRIVACY_URL = "https://vshub.io"
  $env:VSHUB_YOUTUBE_TEST_SERVER = "http://127.0.0.1:8790"
  cargo build --release

With --drop, every other piece of a video loses its connection halfway. Uploads
aren't kept; the size and checksum of each are printed.
"""
import hashlib
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit

PORT = 8790
SCOPE = "https://www.googleapis.com/auth/youtube.upload"
DROP = "--drop" in sys.argv
upload = {"total": 0, "have": 0, "sum": None, "pieces": 0, "about": {}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, code, body=b"", kind="application/json", **headers):
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for k, v in headers.items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def body(self):
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def do_GET(self):
        at = urlsplit(self.path)
        if at.path != "/auth":
            return self.answer(404)
        q = {k: v[0] for k, v in parse_qs(at.query).items()}
        back = q["redirect_uri"]
        yes = f"{back}/?{urlencode({'state': q['state'], 'code': '4/test'})}"
        no = f"{back}/?{urlencode({'state': q['state'], 'error': 'access_denied'})}"
        page = f'<h1>Not Google, just a test</h1><p><a id="yes" href="{yes}">Allow</a> <a id="no" href="{no}">Cancel</a>'
        self.answer(200, page.encode(), "text/html; charset=utf-8")

    def do_POST(self):
        path, sent = urlsplit(self.path).path, self.body()
        if path == "/token":
            print("token:", parse_qs(sent.decode())["grant_type"][0], flush=True)
            self.answer(200, {"access_token": "test-access", "refresh_token": "test-refresh", "expires_in": 3600, "scope": SCOPE})
        elif path == "/revoke":
            print("revoked", flush=True)
            self.answer(200, {})
        elif path == "/upload":
            upload.update(total=int(self.headers["X-Upload-Content-Length"]), have=0, sum=hashlib.sha256(), pieces=0, about=json.loads(sent))
            print("start:", json.dumps(upload["about"]), flush=True)
            self.answer(200, Location=f"http://127.0.0.1:{PORT}/session")
        else:
            self.answer(404)

    def do_PUT(self):
        left = int(self.headers.get("Content-Length") or 0)
        if left:
            upload["pieces"] += 1
            first = int(self.headers["Content-Range"].split()[1].split("-")[0])
            assert first == upload["have"], "pieces have to follow each other"
            cut = DROP and upload["pieces"] % 2
            left = left // 2 if cut else left
            while left:
                part = self.rfile.read(min(left, 1 << 16))
                if not part:
                    break
                left -= len(part)
                upload["have"] += len(part)
                upload["sum"].update(part)
            if cut:
                print(f"dropped at {upload['have']}", flush=True)
                self.close_connection = True
                return
        if upload["have"] < upload["total"]:
            have = {"Range": f"bytes=0-{upload['have'] - 1}"} if upload["have"] else {}
            return self.answer(308, **have)
        print(f"done: {upload['have']} bytes, sha256 {upload['sum'].hexdigest()}", flush=True)
        status = {"privacyStatus": upload["about"]["status"]["privacyStatus"]}
        self.answer(200, {"id": "test-video1", "snippet": {"channelTitle": "Test channel"}, "status": status})


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

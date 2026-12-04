#!/usr/bin/env python3
"""Static server for the built web app (rust/web/dist: cd rust/web && npm run build) with
cross-origin isolation headers (COOP/COEP), needed for SharedArrayBuffer and WASM threads.
For development use `npm run dev` in rust/web instead (R2P_REF=MODEL.stl serves /ref.stl too).

  python3 rust/serve_coi.py [--port 8766] [--ref MODEL.stl]

--ref serves that file at /ref.stl for automated tests (?url=/ref.stl).
Local testing only: binds to 127.0.0.1.
"""
import argparse, os, shutil
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from functools import partial

ap = argparse.ArgumentParser()
ap.add_argument("--port", type=int, default=8766)
ap.add_argument("--ref", default=os.environ.get("R2P_REF", ""), help="STL served at /ref.stl (or env R2P_REF)")
a = ap.parse_args()
WEB = os.path.join(os.path.dirname(os.path.abspath(__file__)), "web", "dist")


class H(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".js": "text/javascript", ".wasm": "application/wasm"}

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def _ref(self, body):
        if self.path.split("?")[0] != "/ref.stl" or not a.ref or not os.path.isfile(a.ref):
            return False
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(os.path.getsize(a.ref)))
        self.end_headers()
        if body:
            with open(a.ref, "rb") as f:
                shutil.copyfileobj(f, self.wfile, 16 << 20)
        return True

    def do_GET(self):
        if not self._ref(True):
            super().do_GET()

    def do_HEAD(self):
        if not self._ref(False):
            super().do_HEAD()


print(f"serving {os.path.abspath(WEB)} on http://127.0.0.1:{a.port}", flush=True)
ThreadingHTTPServer(("127.0.0.1", a.port), partial(H, directory=WEB)).serve_forever()

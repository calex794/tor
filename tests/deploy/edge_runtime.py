"""One disposable VM only. Test the production Rust process via a second loopback Nginx."""
import hashlib
import http.client
import json
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time

from edge_governance import HOST, HTTP, PROXY, ROOT, MANAGED, candidate, topology
from edge_log_window import parse_record
from adopt_edge_vhost import directives, parse


def unused_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def isolated_listeners(site, http_port, tls_port):
    if http_port == tls_port or not all(1024 <= p <= 65535 for p in (http_port, tls_port)):
        raise ValueError("two different unprivileged ports required")
    ports = {"80": http_port, "443": tls_port}
    site = re.sub(r"\blisten\s+127[.]0[.]0[.]1:(80|443)(?=[\s;])",
                  lambda m: f"listen 127.0.0.1:{ports[m[1]]}", site)
    listeners = [row for e in parse(site) if e.words == ("server",)
                 for row in directives(e.children, "listen")]
    http, tls = f"127.0.0.1:{http_port}", f"127.0.0.1:{tls_port}"
    if listeners != [(http, "default_server"), (http,), (tls, "ssl", "default_server"), (tls, "ssl")]:
        raise ValueError("unapproved VM listeners")
    return site


def application(path):
    client = http.client.HTTPConnection("127.0.0.1", 3000, timeout=8)
    try:
        client.request("GET", path, headers={"Host": HOST, "X-Forwarded-Proto": "https"})
        response = client.getresponse()
        return response.status, hashlib.sha256(response.read()).digest()
    finally:
        client.close()


def verify_delivery(records, witness, public_count, denied_count):
    """Cross-check bounded JSON with the independent VM-only peer classification."""
    if len(records) != public_count + denied_count or not all(records):
        raise AssertionError("edge observation incomplete")
    if witness != ["rust"] * public_count + ["local"] * denied_count:
        raise AssertionError("unexpected upstream selection in TLS fixture")
    if not all(r["allowed"] == "1" and r["upstream_status"] == r["status"]
               for r in records[:public_count]):
        raise AssertionError("Rust delivery evidence missing")
    # Missing upstream fields can be empty in an escape=json log. A rejection
    # still requires a real 404, no upstream timing and no selected peer.
    if not all(r["allowed"] == "0" and r["status"] == "404"
               and r["upstream_status"] in {"", "-"} and r["upstream_ms"] is None
               for r in records[public_count:]):
        raise AssertionError("unexpected delivery evidence on a denied route")


def check_edge_runtime():
    # Called after hosted_guard(), signed installation and verified app startup.
    site = candidate()
    if topology(site):
        raise AssertionError("unapproved staging topology")
    assets = json.loads((ROOT / "docs/contracts/public-asset-url-cutover.json").read_text())
    with tempfile.TemporaryDirectory(prefix="tor-stage-edge-") as folder:
        root = Path(folder)
        port = unused_port()
        http_port = unused_port()
        while port == http_port:
            http_port = unused_port()
        log = root / "access.log"
        selection = root / "selection.log"
        # Test the actual signed, installed composite includes, not an
        # extra test-only perimeter layered over the production bundle.
        for name in ("nginx-http.conf", "nginx-proxy.conf"):
            expected = ((ROOT / "ops/edge" / name).read_bytes() + b"\n"
                        + (ROOT / "ops/fallback" / name).read_bytes())
            if (Path(MANAGED) / name).read_bytes() != expected:
                raise AssertionError("installed signed perimeter differs from checkout")
        proxy = (Path(MANAGED) / "nginx-proxy.conf").read_text()
        (root / "proxy.conf").write_text(
            proxy.replace("/var/log/nginx/tor-edge.log", str(log))
            .replace("/var/log/nginx/tor-security.log", str(root / "security.log"))
            .replace("/var/log/nginx/tor-wordpress-probe.log", str(root / "wordpress.log"))
            + f"\naccess_log {selection} vm_selection;\n")
        site = isolated_listeners(site, http_port, port)
        site = (site.replace(f"include {HTTP};\n", "")
                .replace(f"include {PROXY};\n        ", "")
                .replace(f"{MANAGED}/nginx-proxy.conf", str(root / "proxy.conf")))
        config = root / "nginx.conf"
        config.write_text(f"""
worker_processes 1;
pid {root}/nginx.pid;
error_log {root}/error.log warn;
events {{ worker_connections 128; }}
http {{
    access_log off;
    map $upstream_addr $tor_vm_selection {{
        default unexpected;
        "" local;
        "-" local;
        "127.0.0.1:3000" rust;
    }}
    log_format vm_selection '$tor_vm_selection';
    include /etc/nginx/mime.types;
    client_body_temp_path {root}/body;
    proxy_temp_path {root}/proxy;
    fastcgi_temp_path {root}/fastcgi;
    uwsgi_temp_path {root}/uwsgi;
    scgi_temp_path {root}/scgi;
    {site}
}}
""")
        command = ["nginx", "-p", folder, "-c", str(config)]
        subprocess.run(command + ["-t"], check=True, timeout=12, capture_output=True)
        process = subprocess.Popen(command + ["-g", "daemon off;"])
        try:
            for _ in range(60):
                if process.poll() is not None:
                    raise AssertionError("staging nginx stopped")
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=.5):
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise AssertionError("staging listener unavailable")

            def fetch(path, peer="127.0.0.2"):
                args = ["curl", "--disable", "--noproxy", "*", "--silent", "--max-time", "10",
                        "--interface", peer, "--resolve", f"{HOST}:{port}:127.0.0.1",
                        "--write-out", "%{http_code}", f"https://{HOST}:{port}{path}"]
                raw = subprocess.run(args, check=True, capture_output=True, timeout=12).stdout
                return int(raw[-3:]), hashlib.sha256(raw[:-3]).digest()

            if fetch("/readyz", "127.0.0.1")[0] != 200:
                raise AssertionError("release readiness lost")
            for path in ("/readyz", "/healthz", "/metrics", "/internal/metrics"):
                if fetch(path)[0] not in (403, 404):
                    raise AssertionError("external diagnostic not denied")
            if fetch("/catalog")[0] != 200:
                raise AssertionError("catalog not reachable")
            active = 0
            for path in assets.values():
                direct = application(path)
                via_tls = fetch(path)
                if (direct[0] != via_tls[0] or direct[0] not in {200, 404}
                        or (direct[0] == 200 and direct[1] != via_tls[1])):
                    raise AssertionError("asset response differs from Rust")
                if direct[0] == 200:
                    active += 1
                elif path in {"/assets/site-ui.css", "/assets/paid-reader.mjs",
                              "/assets/paid-comments.mjs", "/assets/home-order.js"}:
                    raise AssertionError("required asset was absent")
            denied = [*assets, "/_tor-fallback/game.js", "/unknown-edge-fixture", "/api/v1/unknown"]
            for path in denied:
                if fetch(path)[0] != 404:
                    raise AssertionError("missing denial")
            expected = 1 + len(assets) + len(denied)
            for _ in range(50):
                lines = log.read_text().splitlines() if log.exists() else []
                if len(lines) >= expected:
                    break
                time.sleep(.1)
            records = [parse_record(line) for line in lines]
            verify_delivery(records, selection.read_text().splitlines(), 1 + len(assets), len(denied))
            print(f"TOR_EDGE_VM_OK assets_checked={len(assets)} assets_served={active} "
                  f"denied_without_upstream={len(denied)} release_readiness=ok", flush=True)
        finally:
            process.terminate()
            process.wait(timeout=12)

#!/usr/bin/env python3
"""DEPLOY-02b: signed fixture releases through real isolated TLS Nginx."""
from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import admit_clean_install as admission
import adopt_edge_vhost as adoption
import managed_edge_release as edge
import release_bundle_v2 as bundle
from fallback_smoke import game_response, start_backend, stop_backend

A, B, C, D = ("a" * 40, "b" * 40, "c" * 40, "d" * 40)
HOST = "pandaolate.ru"
HSTS = "max-age=31536000; includeSubDomains"


def run(*args):
    return subprocess.run(args, capture_output=True, check=True, timeout=20)


def isolated_network():
    if os.geteuid() != 0:
        raise RuntimeError("requires isolated root lab")
    if os.readlink("/proc/self/ns/net") == os.readlink("/proc/1/ns/net"):
        raise RuntimeError("refusing to run in host network namespace")
    interfaces = json.loads(run("ip", "-j", "link", "show").stdout)
    if [entry["ifname"] for entry in interfaces] != ["lo"]:
        raise RuntimeError("lab must have loopback only")


class LabNginx(adoption.ProductionAdoption):
    def __init__(self, root):
        self.root = root

    def nginx_command(self, *args):
        return ["nginx", "-p", str(self.root) + "/", "-c",
                str(self.root / "nginx.conf"), *args]

    def master_pid(self):
        return int((self.root / "nginx.pid").read_text())

    def reload_command(self):
        self.command(self.nginx_command("-s", "reload"))


def request(route, accept="text/html", method="GET", *, ipv4="127.0.0.1", port=443):
    result = run("curl", "--disable", "--silent", "--show-error", "--http1.1",
                 "--max-time", "5", "--max-filesize", "2097152", "--noproxy", "*",
                 "--interface", ipv4, "--resolve", f"{HOST}:{port}:{ipv4}", "--include",
                 "--request", method, "--header", "Accept: " + accept,
                 ("https://" if port == 443 else "http://") + HOST + route)
    head, sep, body = result.stdout.partition(b"\r\n\r\n")
    assert sep
    first, *lines = head.split(b"\r\n")
    status = int(first.split()[1])
    headers = {}
    for line in lines:
        name, _, value = line.partition(b":")
        headers[name.decode("ascii").lower()] = value.decode("ascii").strip()
    return status, headers, body


def wait_status(path, expected):
    for _ in range(30):
        try:
            result = request(path)
            if result[0] == expected:
                return result
        except subprocess.SubprocessError:
            pass
        time.sleep(0.2)
    raise AssertionError(f"{path}: expected {expected}")


def fixture(root):
    cert, key = root / "tls.crt", root / "tls.key"
    run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=" + HOST, "-addext", "subjectAltName=DNS:" + HOST,
        "-keyout", str(key), "-out", str(cert))
    os.environ["CURL_CA_BUNDLE"] = str(cert)
    vhost = root / "pandaolate.conf"
    vhost.write_text(f"""
# No production configuration: dedicated disposable TLS vhost.
server {{
    listen 127.0.0.1:443 ssl;
    server_name {HOST};
    ssl_certificate {cert};
    ssl_certificate_key {key};
    add_header Strict-Transport-Security "{HSTS}" always;
    add_header X-Frame-Options DENY always;
    location = /internal/metrics {{ return 404; }}
    location / {{
        proxy_pass http://127.0.0.1:3000;
        proxy_set_header Host {HOST};
        proxy_connect_timeout 300ms;
        proxy_read_timeout 300ms;
    }}
}}
""")
    vhost.chmod(0o640)
    (root / "nginx.conf").write_text(f"""
user www-data;
worker_processes 1;
daemon off;
pid {root}/nginx.pid;
error_log {root}/error.log info;
events {{ worker_connections 64; }}
http {{
    access_log off;
    include /etc/nginx/mime.types;
    client_body_temp_path {root}/body;
    proxy_temp_path {root}/proxy;
    fastcgi_temp_path {root}/fastcgi;
    uwsgi_temp_path {root}/uwsgi;
    scgi_temp_path {root}/scgi;
    include {vhost};
}}
""")
    return vhost


def signed_releases(root):
    key = root / "lab-signing"
    run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key))
    signers = root / "allowed_signers"
    signers.write_text(bundle.IDENTITY + " " + key.with_suffix(".pub").read_text())
    binaries = root / "binaries"
    binaries.mkdir()
    for name in bundle.BINARIES:
        (binaries / name).write_text("inert release fixture: " + name)
    sources = root / "sources"
    sources.mkdir()
    incoming = root / "incoming"
    incoming.mkdir()
    staged = root / "staged"
    staged.mkdir()
    for sha in (A, B, C, D):
        repo = sources / sha
        fallback = repo / "ops" / "fallback"
        shutil.copytree(ROOT / "ops" / "fallback", fallback)
        perimeter = repo / "ops" / "edge"
        shutil.copytree(ROOT / "ops" / "edge", perimeter)
        proxy = perimeter / "nginx-proxy.conf"
        proxy.write_text(proxy.read_text().replace("/var/log/nginx/tor-edge.log",
                                                   str(root / "perimeter.log"))
                         .replace("/var/log/nginx/tor-security.log",
                                  str(root / "security.log")))
        if sha == B:
            # One fixture-only admitted route proves that the signed route
            # map changes with the release, rather than only the game asset.
            http = perimeter / "nginx-http.conf"
            opening = 'map "$request_method:$uri" $tor_edge_route_allowed {'
            content = http.read_text()
            assert content.count(opening) == 1
            http.write_text(content.replace(opening, opening +
                "\n    ~^GET:/edge-release-fixture$ 1;"))
        if sha == A:
            # First release uses the pre-cutover signed namespace; do not
            # rewrite it during prepare, activation or rollback.
            for name in ("nginx-http.conf", "nginx-server.conf",
                         "site/index.html", "site/game.js"):
                path = fallback / name
                path.write_text(path.read_text().replace("/_fallback/", "/_tor-fallback/"))
        for rel in (*bundle.SYSTEMD.values(), *bundle.SCRIPTS.values(), *bundle.INSTALL.values(),
                    "ops/security/provision-receiver.py", "ops/security/install-release.py",
                    "ops/security/prepare-rust-metrics.py", "ops/security/rust-metrics.py",
                    "ops/security/dashboard-ops.py",
                    "ops/security/tor-rust-metrics.service", "ops/security/tor-rust-metrics.timer",
                    "ops/release-retention.py",
                    "ops/backup/provision.py",
                    *bundle.MANAGED_BACKUP_SOURCES.values()):
            target = repo / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / rel, target)
        if sha == B:
            with (fallback / "site" / "game.js").open("a") as out:
                out.write("\n// DEPLOY-02b second release fixture\n")
        if sha == C:
            with (fallback / "nginx-http.conf").open("a") as out:
                out.write("\ninvalid_tor_ci_directive;\n")
        if sha == D:
            server = fallback / "nginx-server.conf"
            text = server.read_text()
            location = "location = /_fallback/game.js {"
            assert text.count(location) == 1
            server.write_text(text.replace(location, location + "\n    return 403;"))
        dest = incoming / sha
        bundle.build(repo, binaries, dest, sha)
        run("ssh-keygen", "-Y", "sign", "-f", str(key), "-n", bundle.NAMESPACE,
            str(dest / bundle.MANIFEST))
        bundle.stage(dest, staged / sha, sha, signers)
    return staged, signers


def expect_error(call, expected):
    try:
        call()
    except edge.EdgeError as exc:
        assert expected in str(exc), str(exc)
        print(expected, flush=True)
    else:
        raise AssertionError("failure was incorrectly accepted")


def assert_live(store, nginx, sha):
    assert store.active_sha() == sha
    nginx.probe(sha, store.releases / sha)
    prefix = "/_tor-fallback" if sha == A else "/_fallback"
    other = "/_fallback" if sha == A else "/_tor-fallback"
    assert edge.release_fallback_prefix(store.releases / sha) == prefix
    status, headers, body = request(prefix + "/game.js")
    assert status == 200 and headers[edge.MARKER.lower()] == sha
    assert request(other + "/game.js")[0] != 200 or not request(other + "/game.js")[1].get(edge.MARKER.lower())
    assert headers["strict-transport-security"] == HSTS
    assert body == (store.releases / sha / "site/game.js").read_bytes()
    offline = request("/catalog")
    game_response(offline, 502)
    assert offline[1]["strict-transport-security"] == HSTS
    assert request("/internal/metrics")[0] == 404
    assert request(prefix + "/index.html")[0] == 404
    for path in ("/wp-login.php", "/.env", "/assets/edge-missing.js"):
        assert request(path)[0] == 404, path
    assert request("/catalog", method="POST")[0] == 404
    assert request("/edge-release-fixture")[0] == (502 if sha == B else 404)
    for path, accept, method in (
        ("/api/v1/books", "application/json", "GET"),
        ("/odmen", "text/html", "GET"),
    ):
        status, headers, body = request(path, accept, method)
        assert status == 502 and "text/plain" in headers["content-type"]
        assert headers["strict-transport-security"] == HSTS
        assert b"service temporarily unavailable" in body


def interface_admission(root, vhost, store, nginx, staged):
    """Use the signed install template with only isolated lab path substitutions."""
    original = vhost.read_bytes()
    local = (staged / A / "install-nginx.conf").read_bytes()
    local = local.replace(b"/var/lib/tor-edge", str(store.root).encode())
    local = local.replace(b"/etc/letsencrypt/live/pandaolate.ru/fullchain.pem",
                          str(root / "tls.crt").encode())
    local = local.replace(b"/etc/letsencrypt/live/pandaolate.ru/privkey.pem",
                          str(root / "tls.key").encode())
    local = local.replace(b"max-age=31536000", HSTS.encode())
    ipv4 = "192.0.2.10"
    run("ip", "address", "add", ipv4 + "/32", "dev", "lo")
    try:
        vhost.write_bytes(local)
        nginx.test()
        nginx.reload()
        assert request("/catalog")[0] == 200
        vhost.write_bytes(admission.render(local, ipv4))
        nginx.test()
        nginx.reload()
        prefix = edge.release_fallback_prefix(store.releases / A)
        for route, expected in (("/catalog", 200), ("/readyz", 403),
                                ("/healthz", 403), ("/metrics", 404),
                                ("/internal/metrics", 404),
                                (prefix + "/index.html", 404),
                                (prefix + "/game.js", 200)):
            status, headers, body = request(route, ipv4=ipv4)
            assert status == expected, (route, status, expected)
            assert headers.get("strict-transport-security") == HSTS, route
            if route == "/catalog":
                assert "noindex" in headers.get("x-robots-tag", "")
            if route.endswith("game.js"):
                assert headers[edge.MARKER.lower()] == A
                assert body == (store.releases / A / "site/game.js").read_bytes()
        status, headers, _ = request("/catalog", ipv4=ipv4, port=80)
        assert status == 308 and headers["location"] == "https://pandaolate.ru/catalog"
        vhost.write_bytes(local)
        nginx.test()
        nginx.reload()
        assert request("/catalog")[0] == 200
        try:
            request("/catalog", ipv4=ipv4)
        except subprocess.CalledProcessError:
            pass
        else:
            raise AssertionError("removed public listener remained reachable")
        print("PASS: real IPv4 admission, diagnostics denial and local-only restoration", flush=True)
    finally:
        vhost.write_bytes(original)
        nginx.test()
        nginx.reload()
        run("ip", "address", "del", ipv4 + "/32", "dev", "lo")


def main():
    isolated_network()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="tor-managed-edge-") as tmp:
        root = Path(tmp)
        root.chmod(0o755)
        vhost = fixture(root)
        original = vhost.read_bytes()
        staged, signers = signed_releases(root)
        nginx = LabNginx(root)
        store = edge.EdgeStore(root / "edge")
        backend = start_backend(3000)
        process = None
        try:
            nginx.test()
            process = subprocess.Popen(nginx.nginx_command(),
                                       stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL)
            wait_status("/catalog", 200)
            master = (root / "nginx.pid").read_text()
            assert request("/catalog")[1]["strict-transport-security"] == HSTS
            stop_backend(*backend)
            backend = None
            wait_status("/catalog", 502)
            assert "Книжная змейка".encode() not in request("/catalog")[2]
            with store.locked():
                def adopt(sha):
                    return adoption.adopt(store, staged / sha, sha, signers,
                                          vhost, adoption.hash_bytes(original), nginx)

                # Invalid syntax and a syntactically valid but unservable asset.
                for sha in (C, D):
                    expect_error(lambda: adopt(sha), "ADOPTION_ROLLBACK_VERIFIED")
                    assert vhost.read_bytes() == original
                    assert vhost.stat().st_mode & 0o777 == 0o640
                    assert not os.path.lexists(store.current)
                    assert request("/_fallback/game.js")[0] == 502
                    assert request("/catalog")[0] == 502
                backup = adopt(A)
                assert backup.read_bytes() == original
                assert backup.stat().st_mode & 0o777 == 0o600
                assert_live(store, nginx, A)
                print("PASS: real first adoption with backend offline", flush=True)

                settings = store.settings / "config.json"
                settings.write_text('{"telegram_url":"https://t.me/tor_edge_fixture"}\n')
                persistent = settings.read_bytes()
                for sha in (B, C, D):
                    store.prepare(staged / sha, sha, signers)
                assert store.activate(B, nginx) == A
                assert_live(store, nginx, B)
                assert (store.releases / A / "site/game.js").read_bytes() != (
                    store.releases / B / "site/game.js").read_bytes()
                assert request("/_fallback/config.json")[2] == persistent
                print("PASS: real signed A-to-B switch and persistent settings", flush=True)

                for sha in (C, D):
                    expect_error(lambda: store.activate(sha, nginx), "EDGE_ROLLBACK_VERIFIED")
                    assert_live(store, nginx, B)
                    assert settings.read_bytes() == persistent
                assert store.activate(A, nginx) == B
                assert_live(store, nginx, A)
                print("PASS: real syntax, post-reload and explicit rollback", flush=True)

                # Simulate crash after pointer swap but before signal, then
                # crash after pointer restoration while new workers serve.
                store.switch_link(B)
                nginx.probe(A, store.releases / A)
                store.recover(A, B, nginx)
                assert_live(store, nginx, A)
                store.activate(B, nginx)
                store.switch_link(A)
                nginx.probe(B, store.releases / B)
                store.recover(A, B, nginx)
                assert_live(store, nginx, A)
                print("PASS: real recovery from disk/live generation mismatch", flush=True)

            backend = start_backend(3000)
            assert wait_status("/catalog", 200)[2] == b"catalog fixture"
            assert request("/readyz")[0] == 200
            assert request("/wp-login.php")[0] == 404
            assert request("/catalog")[0] == 200
            # Flush the managed log and verify independent delivery evidence.
            records = []
            for _ in range(30):
                log = root / "perimeter.log"
                records = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
                denied = any(r["allowed"] == "0" and r["status"] == "404"
                             and r["upstream_status"] in ("", "-") for r in records)
                allowed = any(r["allowed"] == "1" and r["status"] == "200"
                              and r["upstream_status"] == "200" for r in records)
                if denied and allowed:
                    break
                time.sleep(0.1)
            else:
                raise AssertionError("signed perimeter log lacks denial or upstream evidence")
            print("PASS: signed EDGE route changes, rollback and upstream evidence", flush=True)
            status, headers, body = request("/api/v1/books", "application/json")
            assert status == 503 and body == b'{"code":"PROVIDER_NOT_CONFIGURED"}'
            assert "application/json" in headers["content-type"]
            assert (root / "nginx.pid").read_text() == master
            assert process.poll() is None
            print("PASS: backend recovery, upstream API pass-through, same Nginx master", flush=True)
            interface_admission(root, vhost, store, nginx, staged)
            assert (root / "nginx.pid").read_text() == master
            print("DEPLOY-02b REAL TLS NGINX ACCEPTANCE PASSED", flush=True)
        except Exception:
            log = root / "error.log"
            if log.exists():
                print(log.read_text()[-12000:], flush=True)
            raise
        finally:
            if process is not None and process.poll() is None:
                process.terminate()
                process.wait(timeout=10)
            if backend is not None:
                stop_backend(*backend)


if __name__ == "__main__":
    main()

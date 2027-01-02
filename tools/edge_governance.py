#!/usr/bin/env python3
"""Read-only EDGE-02 gate for one TOR site file and the reviewed perimeter.

A strict topology is deliberate. Do not guess PCRE or expand an arbitrary
include on the operator's machine. Real location selection is tested by Nginx.
This check never installs a file and is not evidence about live workers.
"""
from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import sys

from adopt_edge_vhost import HOST, MAX_CONFIG, directives, parse, value
import check_ril_exposure as exposure
import check_ril_governance as guards
import check_ril_routes as routes
from generate_edge_routes import GENERATED, ROOT, route_pairs, render_http, public_pairs
from managed_edge_release import EdgeError

PERIMETER = "/etc/nginx/tor-perimeter"
MANAGED = "/var/lib/tor-edge/current"
HTTP = f"{PERIMETER}/nginx-http.conf"
PROXY = f"{PERIMETER}/nginx-proxy.conf"
FALLBACK = f"{MANAGED}/nginx-proxy.conf"
LOCAL = exposure.EXPECTED_UPSTREAM


def candidate(root=ROOT):
    """Build the isolated site in memory. Keep the staging noindex and TLS."""
    text = (root / "ops/install/pandaolate.conf").read_text(encoding="utf-8")
    if text.count(f"include {FALLBACK};") != 1:
        raise ValueError("unexpected template")
    return f"include {HTTP};\n" + text.replace(
        f"include {FALLBACK};", f"include {PROXY};\n        include {FALLBACK};")


def taxonomy(registry, classifier):
    rows = []
    for match in re.finditer(r"RouteRegistration::new\((.*?)\)", registry, re.S):
        fields = [x.strip() for x in match[1].strip().rstrip(",").split(",")]
        if len(fields) != 7:
            raise ValueError("unreviewed registry syntax")
        path, method, family = (json.loads(x) for x in fields[:3])
        if not re.fullmatch(r"/[A-Za-z0-9._/-]{0,95}", family):
            raise ValueError("unbounded family")
        if method in guards.WRITES and fields[-1] not in {"Write", "CostClass::ExpensiveRead"}:
            raise ValueError("unreviewed write cost")
        rows.append((path, method, family, *fields[3:]))
    indexes = re.findall(
        r'\(\s*Some\(\s*"([^"]+)"\s*\)\s*,\s*"([A-Z]+)"\s*,?\s*\)\s*=>\s*'
        r'(?:\{\s*)?Some\((\d+)\)', classifier)
    if (not rows or len(indexes) != len(rows)
            or len(set((p, m) for p, m, *_ in rows)) != len(rows)
            or sorted(int(i) for _, _, i in indexes) != list(range(len(rows)))
            or any(rows[int(i)][:2] != (p, m) for p, m, i in indexes)):
        raise ValueError("classifier does not resolve the ordered registry")
    return rows


def _loopback(entries):
    # The release executor checks readiness both directly and via local TLS.
    expected = [("allow", "127.0.0.1"), ("deny", "all"),
                ("proxy_pass", LOCAL), ("proxy_set_header", "Host", HOST)]
    return [e.words for e in entries] == expected and all(e.opening is None for e in entries)


def _proxy(entries):
    if any(e.opening is not None for e in entries):
        return False
    if directives(entries, "include") != [(PROXY,), (FALLBACK,)]:
        return False
    if directives(entries, "proxy_pass") != [(LOCAL,)]:
        return False
    if any(e.words[0] not in {
        "include", "proxy_pass", "proxy_http_version", "proxy_set_header",
        "proxy_connect_timeout", "proxy_read_timeout", "proxy_send_timeout",
        "proxy_buffering", "proxy_request_buffering", "proxy_redirect",
    } for e in entries):
        return False
    headers = directives(entries, "proxy_set_header")
    for name, val in (("x-forwarded-for", "$remote_addr"), ("x-real-ip", "$remote_addr"),
                      ("x-forwarded-proto", "https"), ("host", HOST), ("forwarded", "")):
        if [v for k, v in headers if k.lower() == name] != [val]:
            return False
    return True


def topology(text):
    """Reject alternate delivery before evaluating the public route map."""
    if len(text.encode()) > MAX_CONFIG:
        return {"site_size"}
    sites = parse(text)
    findings = set()
    if (directives(sites, "include") != [(HTTP,), (f"{MANAGED}/nginx-http.conf",)]
            or any(e.words not in (("server",), ("include", HTTP),
                                   ("include", f"{MANAGED}/nginx-http.conf")) for e in sites)):
        findings.add("http_includes")
    targets = []
    for entry in sites:
        if entry.words != ("server",):
            continue
        block = entry.children
        names = directives(block, "server_name")
        listen = directives(block, "listen")
        tls = any(args and args[0].rsplit(":", 1)[-1] == "443" and "ssl" in args
                  for args in listen)
        if names == [(HOST,)] and tls:
            targets.append(block)
            if any(row[0].rsplit(":", 1)[-1] != "443" or "ssl" not in row for row in listen):
                findings.add("mixed_listener")
        elif any(e.words[0] not in {"listen", "server_name", "return", "ssl_reject_handshake"}
                 or e.opening is not None for e in block):
            findings.add("alternate_server")
    if len(targets) != 1:
        return findings | {"dedicated_tls"}
    site = targets[0]
    if directives(site, "include") != [(f"{MANAGED}/nginx-server.conf",)]:
        findings.add("managed_server")
    locations = []
    for e in site:
        if e.words[0] != "location":
            if e.opening is not None or e.words[0] not in {
                "listen", "server_name", "ssl_certificate", "ssl_certificate_key",
                "ssl_protocols", "ssl_session_tickets", "server_tokens", "access_log",
                "add_header", "client_max_body_size", "client_header_timeout",
                "client_body_timeout", "keepalive_timeout", "gzip", "include",
            }:
                findings.add("server_directive")
            continue
        spec = tuple(value(t) for t in e.words[1:])
        locations.append(spec)
        if spec == ("/",):
            if not _proxy(e.children):
                findings.add("public_proxy")
        elif spec in {("=", "/readyz"), ("=", "/healthz")}:
            if not _loopback(e.children):
                findings.add("private_diagnostic")
        elif spec in {("=", "/metrics"), ("=", "/internal/metrics"), ("~", r"/\.")}:
            if [x.words for x in e.children] != [("return", "404")]:
                findings.add("private_denial")
        else:
            findings.add("unreviewed_location")
    if locations.count(("/",)) != 1 or len(set(locations)) != len(locations):
        findings.add("ambiguous_proxy")
    if ("=", "/readyz") not in locations:
        findings.add("local_readiness")
    return findings


def snapshot(text, root=ROOT):
    """No client values, raw configuration, route names or handler text in the report."""
    findings = topology(text)
    ordered = taxonomy(*[(root / name).read_text() for name in routes.CLASSIFIERS[1:]])
    pairs = route_pairs(root)
    if {(m, p) for p, m, *_ in ordered} != pairs or routes.check(root):
        findings.add("incomplete_taxonomy")
    if guards.check(root):
        findings.add("unverified_guard")
    if exposure.check_repository(root):
        findings.add("exposure_contract")
    actual = (root / GENERATED).read_text()
    if actual != render_http(pairs):
        findings.add("route_map_drift")
    proxy = (root / "ops/edge/nginx-proxy.conf").read_text()
    entries = parse(proxy)
    if (len(entries) < 3 or entries[0].words != ("default_type", "text/html")
            or entries[1].words != ("if", "($tor_edge_browser_miss", "=", "1)")
            or [e.words for e in entries[1].children] != [("return", "404", "$tor_edge_missing_html")]
            or entries[2].words != ("if", "($tor_edge_allowed", "=", "0)")
            or [e.words for e in entries[2].children] != [("return", "404")]
            or [e.words[0] for e in entries[3:]] != [
                "limit_req_status", "limit_req_dry_run", "limit_req_log_level",
                "limit_req", "limit_req", "access_log", "access_log", "access_log", "include", "include"]
            or directives(entries, "include") != [
                ("/etc/nginx/tor-error-track-enabled/collect.con[f]",),
                ("/etc/nginx/tor-crawler-enabled/collect.con[f]",)]
            or directives(entries, "limit_req_dry_run") != [("on",)]
            or directives(entries, "limit_req_status") != [("429",)]
            or directives(entries, "limit_req") != [
                ("zone=tor_edge_public_per_ip", "burst=80", "nodelay"),
                ("zone=tor_edge_auth_per_ip", "burst=8", "nodelay")]
            or directives(entries, "access_log") != [
                ("/var/log/nginx/tor-edge.log", "tor_edge_v1", "buffer=16k", "flush=1s"),
                ("/var/log/nginx/tor-security.log", "tor_security", "buffer=16k", "flush=1s"),
                ("/var/log/nginx/tor-wordpress-probe.log", "tor_wordpress_probe",
                 "if=$tor_edge_wordpress_probe")]):
        findings.add("proxy_contract")
    manifest = exposure.fingerprint(root)
    evidence = json.dumps([ordered, manifest, actual, proxy], sort_keys=True).encode()
    return {
        "schema": "tor.edge_governance.v1", "scope": "offline_site_and_repository",
        "bindings": manifest["route_bindings"], "pairs": len(pairs),
        "admitted": len(public_pairs(pairs)), "families": len({r[2] for r in ordered}),
        "costs": dict(Counter(r[-1] for r in ordered)),
        "routing_sha256": hashlib.sha256(evidence).hexdigest(),
        "findings": sorted(findings), "result": "BLOCK" if findings else "PASS",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--candidate", action="store_true")
    source.add_argument("--vhost", type=Path, help="restricted copy of one complete TOR site")
    args = parser.parse_args()
    try:
        if args.vhost:
            if args.vhost.stat().st_size > MAX_CONFIG:
                raise ValueError("site size")
            text = args.vhost.read_text(encoding="utf-8")
        else:
            text = candidate()
        report = snapshot(text)
    except (OSError, ValueError, TypeError, IndexError, KeyError, EdgeError):
        print('{"result":"BLOCK","findings":["inputs_unverified"]}')
        return 2
    print(json.dumps(report, sort_keys=True))
    return int(bool(report["findings"]))


if __name__ == "__main__":
    sys.exit(main())

"""One optional, serial HTTPS sampler. No command-line URL or origin override."""
import fcntl
import http.client
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import signal
import socket
import ssl
import time
from urllib.parse import quote, unquote
from xml.etree import ElementTree

ROOT = Path("/var/lib/tor-errors")
STATE = ROOT / "probe/state.json"
PUBLIC = ROOT / "public"
HOST = "pandaolate.ru"
BASE = "https://" + HOST
INDEX = "/sitemap.xml"
READY = "/readyz"
PAGE = re.compile(r"/(?:reader|books)/[1-9][0-9]{0,18}")
SHARD = re.compile(r"/sitemaps/(?:(?:books|chapters)/(?:0|[1-9][0-9]{0,4})|topics/(?:genre|tag|fandom))")
NS = "{http://www.sitemaps.org/schemas/sitemap/0.9}"
MIB = 1024 * 1024


def allowed(path):
    if PAGE.fullmatch(path):
        return int(path.split("/")[-1]) <= 9223372036854775807
    match = re.fullmatch(r"/catalog\?(?:genre|fandom|tag)=([a-zA-Z0-9_.~%-]+)", path)
    if not match or len(path) > 2416:
        return False
    raw = match[1]
    decoded = unquote(raw)
    return (decoded == decoded.strip() and decoded.isprintable()
            and len(decoded) <= 200 and quote(decoded, safe="") == raw)


def load(path):
    if path.resolve(strict=True) != path or not path.is_file():
        raise ValueError()
    with path.open("rb") as f:
        data = f.read(2*MIB + 1)
    if len(data) > 2*MIB:
        raise ValueError()
    obj = json.loads(data)
    if obj["version"] != 1:
        raise ValueError()
    return obj


def publish(path, obj, mode=0o600):
    data = json.dumps(obj, separators=(",", ":")).encode()
    if len(data) > 2*MIB:
        raise ValueError()
    tmp = path.with_suffix(".tmp")
    tmp.unlink(missing_ok=True)
    with tmp.open("xb") as f:
        f.write(data)
        f.flush()
        os.fchmod(f.fileno(), mode)
        os.fsync(f.fileno())
    os.replace(tmp, path)
    with_dir = os.open(path.parent, os.O_DIRECTORY)
    try:
        os.fsync(with_dir)
    finally:
        os.close(with_dir)


class Loopback(http.client.HTTPSConnection):
    def connect(self):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as raw:
            raw.settimeout(3)
            raw.connect(("127.0.0.1", 443))
            self.sock = ssl.create_default_context().wrap_socket(raw, server_hostname=HOST)


def timeout(*_):
    raise TimeoutError()


def request(path):
    xml = path == INDEX or SHARD.fullmatch(path)
    if path != READY and not xml and not allowed(path):
        raise ValueError()
    conn = Loopback(HOST, timeout=3)
    signal.setitimer(signal.ITIMER_REAL, 3)
    try:
        conn.request("GET", path, headers={"User-Agent": "TOR-PageDiagnostics/1.0", "Connection": "close"})
        with conn.getresponse() as r:
            mime = r.headers.get_content_type()
            robots = ",".join(r.headers.get_all("X-Robots-Tag", []))
            limit = 4*MIB if xml else 32768
            body = r.read(limit + 1) if r.status == 200 and path != READY else b""
            if xml and len(body) > limit:
                raise ValueError()
            return r.status, mime, robots, body[:limit]
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        conn.close()


class Metadata(HTMLParser):
    def __init__(self):
        super().__init__()
        self.canon = []
        self.robots = []
        self.title = False
        self.missing = False
        self.head_done = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag in ("title", "h1"):
            self.title = True
        if tag == "link" and "canonical" in (attrs.get("rel") or "").lower().split():
            self.canon.append(attrs.get("href"))
        if tag == "meta" and (attrs.get("name") or "").lower() == "robots":
            self.robots.append(attrs.get("content") or "")

    def handle_endtag(self, tag):
        if tag in ("title", "h1"):
            self.title = False
        if tag == "head":
            self.head_done = True

    def handle_data(self, data):
        if self.title and re.match(r"\s*(404\b|страница не найдена)", data, re.I):
            self.missing = True


def classify(path, response):
    code, mime, header, body = response
    if code == 404:
        return "remains", "404"
    if 300 <= code < 400:
        return "redirect", "redirect"
    if code != 200 or mime != "text/html":
        return "inconclusive", "inconclusive"
    meta = Metadata()
    meta.feed(body.decode("utf-8", "replace"))
    if meta.missing:
        return "inconclusive", "soft404"
    if not meta.head_done:
        return "inconclusive", "inconclusive"
    if re.search(r"\b(?:noindex|none)\b", ",".join([header] + meta.robots), re.I):
        return "available", "noindex"
    return "available", "ok" if meta.canon == [BASE + path] else "canonical"


def locations(response, index):
    code, mime, _, body = response
    if code != 200 or mime not in ("application/xml", "text/xml"):
        return None
    if b"<!" in body or b"\0" in body:
        return None
    try:
        root = ElementTree.fromstring(body.decode("utf-8"))
    except (UnicodeError, ElementTree.ParseError):
        return None
    if root.tag != NS + ("sitemapindex" if index else "urlset") or len(root) > 50000:
        return None
    urls = []
    for node in root:
        loc = node.findtext(NS + "loc") or ""
        if node.tag != NS + ("sitemap" if index else "url") or not loc.startswith(BASE + "/"):
            return None
        path = loc[len(BASE):]
        if not (SHARD.fullmatch(path) if index else allowed(path)):
            return None
        urls.append(path)
    return list(dict.fromkeys(urls))


def cycle(state, report, send, save, clock):
    # Reserve each attempt durably *before* opening a socket. Invalid and
    # failed calls, readiness and sitemap refresh all use the same budget.
    now = int(clock())
    times = state["times"] = [t for t in state["times"] if t > now - 3600]
    cache = {}
    unknown = (0, "", "", b"")

    def get(path, refresh=False):
        if not refresh and path in cache:
            return cache[path]
        if len(times) >= 50:
            return unknown
        times.append(int(clock()))
        save(state)
        try:
            result = send(path)
        except (OSError, ValueError, http.client.HTTPException):
            result = unknown
        if allowed(path):
            cache[path] = result
        return result

    if len(times) >= 45 or get(READY)[0] != 200:
        return None
    candidates = {}
    for day in report["days"].values():
        for key, row in day["rows"].items():
            path = key.partition("|")[0]
            if PAGE.fullmatch(path) and allowed(path):
                candidates[path] = max(candidates.get(path, 0), row["last"])
    previous = state["seen"]
    seen = {p: previous[p] for p in candidates if p in previous}
    state["seen"] = seen
    observed = sorted(candidates, key=lambda p: (seen.get(p, [0])[0], -candidates[p], p))
    checked = sampled = findings = 0
    defects = {}
    for path in observed:
        if checked >= 20 or len(times) >= 44:
            break
        last, _, retry = seen.get(path, (0, "", 0))
        if last >= candidates[path] and retry > now:
            continue
        outcome, _ = classify(path, get(path))
        seen[path] = [now, outcome, now + (7200 if outcome == "inconclusive" else 3600)]
        checked += 1
    index = get(INDEX)
    shards = locations(index, True)
    if shards:
        shard = shards[state["shard"] % len(shards)]
        urls = locations(get(shard), False)
        if urls is not None:
            start = state["offsets"].get(shard, 0) % max(len(urls), 1)
            suspect = {}
            for path in urls[start:]:
                if len(times) >= 48 or sampled >= 40:
                    break
                _, result = classify(path, get(path))
                sampled += 1
                if result not in ("ok", "inconclusive"):
                    suspect[path] = result
            if suspect:
                # A concurrent withdrawal must never become a defect. Even
                # surviving discrepancies are provisional without a generation.
                active = locations(get(INDEX, True), True) or []
                if shard in active:
                    current = locations(get(shard, True), False) or []
                    for path in suspect.keys() & set(current):
                        reason = suspect[path]
                        defects[reason] = defects.get(reason, 0) + 1
                        findings += 1
            # Bound cursor state independently of the size of the catalog.
            if len(state["offsets"]) >= 4096 and shard not in state["offsets"]:
                state["offsets"].pop(next(iter(state["offsets"])))
            state["offsets"][shard] = 0 if start + sampled >= len(urls) else start + sampled
        # Rotate even across empty or unavailable shards.
        state["shard"] = (state["shard"] + 1) % len(shards)
    save(state)
    return dict(version=1, updated=now, checked=checked, sampled=sampled, findings=findings, defects=defects,
                rows={p: v[:2] for p, v in seen.items()})


def main():
    signal.signal(signal.SIGALRM, timeout)
    for folder in [STATE.parent, PUBLIC, ROOT / "checks"]:
        if folder.resolve(strict=True) != folder:
            raise ValueError()
    lock = os.open(STATE.parent, os.O_DIRECTORY)
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    state = load(STATE) if os.path.lexists(STATE) else dict(
        version=1, times=[], seen={}, shard=0, offsets={})
    report = load(PUBLIC / "summary.json")
    if not 0 <= time.time() - report["updated"] < 1800:
        return
    summary = cycle(state, report, request, lambda s: publish(STATE, s), time.time)
    if summary:
        publish(ROOT / "checks/probes.json", summary, 0o640)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        raise SystemExit("TOR_ERROR_PROBE_UNAVAILABLE") from None

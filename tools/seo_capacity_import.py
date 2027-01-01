#!/usr/bin/env python3
"""Read-only, bounded import of successful isolated main SEO capacity jobs."""
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener
import zipfile

from release_ancestry import REPO, require_on_main, valid_sha
from seo_evidence import capacity, one

PREFIX = f"/repos/{REPO}/actions"
WORKFLOW = "tor-seo-capacity.yml"
WORKFLOW_PATH = f".github/workflows/{WORKFLOW}"
JOBS = {
    "seo-capacity": 200000,
    "seo-capacity-million": 1000000,
    "seo-capacity-five-million": 5000000,
}
MAX_ARCHIVE = 16 * 1024 * 1024
MAX_JSON = 4 * 1024 * 1024
FILES = {"before.txt": 32768, "after.txt": 32768,
         "sample-receipt.txt": 1024, "test.log": MAX_ARCHIVE}
DIGEST = re.compile(r"sha256:[a-f0-9]{64}\Z")
SAMPLE_FIELDS = {"sha", "chapters", "baseline_us", "mixed_us", "refresh_us",
                 "stored", "elapsed_us", "publication_us", "mock_us"}
ROW_FIELDS = {"sample", "run_id", "attempt", "artifact_id", "measured", "digest"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def number(n):
    require(type(n) is int and 0 < n < 2**63, "invalid identifier")
    return n


def epoch(value):
    require(isinstance(value, str), "missing timestamp")
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    require(parsed.tzinfo is not None, "missing timezone")
    return number(int(parsed.timestamp()))


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


class API:
    def __init__(self, token):
        require(re.fullmatch(r"[A-Za-z0-9_-]{8,256}", token), "invalid credential")
        self.token = token
        self.opener = build_opener(ProxyHandler({}), NoRedirect())

    def get(self, path, params=None):
        require(path.startswith(f"/repos/{REPO}/"), "unexpected API path")
        url = "https://api.github.com" + path
        if params:
            url += "?" + urlencode(params)
        request = Request(url, headers={
            "Authorization": "Bearer " + self.token,
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "tor-seo-capacity-import",
        })
        with self.opener.open(request, timeout=15) as response:
            raw = response.read(MAX_JSON + 1)
        require(len(raw) <= MAX_JSON, "oversized API response")
        data = json.loads(raw)
        require(isinstance(data, dict), "invalid API response")
        return data

    def download(self, artifact, destination):
        # The token is passed via stdin, not argv, logs or a writable config.
        # curl strips authorization on cross-host redirects; only HTTPS.
        url = f"https://api.github.com{PREFIX}/artifacts/{number(artifact['id'])}/zip"
        subprocess.run(["curl", "--disable", "--config", "-", "--fail", "--silent",
                        "--location", "--max-redirs", "3", "--proto", "=https",
                        "--proto-redir", "=https", "--noproxy", "*",
                        "--connect-timeout", "10", "--max-time", "60",
                        "--max-filesize", str(MAX_ARCHIVE), "--output",
                        str(destination), url],
                       input=f'header = "Authorization: Bearer {self.token}"\n',
                       text=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                       check=True, timeout=65)


def complete_rows(payload, key, *, bounded=False):
    rows = payload.get(key)
    count = payload.get("total_count")
    require(isinstance(rows, list) and len(rows) <= (20 if bounded else 100)
            and all(isinstance(row, dict) for row in rows)
            and type(count) is int and count >= 0
            and len(rows) == (min(count, 20) if bounded else count),
            "incomplete Actions response")
    return rows


def run_identity(run):
    sha = run.get("head_sha")
    require(valid_sha(sha) and run.get("path") == WORKFLOW_PATH
            and run.get("name") == "TOR isolated SEO capacity"
            and run.get("head_branch") == "main"
            and run.get("event") in ("schedule", "workflow_dispatch")
            and run.get("status") == "completed", "unexpected capacity run")
    repo, head = run.get("repository") or {}, run.get("head_repository") or {}
    rid = number(repo.get("id"))
    require(repo.get("full_name") == REPO and head.get("full_name") == REPO
            and head.get("id") == rid, "foreign repository")
    return sha, number(run.get("id")), number(run.get("run_attempt")), rid


def candidates(api, run, now):
    sha, run_id, attempt, rid = run_identity(run)
    jobs = complete_rows(api.get(f"{PREFIX}/runs/{run_id}/jobs",
                                  {"filter": "latest", "per_page": 100}), "jobs")
    artifacts = complete_rows(api.get(f"{PREFIX}/runs/{run_id}/artifacts",
                                       {"per_page": 100}), "artifacts")
    successful = {job["name"]: job for job in jobs
                  if job.get("name") in {"plan", *JOBS}
                  and job.get("status") == "completed" and job.get("conclusion") == "success"}
    require(all(sum(row.get("name") == name for row in jobs) <= 1
                for name in ("plan", *JOBS)), "ambiguous capacity job")
    if "plan" not in successful:
        return
    for name, tier in JOBS.items():
        # A failed larger tier must not conceal a successful smaller tier.
        if name not in successful:
            break
        if tier == 5000000 and run["event"] != "workflow_dispatch":
            raise ValueError("unapproved scheduled five-million tier")
        job = successful[name]
        job_attempt = number(job.get("run_attempt"))
        measured = epoch(job.get("completed_at"))
        require(job.get("run_id") == run_id and job.get("head_sha") == sha
                and job_attempt <= attempt and measured <= now,
                "job identity differs")
        artifact_name = f"tor-seo-capacity-{tier}-{sha}-attempt-{job_attempt}"
        matched = [a for a in artifacts if a.get("name") == artifact_name]
        require(len(matched) <= 1, "duplicate artifact")
        if not matched or matched[0].get("expired") is True:
            continue
        item = matched[0]
        origin = item.get("workflow_run") or {}
        require(item.get("expired") is False
                and number(item.get("size_in_bytes")) <= MAX_ARCHIVE
                and isinstance(item.get("digest"), str) and DIGEST.fullmatch(item["digest"])
                and origin.get("id") == run_id and origin.get("head_sha") == sha
                and origin.get("head_branch") == "main"
                and origin.get("repository_id") == rid
                and origin.get("head_repository_id") == rid, "artifact provenance differs")
        yield item, dict(run_id=run_id, attempt=job_attempt,
                         artifact_id=number(item.get("id")), measured=measured,
                         digest=item["digest"]), sha, tier


def unpack(archive, directory, item, identity, sha, tier):
    require(archive.stat().st_size == item["size_in_bytes"] <= MAX_ARCHIVE,
            "archive size differs")
    raw = archive.read_bytes()
    require(len(raw) == item["size_in_bytes"] <= MAX_ARCHIVE
            and "sha256:" + hashlib.sha256(raw).hexdigest() == item["digest"],
            "archive digest differs")
    directory.mkdir(mode=0o700)
    with zipfile.ZipFile(archive) as source:
        entries = source.infolist()
        require(len(entries) == len(FILES) and {e.filename for e in entries} == set(FILES),
                "unexpected ZIP inventory")
        for entry in entries:
            mode = (entry.external_attr >> 16) & 0xFFFF
            require(not entry.is_dir() and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                    and not entry.flag_bits & 1
                    and 0 < entry.file_size <= FILES[entry.filename], "unsafe ZIP entry")
            with source.open(entry) as stream:
                data = stream.read(FILES[entry.filename] + 1)
            require(len(data) == entry.file_size, "invalid ZIP entry size")
            (directory / entry.filename).write_bytes(data)
    for phase in ("before", "after"):
        one(rf"phase={phase} utc=\S+ sha={sha} chapters={tier} "
            rf"run={identity['run_id']} attempt={identity['attempt']}",
            (directory / f"{phase}.txt").read_text())
    log = (directory / "test.log").read_text()
    one(rf"DROP04D_LOAD_PASS chapters={tier} batches={tier // 500} seconds=[0-9]+\.[0-9]+", log)
    one(rf"AUTH_READ_SEO_LOAD_PASS catalog={tier} synthetic_dense={tier} real_deliveries=265 .+", log)
    sample = capacity(directory)
    require(sample["sha"] == sha and sample["chapters"] == tier, "receipt identity differs")
    row = dict(sample=sample, **identity)
    if "SEO_MANAGED_SOAK_PASS " in log:
        require(tier == 200000, "unexpected managed soak tier")
        row["soak"] = parse_soak(log)
    return row


SOAK_FIELDS = (
    "elapsed_us", "proofs", "reader_rounds",
    "baseline_toc_p95_us", "before_toc_p95_us", "after_toc_p95_us",
    "baseline_http_p95_us", "before_http_p95_us", "after_http_p95_us",
    "publication_before_us", "publication_after_us", "killed_connections", "reconnect_us",
)


def valid_soak(value):
    require(isinstance(value, dict) and set(value) == set(SOAK_FIELDS), "invalid soak")
    for field in SOAK_FIELDS:
        number(value[field])
    require(value["elapsed_us"] >= 600_000_000 and value["reader_rounds"] >= 60,
            "incomplete managed soak")
    return value


def parse_soak(log):
    values = one("SEO_MANAGED_SOAK_PASS seconds=600 " +
                 " ".join(field + r"=(\d+)" for field in SOAK_FIELDS), log)
    return valid_soak(dict(zip(SOAK_FIELDS, map(int, values))))


def valid_row(row, now):
    require(isinstance(row, dict) and (set(row) == ROW_FIELDS
                                      or set(row) == ROW_FIELDS | {"soak"}),
            "invalid saved record")
    for field in ("run_id", "attempt", "artifact_id", "measured"):
        number(row[field])
    require(row["measured"] <= now and isinstance(row["digest"], str)
            and DIGEST.fullmatch(row["digest"]), "invalid saved provenance")
    sample = row["sample"]
    require(isinstance(sample, dict) and set(sample) == SAMPLE_FIELDS
            and valid_sha(sample["sha"]) and sample["chapters"] in JOBS.values(),
            "invalid saved sample")
    for field in SAMPLE_FIELDS - {"sha"}:
        number(sample[field])
    require(9 <= sample["stored"] <= 33, "invalid worker sample")
    if "soak" in row:
        require(sample["chapters"] == 200000, "unexpected managed soak tier")
        valid_soak(row["soak"])
    return row


def retain(rows, now):
    by_id = {}
    for row in rows:
        valid_row(row, now)
        key = (row["run_id"], row["attempt"], row["sample"]["chapters"])
        require(key not in by_id or by_id[key] == row, "conflicting sample identity")
        by_id[key] = row
    ordered = sorted(by_id.values(), key=lambda row: (
        row["measured"], row["run_id"], row["attempt"]), reverse=True)
    return [row for tier in JOBS.values()
            for row in [r for r in ordered if r["sample"]["chapters"] == tier][:2]]


def collect(api, old, now):
    rows = retain(old, now)
    payload = api.get(f"{PREFIX}/workflows/{WORKFLOW}/runs",
                      {"branch": "main", "status": "completed", "per_page": 20})
    runs = complete_rows(payload, "workflow_runs", bounded=True)
    # Scan a bounded recent window, retaining verified older measurements.
    rejected = 0
    downloaded = 0
    seen = {row["artifact_id"]: row for row in rows}
    for run in runs:
        try:
            for item, identity, sha, tier in candidates(api, run, now):
                if identity["artifact_id"] in seen:
                    known = seen[identity["artifact_id"]]
                    require(all(known[k] == v for k, v in identity.items())
                            and known["sample"]["sha"] == sha
                            and known["sample"]["chapters"] == tier,
                            "previous artifact identity changed")
                    continue
                peers = [r for r in rows if r["sample"]["chapters"] == tier]
                if len(peers) == 2 and identity["measured"] < min(r["measured"] for r in peers):
                    continue
                if downloaded >= 6:
                    continue
                require_on_main(api.get, sha)
                downloaded += 1
                with tempfile.TemporaryDirectory() as tmp:
                    archive = Path(tmp) / "artifact.zip"
                    api.download(item, archive)
                    row = unpack(archive, Path(tmp) / "receipt", item, identity, sha, tier)
                rows = retain([*rows, row], now)
                seen[identity["artifact_id"]] = row
        except (ValueError, KeyError, TypeError, OSError, RuntimeError,
                subprocess.SubprocessError, zipfile.BadZipFile):
            rejected += 1
    return dict(checked_at=now, rejected=rejected, rows=rows)


def main():
    try:
        # Fixed operator-owned destination; no path or credentials from artifact.
        directory = Path("/var/lib/tor-seo/public/capacity-auto")
        require(directory.resolve(strict=True) == directory, "unsafe report directory")
        target = directory / "history.json"
        old = []
        if target.exists() or target.is_symlink():
            require(not target.is_symlink() and target.is_file()
                    and target.stat().st_size <= 8192, "unsafe prior report")
            old = json.loads(target.read_text())["rows"]
        credential = Path(os.environ["CREDENTIALS_DIRECTORY"]) / "github.token"
        token = credential.read_text().strip()
        require(len(token) <= 256, "invalid credential length")
        result = collect(API(token), old, int(time.time()))
        encoded = json.dumps(result, sort_keys=True).encode()
        require(len(encoded) <= 8192, "oversized history")
        with tempfile.NamedTemporaryFile(dir=directory, delete=False) as handle:
            name = Path(handle.name)
            handle.write(encoded)
            os.fchmod(handle.fileno(), 0o640)
        try:
            os.replace(name, target)
        finally:
            name.unlink(missing_ok=True)
        print(f"TOR_SEO_CAPACITY_IMPORT rows={len(result['rows'])} rejected={result['rejected']}")
        return 1 if result["rejected"] else 0
    except (ValueError, OSError, KeyError, TypeError, RuntimeError,
            subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        print(f"TOR_SEO_CAPACITY_IMPORT_FAILED {type(exc).__name__}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""BINARY-SIZE: isolated paired build and sustained PostgreSQL HTTP benchmark."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time
import tomllib

ROOT = Path(__file__).resolve().parents[1]
FEATURES = "s3-covers,s3-free,s3-paid,s3-chapter-import"
BINARIES = ("tor-web", "tor-migrate", "tor-trace-store", "tor-security")
# Pin the effective pre-optimization profile even after Cargo.toml changes.
# With debug=0 Cargo implicitly strips dependency debuginfo. Explicit "none"
# preserves those sections and inflates the baseline (run 51844040908).
REFERENCE = {
    "OPT_LEVEL": "3", "LTO": "false", "CODEGEN_UNITS": "16",
    "STRIP": "debuginfo", "PANIC": "unwind", "DEBUG": "0",
    "DEBUG_ASSERTIONS": "false", "OVERFLOW_CHECKS": "false",
    "INCREMENTAL": "false", "RPATH": "false", "SPLIT_DEBUGINFO": "off",
}
PROFILES = {
    "baseline": {},
    "thin": {"LTO": "thin", "STRIP": "symbols"},
    "fat": {"LTO": "fat", "STRIP": "symbols"},
    "thin-cgu1": {"LTO": "thin", "CODEGEN_UNITS": "1", "STRIP": "symbols"},
    "opt2": {"OPT_LEVEL": "2", "LTO": "thin", "CODEGEN_UNITS": "1", "STRIP": "symbols"},
    "size-s": {"OPT_LEVEL": "s", "LTO": "thin", "CODEGEN_UNITS": "1", "STRIP": "symbols"},
    "size-z": {"OPT_LEVEL": "z", "LTO": "thin", "CODEGEN_UNITS": "1", "STRIP": "symbols"},
}
APP = "postgresql://tor_app:tor-size-ci-app@127.0.0.1:5432/tor_ci"
MIGRATE = "postgresql://tor_migrator:tor-size-ci-migrate@127.0.0.1:5432/tor_ci"
ROUTES = (("/",) * 3 + ("/catalog",) * 4 + ("/api/v1/books",) * 3
          + ("/api/v1/search/books?q=Load&limit=20",) * 4
          + ("/books/1",) * 3 + ("/api/v1/books/1/toc?limit=20",) * 3)
HOST, PORT = "127.0.0.1", 3089
CLIENTS, REQUESTS = 8, 3000
WARMUP_REQUESTS = 200
ROUNDS = 3


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def percentile(values, p):
    if not values or not 0 < p <= 100:
        raise ValueError("invalid percentile")
    return sorted(values)[math.ceil(len(values) * p / 100) - 1]


def build_env(profile, environ):
    # The experiment never mutates Cargo.toml, Cargo.lock or the production
    # script. Freeze the original reference even if production adopts LTO.
    env = {k: v for k, v in environ.items()
           if not k.startswith("CARGO_PROFILE_RELEASE_") and
           k not in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC_WRAPPER",
                     "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTFLAGS",
                     "CARGO_BUILD_TARGET", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
                     "RUSTC", "CARGO_TARGET_DIR")}
    env.update(CARGO_TARGET_DIR=str(ROOT / "target"), CARGO_INCREMENTAL="0",
               CARGO_BUILD_JOBS="2", CARGO_NET_OFFLINE="true")
    env.update({"CARGO_PROFILE_RELEASE_" + k: v
                for k, v in (REFERENCE | PROFILES[profile]).items()})
    return env


def validate_manifest(manifest):
    # Package/build overrides could silently invalidate the frozen reference.
    release = manifest.get("profile", {}).get("release", {})
    require(not any(key in release for key in ("package", "build-override")),
            "release profile overrides require an explicit lab review")


def run(args, *, env=None, capture=False, input=None, timeout=60):
    return subprocess.run(args, cwd=ROOT, env=env, input=input, text=True,
                          capture_output=capture, check=True, timeout=timeout)


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def save_command(path, args, env=None, timeout=90):
    with path.open("w") as out:
        subprocess.run(args, cwd=ROOT, env=env, stdout=out,
                       stderr=subprocess.STDOUT, check=True, timeout=timeout)


def capabilities(binary, sha):
    env = {"PATH": os.environ["PATH"], "HOME": str(binary.parent)}
    expected = ("TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true "
                "s3-paid=true s3-chapter-import=true")
    require(run([str(binary), "--release-capabilities"], env=env, capture=True)
            .stdout.strip() == expected, "production capabilities changed")
    require(run([str(binary), "--release-sha"], env=env, capture=True)
            .stdout.strip() == sha, "release SHA changed")


def check_reference_sections(text):
    sections = set(re.findall(r"^\s*\[\s*\d+\]\s+(\.\S+)\s", text, re.MULTILINE))
    require({".text", ".symtab"} <= sections, "missing reference code or symbols")
    require(not any(s.startswith((".debug_", ".zdebug_")) for s in sections),
            "reference contains unexpected debug sections")


def elf_report(binary, report, *, reference=False):
    sizes = {"bytes": binary.stat().st_size}
    sections = report.with_suffix(".sections.txt")
    save_command(sections, ["readelf", "-SW", str(binary)])
    if reference:
        check_reference_sections(sections.read_text())
    save_command(report.with_suffix(".size.txt"), ["size", "-A", "-d", str(binary)])
    save_command(report.with_suffix(".dynamic.txt"), ["readelf", "-dW", str(binary)])
    return sizes


def timed_build(args, env, report, label):
    print("BINARY_SIZE_BUILD " + label, flush=True)
    stats = report / (label + ".time")
    log = report / (label + ".log")
    with log.open("w") as out:
        result = subprocess.run(
            ["/usr/bin/time", "-o", str(stats), "-f", "%e %U %S %M",
             "timeout", "--kill-after=30s", "65m", *args],
            cwd=ROOT, env=env, stdout=out, stderr=subprocess.STDOUT,
            timeout=4000, check=False)
    if result.returncode:
        print("\n".join(log.read_text(errors="replace").splitlines()[-35:]), flush=True)
        raise RuntimeError("build failed: " + label)
    elapsed, user, system, rss = stats.read_text().split()
    return {"wall_seconds": float(elapsed), "cpu_seconds": float(user) + float(system),
            "max_child_rss_kib": int(rss)}


def build(profile, work, evidence, sha):
    target = ROOT / "target"
    require(not os.path.lexists(target), "cold target required")
    env = build_env(profile, os.environ)
    directory = work / profile
    directory.mkdir()
    report = evidence / profile
    report.mkdir()
    times = {}
    try:
        # Use the exact release build command and production capability witness.
        times["tor-web"] = timed_build(["bash", "tools/build_tor_production_web.sh"],
                                       env, report, "tor-web")
        for package, binary in (("tor-migrations", "tor-migrate"),
                                ("tor-observability", "tor-trace-store"),
                                ("tor-security", "tor-security")):
            times[binary] = timed_build(
                ["cargo", "build", "--release", "--locked", "-p", package, "--bin", binary],
                env, report, binary)
        sizes = {}
        for binary in BINARIES:
            shutil.copy2(target / "release" / binary, directory / binary)
            sizes[binary] = elf_report(directory / binary, report / binary,
                                       reference=profile == "baseline")
        capabilities(directory / "tor-web", sha)
        if profile == "baseline":
            # Symbol inventory is measured BEFORE stripping. Top symbols are
            # diagnostic only, not a complete crate-level attribution.
            raw = run(["nm", "--defined-only", "--print-size", "--size-sort",
                       "--radix=d", "--demangle", str(directory / "tor-web")],
                      capture=True, timeout=120).stdout
            (report / "largest-symbols.txt").write_text(
                "\n".join(raw.splitlines()[-150:]) + "\n")
        write_json(report / "build.json", {"profile": PROFILES[profile],
                   "build": times, "binaries": sizes})
        return sizes, times
    finally:
        if target.is_dir() and not target.is_symlink():
            # Only the fresh disposable checkout's target; binaries retained
            # privately outside it so the next compile is cold.
            shutil.rmtree(target)


def stripped_copy(work, evidence, sha):
    directory = work / "strip"
    report = evidence / "strip"
    directory.mkdir()
    report.mkdir()
    sizes = {}
    started = time.monotonic()
    for binary in BINARIES:
        shutil.copy2(work / "baseline" / binary, directory / binary)
        run(["strip", "--strip-all", str(directory / binary)], timeout=120)
        sizes[binary] = elf_report(directory / binary, report / binary)
    capabilities(directory / "tor-web", sha)
    elapsed = time.monotonic() - started
    write_json(report / "build.json", {"profile": {"post_link": "strip --strip-all"},
                                       "strip_and_measure_seconds": elapsed,
                                       "binaries": sizes})
    return sizes


def sql(query, db="postgres"):
    return run(["/usr/lib/postgresql/18/bin/psql", "-X", "-v", "ON_ERROR_STOP=1",
                "-d", db], input=query, capture=True, timeout=120).stdout


def migrate(binary):
    run([str(binary)], env={"PATH": os.environ["PATH"], "HOME": str(binary.parent),
                           "DATABASE_URL": MIGRATE}, timeout=180)


def prepare_fixture(baseline):
    sql("""CREATE ROLE tor_migrator LOGIN PASSWORD 'tor-size-ci-migrate';
CREATE ROLE tor_app LOGIN PASSWORD 'tor-size-ci-app';
CREATE DATABASE tor_ci OWNER tor_migrator;""")
    sql("""REVOKE ALL ON DATABASE tor_ci FROM PUBLIC;
GRANT CONNECT ON DATABASE tor_ci TO tor_app;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT SELECT,INSERT,UPDATE,DELETE ON TABLES TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT USAGE,SELECT ON SEQUENCES TO tor_app;""", "tor_ci")
    migrate(baseline / "tor-migrate")
    # Same representative public catalog fixture as the existing HTTP lab.
    sql("""INSERT INTO books(id,source_identity,target_language,title,visibility,genres,tags,fandoms,access_level)
SELECT n,'ci:size:book:' || n,'ru','Load Test Book ' || n,'public',
       CASE WHEN n % 10 = 0 THEN ARRAY['fantasy'] ELSE ARRAY[]::text[] END,
       CASE WHEN n % 10 = 0 THEN ARRAY['fiction'] ELSE ARRAY[]::text[] END,
       CASE WHEN n % 20 = 0 THEN ARRAY['world'] ELSE ARRAY[]::text[] END, 'basic'
FROM generate_series(1,10000) n;
ANALYZE;""", "tor_ci")
    sql("CREATE DATABASE tor_size_template WITH TEMPLATE tor_ci OWNER tor_migrator;")


def reset_fixture():
    sql("DROP DATABASE tor_ci;")
    sql("CREATE DATABASE tor_ci WITH TEMPLATE tor_size_template OWNER tor_migrator;")
    sql("REVOKE ALL ON DATABASE tor_ci FROM PUBLIC; GRANT CONNECT ON DATABASE tor_ci TO tor_app;")


def server_env(work):
    return {"PATH": os.environ["PATH"], "HOME": str(work), "LANG": "C.UTF-8",
            "DATABASE_URL": APP, "TOR_DEMO_MODE": "0",
            "TOR_LISTEN_ADDR": f"{HOST}:{PORT}", "TOR_PUBLIC_ORIGIN": f"http://{HOST}:{PORT}",
            "TOR_AUTH_ENABLED": "0", "TOR_PAID_CHECKOUT_ENABLED": "0",
            "TOR_COVER_WORKER_ENABLED": "0", "TOR_CHAPTER_IMPORT_WORKER_ENABLED": "0",
            "TOR_SCHEDULED_RELEASE_WORKER_ENABLED": "0", "TOR_GUEST_PREFIX_WORKER_ENABLED": "0",
            "AWS_EC2_METADATA_DISABLED": "true"}


def get(connection, route):
    started = time.perf_counter()
    connection.request("GET", route)
    response = connection.getresponse()
    body = response.read()
    return response.status, body, (time.perf_counter() - started) * 1000


def wait_ready(process):
    started = time.perf_counter()
    while time.perf_counter() - started < 60:
        require(process.poll() is None, "server exited before readiness")
        conn = http.client.HTTPConnection(HOST, PORT, timeout=2)
        try:
            status, body, _ = get(conn, "/readyz")
            if status == 200 and body.strip() == b"ok":
                return (time.perf_counter() - started) * 1000
        except (OSError, http.client.HTTPException):
            pass
        finally:
            conn.close()
        time.sleep(0.1)
    raise RuntimeError("readiness timeout")


def load_client(index, requests=REQUESTS):
    conn = http.client.HTTPConnection(HOST, PORT, timeout=5)
    latencies = []
    try:
        for i in range(requests):
            route = ROUTES[(i + index) % len(ROUTES)]
            status, _, elapsed = get(conn, route)
            require(status == 200, "HTTP " + str(status) + " on " + route)
            latencies.append(elapsed)
    finally:
        conn.close()
    return latencies


def proc_status(pid):
    fields = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith(("VmRSS:", "VmHWM:")):
            name, value, _ = line.split()
            fields[name.rstrip(":")] = int(value)
    require(set(fields) == {"VmRSS", "VmHWM"}, "missing resident memory evidence")
    return fields


def proc_cpu(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def sample(profile, work, evidence, round_number):
    directory = work / profile
    reset_fixture()
    migrate(directory / "tor-migrate")
    log = evidence / profile / f"http-{round_number}.log"
    with log.open("w") as out:
        process = subprocess.Popen([str(directory / "tor-web")], cwd=ROOT,
                                   env=server_env(directory), stdout=out, stderr=subprocess.STDOUT)
        try:
            startup = wait_ready(process)
            # Fixed route distribution and warmup on each fresh DB clone.
            with ThreadPoolExecutor(max_workers=CLIENTS) as pool:
                list(pool.map(lambda i: load_client(i, WARMUP_REQUESTS), range(CLIENTS)))
                idle_rss = proc_status(process.pid)["VmRSS"]
                cpu_before = proc_cpu(process.pid)
                started = time.perf_counter()
                values = [value for result in pool.map(load_client, range(CLIENTS))
                          for value in result]
                elapsed = time.perf_counter() - started
                cpu_seconds = proc_cpu(process.pid) - cpu_before
            require(len(values) == CLIENTS * REQUESTS and process.poll() is None
                    and elapsed > 0 and cpu_seconds > 0,
                    "incomplete HTTP or CPU evidence")
            mem = proc_status(process.pid)
            return {"round": round_number, "requests": len(values), "errors": 0,
                    "elapsed_seconds": elapsed, "rps": len(values) / elapsed,
                    "p50_ms": percentile(values, 50), "p95_ms": percentile(values, 95),
                    "p99_ms": percentile(values, 99), "startup_ms": startup,
                    "warm_rss_kib": idle_rss, "peak_rss_kib": mem["VmHWM"],
                    "server_cpu_seconds": cpu_seconds,
                    "cpu_seconds_per_1000_requests": cpu_seconds * 1000 / len(values)}
        finally:
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


def summarize(candidate, sizes, timings, samples):
    rows = {}
    for profile, binaries in sizes.items():
        values = samples[profile]
        require(len(values) == ROUNDS
                and all(v["requests"] == CLIENTS * REQUESTS and v["errors"] == 0
                        and v["cpu_seconds_per_1000_requests"] > 0 for v in values),
                "complete sustained HTTP replicates required")
        row = {name: statistics.median(v[name] for v in values)
               for name in ("rps", "p50_ms", "p95_ms", "p99_ms", "startup_ms",
                            "warm_rss_kib", "peak_rss_kib", "server_cpu_seconds",
                            "cpu_seconds_per_1000_requests", "elapsed_seconds")}
        row["replicate_ranges"] = {
            key: {"min": min(v[key] for v in values), "max": max(v[key] for v in values)}
            for key in ("rps", "p95_ms", "p99_ms", "cpu_seconds_per_1000_requests", "peak_rss_kib")
        }
        row["requests_total"] = sum(v["requests"] for v in values)
        row["bytes"] = {name: item["bytes"] for name, item in binaries.items()}
        row["release_bytes"] = sum(row["bytes"][name] for name in BINARIES[:3])
        row["build_wall_seconds"] = sum(v["wall_seconds"] for v in timings.get(profile, {}).values())
        row["max_child_rss_kib"] = max((v["max_child_rss_kib"] for v in
                                         timings.get(profile, {}).values()), default=None)
        rows[profile] = row
    base = rows["baseline"]
    for row in rows.values():
        for key in ("release_bytes", "rps", "p95_ms", "p99_ms", "peak_rss_kib",
                    "cpu_seconds_per_1000_requests"):
            require(base[key] > 0, "missing baseline metric: " + key)
            row[key + "_delta_pct"] = (row[key] / base[key] - 1) * 100
    lines = ["## BINARY-SIZE-02: " + candidate, "",
             "| Profile | Release MiB | Web MiB | Security MiB | Build s | RPS | P95 ms | P99 ms | Peak RSS MiB | CPU s/1k GET |",
             "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for profile, row in rows.items():
        b = row["bytes"]
        lines.append(f"| {profile} | {row['release_bytes']/2**20:.2f} | {b['tor-web']/2**20:.2f} | "
                     f"{b['tor-security']/2**20:.2f} | {row['build_wall_seconds']:.1f} | "
                     f"{row['rps']:.1f} | {row['p95_ms']:.2f} | {row['p99_ms']:.2f} | "
                     f"{row['peak_rss_kib']/1024:.2f} | {row['cpu_seconds_per_1000_requests']:.4f} |")
    lines += ["", "| Profile | RPS min-max | P95 ms min-max | P99 ms min-max | CPU s/1k GET min-max |",
              "|---|---:|---:|---:|---:|"]
    for profile, row in rows.items():
        ranges = row["replicate_ranges"]
        columns = []
        for key in ("rps", "p95_ms", "p99_ms", "cpu_seconds_per_1000_requests"):
            low, high = ranges[key]["min"], ranges[key]["max"]
            columns.append(f"{low:.3f}-{high:.3f}")
        lines.append("| " + profile + " | " + " | ".join(columns) + " |")
    lines += ["", f"Median of {ROUNDS} balanced runs, {CLIENTS * REQUESTS} GET requests each, "
              f"{CLIENTS} closed-loop clients; {CLIENTS * WARMUP_REQUESTS} warmup GETs excluded.",
              "CPU metric counts tor-web process CPU only, not PostgreSQL or load generator.",
              "Synthetic PostgreSQL catalog; no VPS or S3 endpoint. Build times are cold after fetch,",
              "strip-only reuses baseline compilation (0 additional compile seconds).",
              "RSS of compiler is largest child, not whole process tree. Results are advisory,",
              "not full functional acceptance or production RPS.", ""]
    return rows, "\n".join(lines)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--candidate", required=True, choices=tuple(PROFILES)[1:])
    args = parser.parse_args()
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("RUNNER_OS") == "Linux" and os.geteuid() != 0
            and os.environ.get("PGHOST") == HOST and os.environ.get("PGPORT") == "5432"
            and os.environ.get("PGUSER") == "postgres"
            and os.environ.get("PGDATABASE") == "postgres"
            and os.environ.get("PGPASSWORD") == "tor-ci-postgres",
            "disposable GitHub-hosted CI only")
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        validate_manifest(tomllib.load(manifest))
    tmp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    work, evidence = tmp / "tor-size-work", tmp / "tor-size-evidence"
    work.mkdir(mode=0o700)
    evidence.mkdir()
    sha = run(["git", "rev-parse", "HEAD"], capture=True).stdout.strip()
    write_json(evidence / "metadata.json", {"sha": sha, "candidate": args.candidate,
               "jobs": 2, "reference": REFERENCE, "profiles": PROFILES, "features": FEATURES,
               "clients": CLIENTS, "requests_per_client": REQUESTS, "routes": ROUTES,
               "warmup_per_client": WARMUP_REQUESTS, "rounds": ROUNDS})
    for filename, cmd in (("rustc.txt", ["rustc", "-Vv"]), ("cargo.txt", ["cargo", "-V"]),
                          ("cpu.txt", ["lscpu"]), ("memory.txt", ["free", "-h"]),
                          ("disk.txt", ["df", "-h", str(ROOT)]),
                          ("lock.sha256", ["sha256sum", "Cargo.lock"])):
        save_command(evidence / filename, cmd)
    fetch_env = build_env("baseline", os.environ)
    fetch_env.pop("CARGO_NET_OFFLINE")
    run(["cargo", "fetch", "--locked", "--target", "x86_64-unknown-linux-gnu"],
        env=fetch_env, timeout=900)
    offline = build_env("baseline", os.environ)
    save_command(evidence / "dependencies-duplicates.txt",
                 ["cargo", "tree", "--locked", "--target", "x86_64-unknown-linux-gnu",
                  "-p", "tor-web", "--features", FEATURES, "-d"],
                 env=offline)
    save_command(evidence / "dependencies-features.txt",
                 ["cargo", "tree", "--locked", "--target", "x86_64-unknown-linux-gnu",
                  "-p", "tor-web", "--features", FEATURES, "-e", "features"],
                 env=offline)
    sizes, timings = {}, {}
    sizes["baseline"], timings["baseline"] = build("baseline", work, evidence, sha)
    sizes["strip"] = stripped_copy(work, evidence, sha)
    sizes[args.candidate], timings[args.candidate] = build(args.candidate, work, evidence, sha)
    run(["git", "diff", "--exit-code", "--", "Cargo.toml", "Cargo.lock"])
    prepare_fixture(work / "baseline")
    samples = {profile: [] for profile in sizes}
    order = list(sizes)
    for round_number in range(1, ROUNDS + 1):
        for profile in order:
            print(f"BINARY_SIZE_HTTP {profile} round={round_number}", flush=True)
            samples[profile].append(sample(profile, work, evidence, round_number))
            write_json(evidence / "http-samples.json", samples)
        order = order[1:] + order[:1]
    result, report = summarize(args.candidate, sizes, timings, samples)
    write_json(evidence / "comparison.json", result)
    (evidence / "comparison.md").write_text(report)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write(report)
    print(report, flush=True)
    print("TOR_BINARY_SIZE_LAB_OK " + args.candidate, flush=True)


if __name__ == "__main__":
    main()

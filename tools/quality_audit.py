"""Independent, advisory QUALITY-AUDIT-01 runner (Linux CI only)."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import time
import tomllib

VERSIONS = {
    "complexity": "0.0.25",
    "machete": "0.10.1",
    "geiger": "0.14.0",
    "squawk": "2.75.0",
}
DOWNLOADS = {
    "machete": (
        "https://github.com/bnjbvr/cargo-machete/releases/download/v0.10.1/"
        "cargo-machete-v0.10.1-x86_64-unknown-linux-musl.tar.gz",
        "785d381985140ffa172246d82089adeb7f2eb9c774d961c48f77a4494023afb5",
        "cargo-machete",
    ),
    "squawk": (
        "https://github.com/sbdchd/squawk/releases/download/v2.75.0/squawk-linux-x64",
        "def514307e277cb4cd3a9de2c5c7b8eb1b600d02466afe45266b55737a2d6cc0",
        "squawk",
    ),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_json(path, expected):
    data = json.loads(path.read_text())
    if not isinstance(data, expected):
        raise ValueError(f"Unexpected JSON root: {path.name}")
    return data


def machete_count(data, code):
    if set(data) - {"crates"}:
        raise ValueError("Unexpected machete report")
    rows = data.get("crates", [])
    if not isinstance(rows, list):
        raise ValueError("Invalid machete crates")
    count = 0
    for row in rows:
        if not isinstance(row.get("unused"), list):
            raise ValueError("Invalid unused dependency list")
        if not isinstance(row.get("manifest_path"), str):
            raise ValueError("Missing manifest")
        count += len(row["unused"])
    if code not in (0, 1) or bool(count) != bool(code):
        raise ValueError("Machete exit/report mismatch")
    return count


def squawk_count(data, code):
    for row in data:
        if not all(key in row for key in ("file", "rule_name", "level")):
            raise ValueError("Invalid Squawk finding")
    if code not in (0, 1) or bool(data) != bool(code):
        raise ValueError("Squawk exit/report mismatch")
    syntax = sum(row["rule_name"] == "syntax-error" for row in data)
    return len(data) - syntax, syntax


def check_squawk_index_control(data, code, expect_blocking_index):
    """Test the specific concurrent-index rule; keep every other warning."""
    _, syntax = squawk_count(data, code)
    blocking_index = any(row["rule_name"] == "require-concurrent-index-creation"
                         for row in data)
    if syntax or blocking_index != expect_blocking_index:
        raise ValueError("Squawk concurrent-index control failed")


def metrics_rows(data, source):
    rows = []
    if not isinstance(data.get("metrics"), dict):
        raise ValueError(f"Missing metrics: {source}")
    def visit(space):
        metrics = space.get("metrics", {})
        if space.get("kind") == "function":
            rows.append({
                "path": source,
                "name": space.get("name"),
                "line": space.get("start_line"),
                "cyclomatic": metrics.get("cyclomatic", {}).get("sum"),
                "cognitive": metrics.get("cognitive", {}).get("sum"),
            })
        for child in space.get("spaces", []):
            visit(child)
    visit(data)
    return rows


def geiger_gaps(files, stderr, source, target, registry):
    """Distinguish dep-info inputs from Rust units and retain coverage gaps."""
    counts = dict(non_rust_inputs=0, generated_rust=0, dependency_rust=0,
                  workspace_rust=0, unknown_inputs=0, parser_failures=0)
    for name in files:
        if not isinstance(name, str) or not name:
            raise ValueError("Invalid Geiger input")
        path = Path(name)
        if not path.is_absolute() or ".." in path.parts:
            raise ValueError("Unexpected Geiger input path")
        if not any(path.is_relative_to(root) for root in (source, target, registry)):
            counts["unknown_inputs"] += 1
        elif path.suffix not in (".rs", ".expr"):
            counts["non_rust_inputs"] += 1
        elif path.is_relative_to(source):
            counts["workspace_rust"] += 1
        elif path.is_relative_to(target):
            counts["generated_rust"] += 1
        else:
            counts["dependency_rust"] += 1
    counts["parser_failures"] = sum(line.startswith("Failed to parse file:")
                                    for line in stderr.splitlines())
    return counts


class Audit:
    def __init__(self, tool, work):
        self.tool = tool
        self.work = work.resolve()
        self.report = self.work / "report"
        self.src = self.work / "source"
        self.bin = self.work / "install/bin"
        for path in (self.report, self.src, self.bin):
            path.mkdir(parents=True, exist_ok=False)
        self.sha = os.environ["AUDIT_SHA"]
        self.summary = {"tool": tool, "version": VERSIONS[tool],
                        "sha": self.sha, "status": "incomplete", "steps": {}}
        self.env = os.environ.copy()
        self.env["PATH"] = str(self.bin) + os.pathsep + self.env["PATH"]
        self.env["CARGO_BUILD_JOBS"] = "2"
        self.env["CARGO_TARGET_DIR"] = str(self.work / "target")

    def run(self, name, args, cwd=None, accepted=(0,), seconds=300):
        start = time.monotonic()
        out = self.report / (name + ".stdout")
        err = self.report / (name + ".stderr")
        with out.open("wb") as stdout, err.open("wb") as stderr:
            code = subprocess.run(
                ["timeout", "--kill-after=10s", str(seconds), *map(str, args)],
                cwd=cwd or self.work, env=self.env, stdout=stdout, stderr=stderr,
                check=False,
            ).returncode
        self.summary["steps"][name] = {
            "exit": code, "seconds": round(time.monotonic() - start, 2),
        }
        if code not in accepted:
            raise RuntimeError(f"{name}: unexpected exit {code}; see retained logs")
        return out, code

    def snapshot(self):
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        if self.sha != actual or len(actual) != 40:
            raise RuntimeError("Unexpected checkout SHA")
        archive = self.work / "source.tar"
        with archive.open("wb") as stream:
            subprocess.run(["git", "archive", actual], stdout=stream, check=True)
        with tarfile.open(archive) as tar:
            tar.extractall(self.src, filter="data")
        archive.unlink()
        self.files = sorted(
            path for path in self.src.rglob("*")
            if path.is_file() and not path.is_symlink()
        )
        self.inventory = {path.relative_to(self.src).as_posix(): digest(path)
                          for path in self.files}
        (self.report / "input.json").write_text(json.dumps(self.inventory, indent=2))
        self.summary["snapshot_files"] = len(self.inventory)
        self.channel = tomllib.loads((self.src / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
        self.summary["rust_toolchain"] = self.channel

    def install(self):
        if self.tool in DOWNLOADS:
            url, sha, executable = DOWNLOADS[self.tool]
            target = self.work / "download"
            self.run("download", ["curl", "--fail", "--silent", "--show-error",
                                  "--location", "--retry", "3", url, "-o", target])
            if digest(target) != sha:
                raise RuntimeError("Analyzer SHA256 mismatch")
            self.summary["download_sha256"] = sha
            if self.tool == "machete":
                with tarfile.open(target) as tar:
                    members = [m for m in tar.getmembers()
                               if m.isfile() and Path(m.name).name == executable]
                    if len(members) != 1:
                        raise RuntimeError("Unexpected analyzer archive")
                    with tar.extractfile(members[0]) as stream:
                        (self.bin / executable).write_bytes(stream.read())
            else:
                shutil.copyfile(target, self.bin / executable)
            (self.bin / executable).chmod(0o755)
            return
        package = {"complexity": "rust-code-analysis-cli", "geiger": "cargo-geiger"}[self.tool]
        self.run("toolchain", ["rustup", "toolchain", "install", self.channel,
                              "--profile", "minimal"], seconds=300)
        self.run("install", ["cargo", "+" + self.channel, "install", "--locked",
                             "--root", self.bin.parent, "--version",
                             "=" + VERSIONS[self.tool], package], seconds=1500)

    def offline(self, name, executable, args, source=None, accepted=(0,)):
        # Third-party static binaries receive only a read-only input and bounded
        # report directory. No repository token, production services or network.
        container = "tor-quality-" + self.tool + "-" + name
        command = [
            "docker", "run", "--rm", "--name", container, "--network", "none",
            "--read-only", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
            "--cpus", "2", "--memory", "4g", "--pids-limit", "256",
            "--user", f"{os.getuid()}:{os.getgid()}",
            "--tmpfs", "/tmp:rw,nosuid,nodev,size=128m", "-e", "HOME=/tmp",
            "-v", f"{source or self.src}:/src:ro", "-v", f"{self.bin}:/tools:ro",
            "-v", f"{self.report}:/report:rw", "-w", "/src", "ubuntu:24.04",
            "/tools/" + executable, *args,
        ]
        try:
            return self.run(name, command, accepted=accepted, seconds=600)
        finally:
            subprocess.run(["docker", "rm", "-f", container],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)

    def check_version(self, out):
        if VERSIONS[self.tool] not in out.read_text():
            raise ValueError("Unexpected analyzer version")

    def complexity(self):
        source = self.work / "rust-only"
        paths = sorted(p for p in self.inventory if p.startswith("crates/") and p.endswith(".rs"))
        if not paths:
            raise ValueError("No Rust input")
        for path in paths:
            target = source / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(self.src / path, target)
        exe = "rust-code-analysis-cli"
        self.check_version(self.offline("version", exe, ["--version"])[0])
        fixture = self.work / "fixture"
        fixture.mkdir()
        (fixture / "probe.rs").write_text(
            "fn simple(x: bool) -> bool { x }\n"
            "fn branch(x: bool) -> bool { if x { true } else { false } }\n")
        controls = self.report / "controls"
        controls.mkdir()
        self.offline("control", exe, ["-m", "-p", "probe.rs", "-O", "json", "-o", "/report/controls"], fixture)
        probe = read_json(controls / "probe.rs.json", dict)
        rows = {r["name"]: r["cyclomatic"] for r in metrics_rows(probe, "probe.rs")}
        if not (isinstance(rows.get("simple"), (int, float))
                and isinstance(rows.get("branch"), (int, float))
                and rows["branch"] > rows["simple"]):
            raise ValueError("Complexity control failed")
        output = self.report / "metrics"
        output.mkdir()
        self.offline("scan", exe, ["-m", "-p", "crates", "-O", "json", "-o", "/report/metrics"], source)
        rows = []
        reports = {p.relative_to(output).as_posix(): p for p in output.rglob("*.json")}
        expected = {p + ".json" for p in paths}
        if set(reports) == {"src/" + p for p in expected}:
            reports = {p.removeprefix("src/"): v for p, v in reports.items()}
        missing = sorted(expected - set(reports))
        extra = sorted(set(reports) - expected)
        self.summary.update(input_rust_files=len(paths), reported_files=len(reports),
                            missing_files=missing, unexpected_files=extra)
        if missing or extra:
            raise ValueError("Incomplete Rust metrics inventory")
        for name, report in sorted(reports.items()):
            rows.extend(metrics_rows(read_json(report, dict), name.removesuffix(".json")))
        ranked = sorted(rows, key=lambda row: row["cyclomatic"] or 0, reverse=True)
        (self.report / "functions.json").write_text(json.dumps(ranked, indent=2))
        self.summary.update(functions=len(rows), control="passed")

    def machete(self):
        exe = "cargo-machete"
        self.check_version(self.offline("version", exe, ["--version"])[0])
        fixture = self.work / "fixture"
        (fixture / "src").mkdir(parents=True)
        (fixture / "Cargo.toml").write_text(
            '[package]\nname = "quality-fixture"\nversion = "0.1.0"\nedition = "2024"\n'
            '[dependencies]\nserde = "1"\n')
        lib = fixture / "src/lib.rs"
        lib.write_text("pub fn f() {}\n")
        args = ["--json", "--skip-target-dir", "--no-ignore"]
        for label, expected in (("unused-control", 1), ("used-control", 0)):
            if not expected:
                lib.write_text("pub use serde::Serialize;\n")
            out, code = self.offline(label, exe, args, fixture, (0, 1))
            if (self.report / (label + ".stderr")).read_text().strip():
                raise ValueError("Machete control emitted diagnostics")
            if machete_count(read_json(out, dict), code) != expected:
                raise ValueError("Machete control failed")
        members = tomllib.loads((self.src / "Cargo.toml").read_text())["workspace"]["members"]
        if not members or len(members) != len(set(members)):
            raise ValueError("Invalid workspace inventory")
        expected_manifests = {member + "/Cargo.toml" for member in members}
        actual_manifests = {p for p in self.inventory
                            if p.startswith("crates/") and p.endswith("/Cargo.toml")}
        if expected_manifests != actual_manifests:
            raise ValueError("Workspace and tracked manifest inventory disagree")
        results = []
        for index, member in enumerate(members):
            label = f"member-{index:02d}"
            out, code = self.offline(label, exe, args + [member], accepted=(0, 1))
            # The analyzer may print per-manifest errors and still exit zero.
            if (self.report / (label + ".stderr")).read_text().strip():
                raise ValueError("Machete member emitted diagnostics: " + member)
            data = read_json(out, dict)
            count = machete_count(data, code)
            for row in data.get("crates", []):
                reported = row["manifest_path"].removeprefix("/src/").removeprefix("./")
                if reported != member + "/Cargo.toml":
                    raise ValueError("Unexpected manifest in Machete report: " + reported)
            results.append({"member": member, "unused_candidates": count,
                            "result": data, "exit": code})
            (self.report / "workspace-results.json").write_text(json.dumps(results, indent=2))
        self.summary.update(unused_candidates=sum(r["unused_candidates"] for r in results),
                            workspace_members=len(members), member_reports=len(results),
                            coverage="one invocation per member; heuristic, no metadata resolution",
                            control="passed", metadata=False)

    def squawk(self):
        exe = "squawk"
        self.check_version(self.offline("version", exe, ["--version"])[0])
        fixture = self.work / "fixture"
        fixture.mkdir()
        (fixture / "unsafe.sql").write_text("CREATE INDEX example_idx ON public.items(id);\n")
        (fixture / "safe.sql").write_text("CREATE INDEX CONCURRENTLY example_idx ON public.items(id);\n")
        args = ["--reporter", "json", "--pg-version", "18.0"]
        for label, expected in (("unsafe", True), ("safe", False)):
            out, code = self.offline(label + "-control", exe,
                                     args + ["--no-assume-in-transaction", label + ".sql"],
                                     fixture, (0, 1))
            check_squawk_index_control(read_json(out, list), code, expected)
        paths = sorted(p for p in self.inventory if p.startswith("migrations/") and p.endswith(".sql"))
        if not paths:
            raise ValueError("No migrations")
        # SQLx normally wraps each migration in a transaction. Honor the explicit
        # no-transaction directive rather than applying one policy to all files.
        groups = {True: [], False: []}
        for path in paths:
            first = (self.src / path).read_text().splitlines()[:1]
            transactional = not (first and first[0].startswith("-- no-transaction"))
            groups[transactional].append(path)
        findings = syntax_errors = 0
        for transactional, batch in groups.items():
            if not batch:
                continue
            label = "transactional" if transactional else "nontransactional"
            flag = "--assume-in-transaction" if transactional else "--no-assume-in-transaction"
            out, code = self.offline(label, exe, args + [flag] + batch, accepted=(0, 1))
            data = read_json(out, list)
            lint, syntax = squawk_count(data, code)
            if any(row["file"].removeprefix("/src/").removeprefix("./") not in batch for row in data):
                raise ValueError("Unexpected migration in report")
            findings += lint
            syntax_errors += syntax
        self.summary.update(input_migrations=len(paths), lint_candidates=findings,
                            syntax_errors=syntax_errors, control="passed",
                            transactional=len(groups[True]), nontransactional=len(groups[False]))
        if syntax_errors:
            raise ValueError("Squawk could not parse every migration")

    def geiger(self):
        cargo = ["cargo", "+" + self.channel]
        self.check_version(self.run("version", cargo + ["geiger", "--version"], self.src)[0])
        manifest = self.src / "crates/web/Cargo.toml"
        self.run("fetch", cargo + ["fetch", "--locked", "--manifest-path", manifest],
                 self.src, seconds=600)
        # A virtual workspace manifest is not a valid Geiger root. The web
        # package is the composition root. This is host-target evidence only.
        out, code = self.run("scan", cargo + ["geiger", "--manifest-path", manifest,
                             "--frozen", "--all-features", "--all-dependencies",
                             "--include-tests", "--output-format", "Json", "--color", "never"],
                             self.src, accepted=(0, 1), seconds=1200)
        data = read_json(out, dict)
        packages = data["packages"]
        without = data["packages_without_metrics"]
        files = data["used_but_not_scanned_files"]
        if not isinstance(packages, list) or not packages:
            raise ValueError("Missing Geiger packages")
        if not isinstance(without, list) or not isinstance(files, list):
            raise ValueError("Invalid Geiger coverage")
        self.summary.update(root="tor-web", packages=len(packages),
                            packages_without_metrics=len(without),
                            used_but_not_scanned_files=len(files),
                            coverage="host target, all features, build/dev dependencies and tests",
                            scan_exit=code)
        if not any(pkg["package"]["id"]["name"] == "tor-web" for pkg in packages):
            raise ValueError("Missing Geiger composition root")
        if any(not isinstance(pkg.get("unsafety"), dict) or
               not isinstance(pkg["unsafety"].get("used"), dict) for pkg in packages):
            raise ValueError("Missing package usage counters")
        cargo_home = Path(self.env.get("CARGO_HOME", Path.home() / ".cargo"))
        gaps = geiger_gaps(files, (self.report / "scan.stderr").read_text(),
                           self.src, self.work / "target", cargo_home / "registry")
        self.summary["geiger_gaps"] = gaps
        if without or code or gaps["workspace_rust"] or gaps["unknown_inputs"]:
            raise ValueError("Incomplete Geiger metrics")
        if gaps["generated_rust"] or gaps["dependency_rust"] or gaps["parser_failures"]:
            print("::warning::Geiger has partial Rust coverage. See geiger_gaps in the summary.")

    def execute(self):
        try:
            self.snapshot()
            self.install()
            if self.tool != "geiger":
                self.run("container-image", ["docker", "pull", "ubuntu:24.04"], seconds=180)
                self.run("image-id", ["docker", "image", "inspect", "ubuntu:24.04", "--format", "{{.Id}}"])
            getattr(self, self.tool)()
            for path, sha in self.inventory.items():
                if digest(self.src / path) != sha:
                    raise RuntimeError("Snapshot changed: " + path)
            subprocess.run(["git", "diff", "--exit-code"], check=True)
            gaps = self.summary.get("geiger_gaps", {})
            partial = any(value for key, value in gaps.items() if key != "non_rust_inputs")
            self.summary["status"] = "partial" if partial else "complete"
        except Exception as exc:
            self.summary["error"] = str(exc)
            raise
        finally:
            (self.report / "summary.json").write_text(json.dumps(self.summary, indent=2) + "\n")
            if os.environ.get("GITHUB_STEP_SUMMARY"):
                # No code excerpts or security details in the public summary.
                public = {key: value for key, value in self.summary.items()
                          if key not in {"steps", "missing_files", "unexpected_files", "error"}}
                with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as stream:
                    stream.write("### Quality audit (advisory)\n\n")
                    for key, value in public.items():
                        stream.write(f"- {key}: {value}\n")
            print(self.tool, self.summary["status"], self.sha)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tool", choices=VERSIONS)
    parser.add_argument("work", type=Path)
    args = parser.parse_args()
    Audit(args.tool, args.work).execute()

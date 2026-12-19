"""Independent GLOBAL-06 browser and SQL/infrastructure evidence validation."""
from collections import Counter
import hashlib
from pathlib import Path
import re

from global_coverage_report import metric_total


def merged_ranges(ranges):
    result = []
    for start, end in sorted(ranges):
        if result and start <= result[-1][1]:
            result[-1][1] = max(result[-1][1], end)
        else:
            result.append([start, end])
    return result


def browser_union(inv, reports, root):
    root = root.resolve()
    expected = {}
    for row in inv["files"]:
        path = row["path"]
        if not path.startswith("crates/web/assets/") or Path(path).suffix not in {".js", ".mjs", ".cjs"}:
            continue
        file = root / path
        if row["mode"] not in {"100644", "100755"} or not file.is_file() or file.resolve() != file:
            raise ValueError("unsafe tracked browser source")
        data = file.read_bytes()
        units = len(data.decode("utf-8").encode("utf-16-le")) // 2
        expected[path] = {"sha256": hashlib.sha256(data).hexdigest(), "units": units}
    observed = {}
    unresolved = set()
    for profile, report in reports.items():
        if report["schema"] != "tor_browser_coverage_report_v1" or report["source_sha"] != inv["source_sha"]:
            raise ValueError("browser evidence source mismatch")
        rows = report["files"]
        if len(rows) != len(expected) or {row["path"] for row in rows} != set(expected):
            raise ValueError("incomplete or duplicate browser source inventory")
        if type(report["assets"]) is not int or report["assets"] != len(expected):
            raise ValueError("browser asset count mismatch")
        seen = covered_total = units_total = 0
        for row in rows:
            name = row["path"]
            meta = expected[name]
            if any(row[key] != value for key, value in meta.items()):
                raise ValueError("browser source digest or units mismatch")
            ranges = row["ranges"]
            if row["status"] == "observed_exact_source":
                if type(row["covered"]) is not int:
                    raise ValueError("invalid covered browser units")
                for pair in ranges:
                    if (not isinstance(pair, list) or len(pair) != 2 or
                            any(type(n) is not int for n in pair) or not 0 <= pair[0] < pair[1] <= meta["units"]):
                        raise ValueError("invalid browser range")
                if merged_ranges(ranges) != ranges:
                    raise ValueError("noncanonical browser ranges")
                count = sum(b - a for a, b in ranges)
                if row["covered"] != count:
                    raise ValueError("browser hit count mismatch")
                observed.setdefault(name, []).extend(ranges)
                seen += 1
                covered_total += count
                units_total += meta["units"]
            elif row["status"] in {"not_observed", "source_unavailable"}:
                if row["covered"] is not None or ranges:
                    raise ValueError("unobserved browser source claims hits")
                if row["status"] == "source_unavailable":
                    unresolved.add(name)
            else:
                raise ValueError("unknown browser source state")
        if (report["observed_assets"] != seen or report["unobserved_assets"] != len(expected) - seen
                or report["covered_utf16_units"] != covered_total
                or report["observed_source_utf16_units"] != units_total):
            raise ValueError("browser summary differs from file evidence")
        if seen == 0 or covered_total == 0:
            raise ValueError("empty browser execution: " + profile)
    files = []
    for name, meta in sorted(expected.items()):
        ranges = merged_ranges(observed.get(name, []))
        files.append({
            "path": name, **meta, "ranges": ranges,
            "covered": sum(b - a for a, b in ranges) if name in observed else None,
            "status": "observed_exact_source" if name in observed else
                      "source_unavailable" if name in unresolved else "not_observed",
        })
    return {
        "profiles": sorted(reports), "assets": len(files), "observed_assets": len(observed),
        "unobserved_assets": len(files) - len(observed),
        "observed_utf16_coverage": metric_total(
            sum(row["units"] for row in files if row["covered"] is not None),
            sum(row["covered"] for row in files if row["covered"] is not None),
        ),
        "total_source_utf16_units": sum(row["units"] for row in files),
        "files": files,
    }


SQL_CATEGORIES = {"sql_migration", "operator", "tooling", "ci", "test_infrastructure"}
MIGRATION = re.compile(r"migrations/[0-9]{12}_[a-z0-9_]+\.sql")
SQL_STATES = {"applied_both_lanes", "syntax_checked", "syntax_failed", "checker_unavailable",
              "checker_timeout", "not_measured"}


def sql_evidence(inv, report):
    if report["schema"] != "tor_global_sql_infra_v1" or report["source_sha"] != inv["source_sha"]:
        raise ValueError("SQL/infrastructure source mismatch")
    expected = {row["path"]: row for row in inv["files"] if
                row["category"] in SQL_CATEGORIES or row["path"].endswith(".sql")
                or row["path"].split("/")[0] in {"scripts", "deploy"}}
    files = report["files"]
    if len(files) != len(expected) or {row["path"] for row in files} != set(expected):
        raise ValueError("incomplete or duplicate SQL/infrastructure inventory")
    migrations = set()
    for row in files:
        name = row["path"]
        meta = expected[name]
        if row["blob"] != meta["blob"] or row["category"] != meta["category"]:
            raise ValueError("SQL/infrastructure source identity mismatch")
        if row["status"] not in SQL_STATES:
            raise ValueError("unknown SQL/infrastructure evidence state")
        if meta["category"] == "sql_migration" and name.endswith(".sql"):
            if not MIGRATION.fullmatch(name) or row["status"] != "applied_both_lanes":
                raise ValueError("unverified tracked migration")
            if row.get("fresh") is not True or row.get("upgrade") is not True:
                raise ValueError("missing migration lane")
            migrations.add(name)
        elif row["status"] == "applied_both_lanes" or row.get("fresh") or row.get("upgrade"):
            raise ValueError("nonmigration claims application")
    summary = {
        "scoped_paths": len(files), "tracked_migrations": len(migrations),
        "fresh_applied": len(migrations), "upgrade_applied": len(migrations),
        "file_states": dict(sorted(Counter(row["status"] for row in files).items())),
    }
    if not migrations or summary != report["summary"]:
        raise ValueError("SQL/infrastructure summary differs from evidence")
    return {"summary": summary, "files": files, "limitations": report["limitations"]}

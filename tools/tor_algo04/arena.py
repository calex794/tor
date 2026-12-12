"""Evidence-only PG18 comparison on actual migrated schema. Never run on live data."""
import json
import os
import re
import statistics
import subprocess
from collections import defaultdict
from pathlib import Path

APP = "postgresql://tor_app:isolated-app@127.0.0.1:5432/tor_ci"
MIGRATOR = "postgresql://tor_migrator:isolated-migrate@127.0.0.1:5432/tor_ci"
ROOT = Path(__file__).resolve().parents[2]
MANIFEST = json.loads((Path(__file__).parent / "queries.json").read_text())
QUERIES = MANIFEST["variants"]
NAMES = tuple(QUERIES)
SLOTS = ("home_featured", "home_promo_strip", "chapter_end_free", "book_detail_related")
CODES = {"admin": "11", "member": "22", "adult": "33", "pro": "44", "revoked": "55", "expired": "66"}
TIMING_TRIALS = 15
PROFILES = (
    ("small", 1000, 129, 2),
    ("dense100k", 100000, 129, 2),
    ("mixed100k", 100000, 1000, 300),
    ("unique100k", 100000, 1000, 1000),
    ("dense1m", 1000000, 129, 2),
    ("mixed1m", 1000000, 10000, 3000),
)
OUT = None


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def guard():
    expected = {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "pull_request",
        "GITHUB_REPOSITORY": "calex794/tor",
        "GITHUB_HEAD_REF": "i/tor-algo04-shared-candidates",
        "PGHOST": "127.0.0.1", "PGUSER": "postgres",
        "PGDATABASE": "postgres", "PGPASSWORD": "isolated-ci-only",
        "TEST_DATABASE_URL": APP, "MIGRATOR_URL": MIGRATOR,
    }
    require(all(os.environ.get(k) == v for k, v in expected.items()), "not isolated CI")
    require(os.environ.get("PGPORT", "5432") == "5432", "unexpected port")


def psql(sql, db=APP):
    args = ["psql", "-X", "-A", "-t", "-q", "-v", "ON_ERROR_STOP=1",
            "-P", "pager=off", "-P", "footer=off", "-d", db]
    r = subprocess.run(args, input=sql, text=True, capture_output=True, timeout=600)
    if r.returncode:
        # The entire input and database are synthetic; don't upload raw server logs.
        raise RuntimeError("psql failed: " + r.stderr[-2000:])
    return r.stdout.strip()


def verify_source():
    source = ROOT / "crates/ads/src/repositories/editorial/serving.rs"
    actual = subprocess.check_output(["git", "hash-object", str(source)], text=True).strip()
    require(actual == MANIFEST["baseline_blob"], "baseline source drift")
    sql = re.search(r'let rows=sqlx::query\("(WITH [\s\S]*?)"\)\s*\.bind\(viewer', source.read_text())
    require(sql is not None and sql.group(1) == QUERIES["a0"], "not exact baseline")
    require(NAMES == ("a0", "a1", "a2", "a4", "a5", "a5b", "a6"), "unexpected variants")
    for q in QUERIES.values():
        require(q.count("LIMIT (CASE WHEN") == 1 and q.count("cohort_size") >= 3, "lost rotation or limit")


def reset():
    psql("DROP DATABASE tor_ci WITH (FORCE);", "postgres")
    psql("CREATE DATABASE tor_ci TEMPLATE tor_ci_algo_empty OWNER tor_migrator;", "postgres")
    require(psql("SELECT current_database(),current_user;") == "tor_ci|tor_app", "wrong database")


def seed(n, c, u, spread_duplicates=False):
    require(12 <= n and 1 <= u <= c and u < n - 2, "invalid fixture size")
    mapping = f"CASE WHEN g<={u} THEN g ELSE 1 END"
    if spread_duplicates:
        mapping = f"1+((g-1)%{u})"
    elif (c, u) == (129, 2):
        mapping = "CASE WHEN g=129 THEN 2 ELSE 1 END"
    values = ",".join(f"('{role}','{code}')" for role, code in CODES.items())
    slots = ",".join(f"('{s}')" for s in SLOTS)
    # Use real constraints and the editorial administrator trigger. The fixture
    # seeds campaigns directly (not command/audit history); this is a read benchmark.
    psql(f"""
BEGIN;
INSERT INTO books(source_identity,target_language,title,visibility,access_level,genres,tags,fandoms,admin_hold,visibility_status)
SELECT 'ci:algo:'||g,'ru','Book '||g,'public',
       CASE g WHEN 7 THEN 'adult' WHEN 8 THEN 'pro_adult' ELSE 'basic' END,
       CASE WHEN g=11 THEN ARRAY[]::text[] WHEN g IN (9,10) THEN ARRAY['sci-fi'] ELSE ARRAY['fantasy'] END,
       CASE WHEN g IN (10,{n}) THEN ARRAY['system'] ELSE ARRAY['alchemy'] END,
       ARRAY['ci'],g=5,CASE WHEN g=6 THEN 'hidden' ELSE 'active' END
FROM generate_series(1,{n}) g;
INSERT INTO users(email_normalized,display_name,password_hash,adult_enabled)
SELECT 'algo-'||r||'@example.invalid','Algo '||r,'$argon2id$fixture',r='adult'
FROM (VALUES {values}) v(r,code);
INSERT INTO sessions(token_hash,user_id,created_at,expires_at,revoked_at)
SELECT decode(repeat(code,32),'hex'),u.id,
       CASE WHEN r='expired' THEN now()-interval '2 days' ELSE now() END,
       CASE WHEN r='expired' THEN now()-interval '1 day' ELSE now()+interval '1 day' END,
       CASE WHEN r='revoked' THEN now() END
FROM (VALUES {values}) v(r,code)
JOIN users u ON u.email_normalized='algo-'||r||'@example.invalid';
INSERT INTO account_roles(user_id,role)
SELECT id,'administrator' FROM users WHERE email_normalized='algo-admin@example.invalid';
INSERT INTO user_level_grants(user_id,level,source,granted_by_user_id)
SELECT p.id,'pro_adult','moderation',a.id FROM users p,users a
WHERE p.email_normalized='algo-pro@example.invalid' AND a.email_normalized='algo-admin@example.invalid';
INSERT INTO rec_preference_accounts(user_id)
SELECT id FROM users WHERE email_normalized='algo-member@example.invalid' ON CONFLICT DO NOTHING;
INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
SELECT u.id,b.id,true,1,now()+CASE WHEN b.source_identity='ci:algo:3' THEN interval '1 day' ELSE interval '-1 day' END
FROM users u,books b WHERE u.email_normalized='algo-member@example.invalid'
AND b.source_identity IN ('ci:algo:3','ci:algo:4');
SELECT set_config('tor.editorial_session',repeat('11',32),true);
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT b.id,s.slot,'active',now()-interval '1 day',now()+interval '1 day',
       CASE WHEN g>{u} OR ({u}=2 AND g<{c}) THEN 100 ELSE (g%4)*25 END,
       2,a.id
FROM generate_series(1,{c}) g CROSS JOIN (VALUES {slots}) s(slot)
JOIN books b ON b.source_identity='ci:algo:'||({mapping})
CROSS JOIN users a WHERE a.email_normalized='algo-admin@example.invalid';
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT b.id,s.slot,x.status,now()+x.lo*interval '1 day',now()+x.hi*interval '1 day',100,2,a.id
FROM (VALUES {slots}) s(slot) CROSS JOIN
(VALUES ('draft',-1,1),('paused',-1,1),('ended',-1,1),('active',1,2),('active',-2,-1)) x(status,lo,hi)
CROSS JOIN books b CROSS JOIN users a
WHERE b.source_identity='ci:algo:{n-1}' AND a.email_normalized='algo-admin@example.invalid';
COMMIT;
""")
    psql("ANALYZE;", MIGRATOR)
    require(psql("SELECT count(*) FROM books;") == str(n), "catalog size mismatch")
    require(psql("SELECT count(*) FROM rec_materializable_books;") == str(n-2), "visibility fixture mismatch")
    require(psql("SELECT count(*) FROM editorial_campaigns WHERE status='active' AND starts_at<=now() AND ends_at>now();")
            == str(c*len(SLOTS)), "active count mismatch")
    raw = psql("""SELECT c.id,c.revision,b.id,b.title,c.priority,c.slot,
       split_part(b.source_identity,':',3),c.status,
       (c.starts_at<=now() AND c.ends_at>now())
       FROM editorial_campaigns c JOIN books b ON b.id=c.book_id ORDER BY c.id;""")
    campaigns = []
    for line in raw.splitlines():
        ident, rev, bid, title, pri, slot, ordinal, status, in_window = line.split("|")
        campaigns.append((int(ident), int(rev), int(bid), title, int(pri), slot,
                          int(ordinal), status, in_window == "t"))
    require(len(campaigns) == (c+5)*len(SLOTS), "campaign fixture mismatch")
    require(len({x[6] for x in campaigns if x[7]=="active" and x[8]}) == u,
            "unique-book count mismatch")
    users = dict(line.split("|") for line in psql(
        "SELECT split_part(split_part(email_normalized,'@',1),'-',2),id FROM users WHERE email_normalized LIKE 'algo-%';"
    ).splitlines())
    hosts = dict(line.split("|") for line in psql(
        f"SELECT split_part(source_identity,':',3),id FROM books WHERE source_identity IN ('ci:algo:{n}','ci:algo:5','ci:algo:1','ci:algo:3');"
    ).splitlines())
    return campaigns, users, hosts


def oracle(campaigns, role, slot, host, bucket):
    # Independent deterministic fixture oracle, not the SQL baseline:
    # strict ordered receipt equality, exact dedup winner, scope, ACL and rotation.
    if role in ("revoked", "expired") or host == "5" or (role == "member" and host == "3"):
        return []
    best = {}
    for row in campaigns:
        ident, rev, bid, title, pri, current_slot, ordinal, status, in_window = row
        if current_slot != slot or status != "active" or not in_window or ordinal in (5,6):
            continue
        if ordinal == 7 and role not in ("adult","pro"):
            continue
        if ordinal == 8 and role != "pro":
            continue
        if role == "member" and ordinal == 3:
            continue
        if host is not None and ordinal == int(host):
            continue
        if slot == "chapter_end_free" and ordinal == 9:
            continue
        if bid not in best or (-pri,ident) < (-best[bid][4],best[bid][0]):
            best[bid] = row
    groups = defaultdict(list)
    for row in sorted(best.values(), key=lambda x:(-x[4],x[0])):
        groups[row[4]].append(row)
    result = []
    for group in groups.values():
        if slot == "home_promo_strip":
            offset = bucket % len(group)
            group = group[offset:] + group[:offset]
        result.extend("|".join(map(str,row[:4])) for row in group)
    return result[:40 if slot=="home_promo_strip" else 4]


def emit(lines, name, phase, trial, args):
    command = f"EXECUTE {name}({args});"
    if phase == "plan":
        command = "EXPLAIN (ANALYZE,BUFFERS,SETTINGS,FORMAT JSON,TIMING OFF) " + command
    lines.extend([
        "SAVEPOINT bench;", f"\\echo BEGIN {name} {phase} {trial}",
        "\\set ON_ERROR_STOP off", "\\timing on", command, "\\timing off",
        "\\if :ERROR", "\\echo RESULT error :SQLSTATE", "ROLLBACK TO SAVEPOINT bench;",
        "\\else", "\\echo RESULT ok 00000", "\\endif", "\\set ON_ERROR_STOP on",
        "\\echo END", "RELEASE SAVEPOINT bench;",
    ])


def decode_output(raw):
    bucket = None
    samples = []
    current = None
    for line in raw.splitlines():
        if line.startswith("BUCKET "):
            bucket = int(line.split()[1])
        elif line.startswith("BEGIN "):
            require(current is None, "nested sample")
            _, name, phase, trial = line.split()
            current = {"variant":name,"phase":phase,"trial":int(trial),"rows":[]}
        elif current is not None:
            if line.startswith("CACHE_HIT "):
                current["cache_hit"] = line.split()[1] == "t"
            elif line.startswith("RESULT "):
                _, current["status"], current["sqlstate"] = line.split()
            elif line == "END":
                require("status" in current, "missing status")
                if current["status"]=="ok":
                    require("client_ms" in current, "missing psql timing")
                    if current["phase"]=="plan":
                        current["plan"] = json.loads("\n".join(current.pop("rows")))[0]
                samples.append(current)
                current = None
            elif line.startswith("Time:"):
                m = re.match(r"Time:\s+([\d.]+)\s+ms",line)
                require(m is not None, "unexpected timing format")
                current["client_ms"] = current.get("client_ms", 0.0) + float(m.group(1))
            elif line not in ("Timing is on.","Timing is off."):
                current["rows"].append(line)
    require(bucket is not None and current is None, "incomplete transcript")
    return bucket,samples


def run_case(campaigns, users, hosts, n, role, slot, host, timed, label):
    user = users[role] if role!="guest" else "NULL"
    digest = f"decode(repeat('{CODES[role]}',32),'hex')" if role!="guest" else "NULL"
    args = f"{user},'{slot}',{hosts[host] if host else 'NULL'},{digest}"
    lines = [
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
        "SET LOCAL statement_timeout='750ms';", "SET LOCAL lock_timeout='75ms';",
        "SET LOCAL plan_cache_mode='auto';",
        "SELECT floor(extract(epoch FROM now())/300)::bigint AS bucket \\gset",
        "\\echo BUCKET :bucket",
    ]
    for name,q in QUERIES.items():
        lines.append(f"PREPARE {name}(bigint,text,bigint,bytea) AS {q};")
    if timed:
        for i,name in enumerate(NAMES):
            emit(lines,name,"warmup",i,args)
        for trial in range(1,TIMING_TRIALS+1):
            start = (trial-1)%len(NAMES)
            for name in NAMES[start:]+NAMES[:start]:
                emit(lines,name,"timing",trial,args)
        for name in reversed(NAMES):
            emit(lines,name,"plan",1,args)
    else:
        for name in NAMES:
            emit(lines,name,"correctness",1,args)
    lines += ["COMMIT;"]
    bucket,samples = decode_output(psql("\n".join(lines)))
    expected_count = len(NAMES)*((TIMING_TRIALS+2) if timed else 1)
    require(len(samples)==expected_count, "missing samples")
    expected = oracle(campaigns,role,slot,host,bucket)
    for s in samples:
        s["case"] = label
        if s["status"] == "ok" and s["phase"] != "plan":
            s["equivalent"] = s["rows"] == expected
        elif s["status"] == "error":
            s["equivalent"] = None
    return {"case":label,"role":role,"slot":slot,"host_ordinal":host,
            "bucket":bucket,"expected_rows":expected,"samples":samples}


def bad(sample, profile):
    if sample["status"] == "ok":
        return sample.get("equivalent") is False
    # Baseline timeouts at scale are evidence, not permission to hide a candidate failure.
    return (sample["variant"]!="a0" or profile=="small"
            or sample["sqlstate"] not in ("57014","55P03"))


def summarize(profile, reports):
    groups = defaultdict(list)
    for report in reports:
        for s in report["samples"]:
            groups[(report["case"],s["variant"])].append(s)
    summary = []
    for (case,name),samples in groups.items():
        timed = [s for s in samples if s["phase"]=="timing"]
        ok = [s["client_ms"] for s in timed if s["status"]=="ok"]
        plans = [s["plan"] for s in samples if "plan" in s]
        entry = {
            "profile":profile,"case":case,"variant":name,"timing_trials":len(timed),
            "timing_successes":len(ok),"client_median_ms":statistics.median(ok) if ok else None,
            "client_max_ms":max(ok) if ok else None,
            "errors":[{"phase":s["phase"],"trial":s["trial"],"sqlstate":s["sqlstate"]}
                      for s in samples if s["status"]!="ok"],
            "mismatches":sum(s.get("equivalent") is False for s in samples),
        }
        if plans:
            entry["explain_execution_ms"] = plans[0].get("Execution Time")
            entry["shared_hit_blocks"] = plans[0]["Plan"].get("Shared Hit Blocks")
            entry["shared_read_blocks"] = plans[0]["Plan"].get("Shared Read Blocks")
        summary.append(entry)
    return summary


def main():
    global OUT
    guard()
    verify_source()
    OUT = Path(os.environ["RUNNER_TEMP"])/"tor-algo04"
    OUT.mkdir(exist_ok=True)
    (OUT/"manifest.json").write_text(json.dumps(MANIFEST,indent=2)+"\n")
    (OUT/"pg-config.txt").write_text(psql("SELECT version(); SHOW shared_buffers; SHOW max_parallel_workers; SHOW max_parallel_workers_per_gather; SHOW dynamic_shared_memory_type;")+"\n")
    psql("CREATE DATABASE tor_ci_algo_empty TEMPLATE tor_ci OWNER tor_migrator;", "postgres")
    summaries = []
    rejected = False
    for profile,n,c,u in PROFILES:
        reset()
        campaigns,users,hosts = seed(n,c,u)
        cases = [
            ("guest_featured","guest","home_featured",None,True),
            ("guest_strip","guest","home_promo_strip",None,True),
            ("guest_chapter","guest","chapter_end_free",str(n),True),
            ("member_featured","member","home_featured",None,True),
            ("member_strip","member","home_promo_strip",None,True),
            ("adult_featured","adult","home_featured",None,False),
            ("pro_featured","pro","home_featured",None,False),
            ("revoked_featured","revoked","home_featured",None,False),
            ("held_host","guest","chapter_end_free","5",False),
            ("member_related","member","book_detail_related",str(n),False),
            ("expired_featured","expired","home_featured",None,False),
            ("promoted_host","guest","book_detail_related","1",False),
            ("hidden_host","member","book_detail_related","3",False),
        ]
        reports = []
        for label,role,slot,host,timed in cases:
            report = run_case(campaigns,users,hosts,n,role,slot,host,timed,label)
            reports.append(report)
            rejected |= any(bad(s,profile) for s in report["samples"])
            (OUT/f"{profile}.json").write_text(json.dumps(
                {"catalog":n,"active_campaigns_per_slot":c,"unique_books":u,"cases":reports},
                indent=2)+"\n")
            print(f"{profile} {label}: {len(report['samples'])} samples",flush=True)
        summaries += summarize(profile,reports)
        (OUT/"summary.json").write_text(json.dumps(summaries,indent=2)+"\n")
    # Keep every sample even if a candidate is disqualified.
    (OUT/"verdict.json").write_text(json.dumps({"candidate_or_contract_failure":rejected})+"\n")
    require(not rejected,"one or more candidates failed correctness or timeout gates")


if __name__ == "__main__":
    main()

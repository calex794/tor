"""Original live REC SQL oracle for every synthetic actor, before HTTP."""
import json
import os
import subprocess
from pathlib import Path


def psql(sql):
    return subprocess.check_output(
        ["psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1",
         os.environ["TEST_DATABASE_URL"]],
        input=sql, text=True,
    )


source = Path("crates/recommendations/src/repositories/feedback/discovery.rs")
cte = source.read_text().split('r#"', 1)[1].split('"#;', 1)[0]
actors = [("guest", "NULL")]
for line in psql("""
SELECT split_part(email_normalized,'-',4),id
FROM users WHERE email_normalized LIKE 'home-load-reader-%@example.invalid'
ORDER BY id;
""").splitlines():
    key, uid = line.split("|")
    actors.append((str(int(key.split("@")[0])), str(int(uid))))
assert len(actors) == 501 and len(dict(actors)) == 501
sql = """
BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
SET LOCAL statement_timeout='5s';
PREPARE ref(bigint,bigint,bigint,bigint) AS
SELECT json_build_array(id,revision) FROM (
""" + cte + """
 SELECT b.id,(COALESCE(p.feedback_epoch,0)*$4+COALESCE(f.revision,0)) AS revision
 FROM rec_actor_books b
 LEFT JOIN rec_preference_accounts p ON p.user_id=$1
 LEFT JOIN rec_book_preferences f ON f.user_id=p.user_id AND f.book_id=b.id
 WHERE ($2::bigint IS NULL OR b.id<>$2)
 AND NOT(COALESCE(f.hidden,false) AND f.expires_at>now())
 ORDER BY b.created_at DESC,b.id DESC LIMIT $3
) q;
"""
for key, actor in actors:
    sql += f"\\echo ACTOR {key}\nEXECUTE ref({actor},NULL,10,1000000000);\n"
result = {}
for line in psql(sql + "ROLLBACK;").splitlines():
    if line.startswith("ACTOR "):
        key = line[6:]
        result[key] = []
    else:
        result[key].append(json.loads(line))
assert len(result) == 501 and all(len(v) == 10 for v in result.values())
Path(os.environ["HOME_REC_FEED_ORACLE"]).write_text(json.dumps(result) + "\n")

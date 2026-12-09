# PERF-STATIC-11b — async resource cost candidates

Extend the existing pinned, isolated ast-grep pilot rather than adding a
new scanner, workflow, runtime dependency or release gate. Four new direct
syntax rules complement the original five:

| Rule | Review question |
|---|---|
| tor-http-s3-client-in-async | Is a qualified reqwest/S3 client constructed repeatedly in a request/worker rather than reused? Is reqwest::get avoiding a shared client? |
| tor-sync-lock-like-in-async | Does an exact lock().unwrap()/expect() shape perform a potentially blocking acquisition on a Tokio thread? |
| tor-spawn-blocking-in-loop | Are the submissions bounded and joined, and does capacity stay held until the blocking work ends? |
| tor-begin-awaited-in-loop | Is an awaited begin-like method opening avoidable per-item transactions, or is per-item durability intentional? |

17 exact positive controls across nine rules and zero negative findings
are mandatory. Negative examples include synchronous client setup,
client clones, ordinary async locking, one transaction outside a loop,
one offload outside a loop, and closures separated from their enclosing
async/loop scopes. All fixtures are parsed, never run.

The rules are warnings, not typed proofs. Client construction during
async bootstrap may be correct; lock/begin are lexical method names,
not resolved types; bounded spawn_blocking and per-object commits can be
required. Alias imports, indirect calls and macros may evade the rules.
This stage does not establish that a guard or transaction crosses await.
Do not globally suppress valid names or rewrite code based on findings.

After #1451 lands, its exact-base delta uses the same validator rule
inventory for both sides, so these rules inherit automatic PR comparisons
without requiring a manual count baseline. Existing context reporting
still groups SQLx/S3 loop effects; all nine direct rule counts appear
in the structural report. Next stage: scope-aware guard/transaction
lifetime review plus runtime evidence, retaining immutable S3 proof,
financial locks and durable checkpoint requirements.

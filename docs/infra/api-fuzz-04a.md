# FUZZ-04A — source-derived attack surface review queue

Baseline main 598c1830882d6e7adb77e3d26f8470666c333a20. Current RIL guard registry has 485
distinct method/template/source/handler bindings, 482 unique method/path
operations, 410 paths and 70 registration source modules. 261 GET,
219 POST, 3 PUT, 1 PATCH, 1 DELETE bindings. Duplicate method/path
bindings are intentionally preserved (e.g. demo and PG modes).

Run at repository root:
    python3 tools/fuzz_surface_inventory.py > /tmp/tor-fuzz-surface.json
    python3 -m unittest discover -s tests/architecture -p test_fuzz_surface_inventory.py

The tool checks the existing RIL taxonomy, extracts actual literal route
bindings using existing RIL parser and requires exact equality with
reviewed guard registry. Every row enters the pending review queue.
Risk is preliminary conservative triage: all write and nonpublic bindings
and high-risk public GET handlers P0-review, other public GET P1-review.
This is not vulnerability severity or a claim that every POST mutates state.

The Rust lexical scan emits source locations for HTTP extractors,
serialization, archive/compression, XML, media, crypto, remote objects,
filesystem/operator and URL signals. It uses the existing production-prefix
convention, skips obvious standalone tests, never reads environment values,
does not make requests or output source text. It can miss aliases, macros,
multiline calls, alternate cfg layouts and inputs without these signals.
False positives require review. It does not resolve callers or prove
external reachability. Candidate counts will be measured by executing on
the actual checkout, not estimated from repository size.

FUZZ-04B must explicitly account for browser parsers and WebCrypto,
edge/proxy handling, implicit HEAD and middleware, asynchronous imports/
workers, external S3 responses, database records and operator input.
Review and map candidates to owner, input source, production limits,
actual reachable function, impact and target/passport or documented
exclusion. Do not equate complete literal route inventory with complete
attack surface. No new Rust dependencies, app changes, workflow changes,
deployment or new fuzz engine. Existing architecture discovery runs tests.

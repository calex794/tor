# Native PostgreSQL 18 in required CI

The native migration pilot passed on PostgreSQL 18.7 (init+start 1,835 ms; zero Docker pulls). Expand the same fresh, non-root, loopback-only PG18 helper to REC current/historical, reading analytics, runtime reading/commerce, reader and cover browsers, and F02 search load. Nine of sixteen PostgreSQL service jobs now use the preinstalled server, with matching manual wrappers. The matrix remains exactly foundation/reading/commerce and current/historical. Empty service image disables Docker for the two native runtime shards; foundation stays on Ubuntu 24.04 and uses its existing official image.

Seven service jobs remain containerized: runtime foundation, all three paid/private lanes, the two recovery jobs, and S3 Cover Build. The last intentionally stays on Ubuntu 24.04 to preserve the existing required exact production profile startup proof. The deployment workflow remains unchanged. No extra job or duplicated production build is introduced for a few seconds of saving.

Each native cluster uses a fresh RUNNER_TEMP directory, SCRAM, one of the checked-in disposable test credentials, PG18 client/server checks, loopback only, verified startup timing, and unconditional cleanup. No sudo, Docker or package install for native PG startup. Existing browser setup and signed APT mirror fallback are preserved; the latter supports Noble and Resolute with their own signed suites. Separate Ubuntu 26 Rust cache keys prevent sharing compiled dependencies across incompatible distributions. Existing test commands, matrix axes, required job names, release checks, and fixture data remain unchanged.

Acceptance: validate all nine real native lanes and exact job parity with manual wrappers; verify all seven container lanes and aggregate required acceptance. Compare runner setup plus test duration with previous CI, not just initdb startup. Cold caches and browser dependency differences may affect total time. Expected reduction: 16 to 7 service pulls per full integration run; no claim of actual aggregate savings until measured. No mirror publication or production change.

Runner inventory: https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2604-Readme.md
Conditional services: https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax

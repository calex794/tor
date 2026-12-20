# Native PostgreSQL 18 pilot

One existing required suite (migrations) and its matching manual wrapper use the explicit ubuntu-26.04 hosted runner with preinstalled PostgreSQL 18. No other CI lane, selector, required-check receipt, matrix axis, deployment job, or production configuration changes.

The helper creates a new non-root cluster in RUNNER_TEMP, authenticates with the existing disposable test password using SCRAM, binds only to 127.0.0.1:5432, checks the actual server and client major, logs locale/version and measured init+start time, then stops the cluster even when the unchanged migration contract fails. No package install, system service, Docker pull, registry access, or sudo is needed by the helper. Unexpected host or version fails closed; no fallback to another major.

Acceptance: compare the previous containerized migration lane with this one at the same main source and verify the full fresh and historical upgrade witness. Review timing including container initialization/runner setup. Only after a successful pilot consider moving the other non-Docker-dependent suites. This reduces required-CI service pulls from 16 to 15 if accepted; the remaining Docker lanes are deliberately unchanged. No mirror is published in this pilot.

Official runner inventory: https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2604-Readme.md

"""Exercise post-commit retention with actual SSH, signatures and real services."""

import os
from pathlib import Path

from hosted_vm_acceptance import (
    LAB, ROOT, database_witness, secrets_witness, need, executor,
)
from security_companion_vm import command, require_ok


def accept(transport, key, shas, db, credentials):
    need(os.geteuid() == 0 and os.environ.get("GITHUB_ACTIONS") == "true"
         and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
         and (LAB / "approved-checkout").is_file()
         and transport.HOST == "127.0.0.1" and transport.PORT == 22222
         and transport.verify_release(shas["H"]).returncode == 0,
         "retention acceptance is disposable loopback VM only")
    helper = "/usr/local/sbin/tor-release-retention"
    need(Path(helper).read_bytes() == (ROOT / "ops/release-retention.py").read_bytes(),
         "signed release did not provision exact retention receiver")
    need(transport.run("sudo -n -l " + helper).returncode == 0
         and transport.run("sudo -n " + helper + " arbitrary").returncode != 0,
         "retention sudo rule not fixed")
    pid = executor.service_pid()
    active, previous, older = (shas[x] for x in "HGF")
    store = executor.TOR / "releases"
    old = store / shas["A"]
    need(old.is_dir(), "expected older release fixture")
    # Prepared-only upload has no installed copy and must survive cleanup.
    prepared = "1" * 40
    staged = executor.TOR / "incoming/v2" / prepared
    need(not staged.exists() and not (store / prepared).exists(), "unexpected fixture")
    need(transport.run("mkdir -m 700 " + str(staged) + "; touch " +
                       str(staged / "tor-web")).returncode == 0, "prepare fixture")
    plan = LAB / "retention-plan"
    data = ("TOR_RELEASE_RETENTION 1\n" + active + "\n" + previous + "\n" +
            older + "\n").encode()
    plan.write_bytes(data)
    require_ok("ssh-keygen", "-Y", "sign", "-f", str(key),
               "-n", "tor-release-retention-v1", str(plan))
    sig = plan.with_suffix(".sig").read_bytes()

    def deliver(payload):
        return command("ssh", "-T", "-p", str(transport.PORT), *transport.options(),
                       transport.DEST, "sudo -n " + helper,
                       input=str(len(sig)).encode() + b"\n" + sig + payload, timeout=180)

    refused = deliver(data + b"\n")
    need(refused.returncode != 0 and old.is_dir(), "invalid plan pruned a release")
    result = deliver(data)
    if result.returncode:
        print(result.stdout.decode("ascii", "replace")[:2000], flush=True)
    need(result.returncode == 0 and b"TOR_RELEASE_RETENTION_OK" in result.stdout,
         "signed post-commit cleanup failed")
    need({p.name for p in store.iterdir() if p.is_dir()} == {active, previous, older},
         "retention did not keep exactly three fixture releases")
    need(staged.is_dir() and not (executor.TOR / "incoming/v2" / active).exists(),
         "cleanup removed prepared-only input or retained installed duplicate")
    need(executor.service_pid() == pid and database_witness() == db
         and secrets_witness() == credentials
         and transport.verify_release(active).returncode == 0,
         "retention affected live site, database or credentials")
    print("TOR_RELEASE_RETENTION_VM_OK", flush=True)

# Local network observation before a future TOR home ingress

This is an optional Linux operator-side check for the topology in [home ingress examples](../../ops/home-ingress/README.md). It is not the offline proposed-topology validator `home_network_preflight.py`, and neither authorizes deployment.

Only on a machine explicitly selected by the operator, from a reviewed checkout, run:

```sh
python3 tools/home_local_network_observe.py --role home
python3 tools/home_local_network_observe.py --role edge
```

Choose the appropriate role, not both indiscriminately. No remote connections, SSH, privileged command, configuration changes or key inspection are performed. The tool executes three fixed local commands: IPv4 addresses and routes (`ip -j -4`), and numeric TCP/UDP listeners (`ss -H -n -l -t -u`). Reported findings are fixed booleans. It does not emit addresses, interface names, route contents or command diagnostics. Command failure, warning on stderr, invalid or oversized output yields unavailable evidence, never clearance.

- Exit 1: `BLOCKED_REVIEW` or `MANUAL_REVIEW_REQUIRED`, depending on findings. Even a conflict-free observation never returns success/clearance.
- Exit 2: unavailable or malformed evidence. No report is a successful deployment decision.
- Optional `--output` creates a new local file at mode 0600, refuses an existing file or final symlink. Choose a private operator-controlled directory and do not commit reports.

The fixed proposed IPv4 tunnel subnet and port are `10.88.0.0/30` and UDP 51820. Existing tunnel configuration can legitimately flag a conflict: this is a pre-activation observation, not a health check. Legacy loopback TOR/PG on the edge is a review finding, not permission to stop services. IPv6 routes, policy rules, firewalls, NAT/CGNAT, process ownership, authenticated peers, remote reachability and real throughput are not established. The post-capture size bound is an output limit, not a claim of a bounded subprocess memory allocator.

Repository CI uses synthetic fixtures and mocked commands only:

```sh
python3 -m unittest discover -s tests/architecture -p test_home_local_network_observe.py
```

No actual home machine or VPS has been inspected by this candidate.

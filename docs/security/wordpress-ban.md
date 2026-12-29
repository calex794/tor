# SEC-OBS-04 — WordPress probe ban

TOR does not run WordPress. The managed public proxy rejects explicit WordPress
root routes and the same routes under /wordpress; /wp-json is now a scanner
signature too. Matching uses the normalized URI, not a query string or a
User-Agent. Generic unknown routes and ordinary TOR routes do not generate
ban events. The existing EDGE and SECURITY log schemas remain unchanged.

A separate private, unbuffered log at /var/log/nginx/tor-wordpress-probe.log
contains only a direct IP, timestamp, fixed event name and HTTP status.
The optional Fail2ban jail bans after one 404 event for 24 hours, using
nftables TCP ports 80 and 443 only. It never bans a whole ASN/subnet, reads
forwarded headers, touches SSH, or changes the existing Nginx admission or
rate-limit policy other than rejecting the added WordPress routes.

## One-time operator activation after deploying the signed release

Use only on a directly exposed HTTP(S) VPS. Do not enable behind a CDN,
reverse proxy or shared gateway without a separate real-peer/firewall review:
the firewall must see the actual client, not the gateway. Confirm trusted
real-IP configuration and preserve the operator's Fail2ban ignoreip policy.
The jail deliberately inherits that policy and enables ignoreself. Shared
public addresses can still affect multiple users; the ban is time-limited.

1. Review nginx -T for the new log and confirm that the normal Nginx
   logrotate wildcard covers it (logrotate -d /etc/logrotate.conf).
   Do not add a duplicate rotation rule. Keep the private log restricted.
2. Install distro fail2ban and nftables if absent. Verify that
   /etc/fail2ban/action.d/nftables-multiport.conf exists.
3. From an independently approved checkout of the deployed SHA, install the
   two files below as root-owned 0644. Do not run downloaded scripts as root.

       install -o root -g root -m 0644 ops/security/fail2ban/filter.d/tor-wordpress.conf /etc/fail2ban/filter.d/
       install -o root -g root -m 0644 ops/security/fail2ban/jail.d/tor-wordpress.local /etc/fail2ban/jail.d/
       fail2ban-client -t
       systemctl enable --now fail2ban
       fail2ban-client reload
       fail2ban-client status tor-wordpress

4. Validate the filter with fail2ban-regex using synthetic IPv4 and IPv6
   documentation-address fixtures. Confirm the jail's ignoreip and effective
   action. From an authorized disposable external test peer, request a
   WordPress route and verify that the peer is banned and that a separate
   ordinary peer can still read TOR. Never use your own administrative
   address as a test source. A ban follows log processing, not the same
   request; concurrent requests can arrive before it takes effect.

Disable/rollback only this jail: fail2ban-client stop tor-wordpress, remove its
jail.d file, reload Fail2ban. An EDGE rollback to a version without the marker
must also disable this jail; do not retain an orphaned log watcher. Do not
delete unrelated firewall rules or jails.

The release automatically provides the marker after rollout, but does NOT
install packages, change root permissions, enable Fail2ban or apply live IP
bans. The existing signed receiver is unchanged. The operator must activate
the jail once. The normal logrotate configuration and actual network/firewall
topology cannot be established from the Git checkout alone.

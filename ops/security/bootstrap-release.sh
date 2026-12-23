#!/bin/bash
# TOR security companion: one-time root-approved narrow receiver installation.
set -euo pipefail
umask 077
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[[ $EUID == 0 && $# == 1 && $1 =~ ^[0-9a-f]{40}$ ]]
sha=$1
id tor-deploy >/dev/null
guard=/usr/local/sbin/tor-release-ancestry
signers=/etc/tor/tor-release-allowed-signers
helper=/usr/local/sbin/tor-security-install
rule=/etc/sudoers.d/tor-security-install
[[ ! -L "$guard" && $(stat -c '%U:%G:%a:%h' "$guard") == root:root:755:1 ]]
[[ ! -L "$signers" && $(stat -c '%U:%G:%a:%h' "$signers") == root:root:644:1 ]]
python3 -I "$guard" "$sha" --main-only
visudo -c >/dev/null
[[ ! -L "$helper" && ! -L "$rule" ]]
if [[ -e "$helper" ]]; then
    grep -Fxq 'NAMESPACE = "tor-security-release-v1"' "$helper"
fi
if [[ -e "$rule" ]]; then
    grep -Fxq '# TOR security companion: fixed stdin-only helper' "$rule"
fi
tmp=$(mktemp -d /root/.tor-security-bootstrap.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
curl --disable --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --max-time 30 --retry 2 \
    "https://raw.githubusercontent.com/calex794/tor/$sha/ops/security/install-release.py" -o "$tmp/helper"
python3 -I -m py_compile "$tmp/helper"
printf '%s\n' \
    '# TOR security companion: fixed stdin-only helper' \
    'tor-deploy ALL=(root) NOPASSWD: NOLOG_INPUT: NOLOG_OUTPUT: /usr/local/sbin/tor-security-install ""' > "$tmp/sudoers"
chmod 0440 "$tmp/sudoers"
visudo -cf "$tmp/sudoers" >/dev/null
install -o root -g root -m 0755 "$tmp/helper" "$helper"
install -o root -g root -m 0440 "$tmp/sudoers" "$rule"
visudo -c >/dev/null
echo 'TOR_SECURITY_RELEASE_BOOTSTRAPPED'

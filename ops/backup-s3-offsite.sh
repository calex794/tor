#!/usr/bin/env bash
# TOR_MANAGED_BACKUP_V1
# I-11/DR-03: operator or approved managed service, never CI.
set -Eeuo pipefail
umask 077
refuse() { printf 'TOR_DR03_REFUSED: %s\n' "$*" >&2; exit 2; }
[[ $(id -u) == 0 ]] || refuse 'root required'
mode=manual
if [[ $# == 1 && ( $1 == --managed-copy || $1 == --managed-verify ) ]]; then
  mode=$1
elif [[ $# != 0 ]]; then
  refuse 'invalid mode'
fi
[[ ! -v GITHUB_ACTIONS ]] || refuse 'CI prohibited'
cfg=/etc/tor/offsite-objects.env
owned() {
  [[ -f "$1" && ! -L "$1" && $(stat -c '%U:%G:%a' -- "$1") == root:root:600 ]] ||
    refuse 'root:root mode 600 regular file required'
}
if [[ $mode == manual ]]; then
  owned "$cfg"
  # shellcheck disable=SC1091
  source "$cfg"
else
  # The root-only managed wrapper validates an approval and supplies private
  # snapshots of the approved inputs. Do not source the live config again.
  [[ ${TOR_DR_RCLONE_CONFIG:-} == /run/tor-dr03/input.*/rclone.conf &&
     ${TOR_DR_SECRET_BUNDLE:-} == /run/tor-dr03/input.*/keys.bundle ]] ||
    refuse 'managed input snapshot required'
fi
for setting in TOR_DR_PRIMARY_REMOTE TOR_DR_OFFSITE_REMOTE TOR_DR_RCLONE_CONFIG TOR_DR_AGE_RECIPIENT TOR_DR_SECRET_BUNDLE; do
  [[ -v $setting ]] || refuse 'missing setting'
done
[[ $TOR_DR_PRIMARY_REMOTE =~ ^tor-primary-ro:[A-Za-z0-9_./-]+$ &&
   $TOR_DR_PRIMARY_REMOTE != *..* ]] || refuse 'invalid read-only primary'
[[ $TOR_DR_OFFSITE_REMOTE =~ ^tor-offsite-crypt:[A-Za-z0-9_./-]+$ &&
   $TOR_DR_OFFSITE_REMOTE != *..* ]] || refuse 'invalid offsite crypt'
[[ $TOR_DR_AGE_RECIPIENT =~ ^age1[a-z0-9]{35,80}$ ]] || refuse 'invalid age recipient'
owned "$TOR_DR_RCLONE_CONFIG"
owned "$TOR_DR_SECRET_BUNDLE"
[[ -s "$TOR_DR_SECRET_BUNDLE" ]] || refuse 'empty recovery bundle'
for executable in age rclone flock mktemp stat sha256sum cmp python3; do
  command -v "$executable" >/dev/null || refuse 'missing required executable'
done
# An alias name alone does not guarantee encryption. Reject plaintext remotes.
rclone --config "$TOR_DR_RCLONE_CONFIG" config dump |
  python3 -c 'import json,sys; c=json.load(sys.stdin); x=c.get("tor-offsite-crypt",{}); r=x.get("remote",""); base=r.split(":",1)[0]; sys.exit(0 if x.get("type") == "crypt" and ":" in r and bool(r.split(":",1)[1].strip("/")) and base not in ("tor-primary-ro","tor-offsite-crypt") and c.get("tor-primary-ro",{}).get("type") == "s3" and c.get(base,{}).get("type") == "s3" else 2)' ||
  refuse 'offsite remote must be a crypt backend on a separate underlying alias'
# Never open a predictable root-owned lock in a potentially shared /run/lock.
lock_dir=/run/tor-dr03
mkdir -m 700 "$lock_dir" 2>/dev/null || true
[[ -d "$lock_dir" && ! -L "$lock_dir" &&
   $(stat -c '%U:%G:%a' -- "$lock_dir") == root:root:700 ]] ||
  refuse 'unsafe offsite lock directory'
[[ ! -L "$lock_dir/offsite-objects.lock" ]] || refuse 'symlink lock refused'
exec 9>"$lock_dir/offsite-objects.lock"
flock -n 9 || refuse 'already running'
# An empty/misdirected primary S3 bucket would make copy/check trivially succeed.
# Refuse to report a backup of zero files, even if a sealed key bundle exists.
source_inventory=$(rclone --config "$TOR_DR_RCLONE_CONFIG" size \
  "$TOR_DR_PRIMARY_REMOTE" --json 2>/dev/null) ||
  refuse 'primary S3 inventory unreadable'
printf '%s' "$source_inventory" | python3 -c 'import json,sys; x=json.load(sys.stdin); sys.exit(0 if isinstance(x,dict) and type(x.get("count")) is int and x["count"]>0 and type(x.get("bytes")) is int and x["bytes"]>0 else 2)' ||
  refuse 'primary S3 inventory missing or empty'

work=$(mktemp -d "$lock_dir/work.XXXXXXXX")
cleanup() {
  code=$?
  trap - EXIT
  rm -f -- "$work/sealed.age" "$work/check.age"
  rmdir -- "$work" || code=1
  exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Entire bucket, so later key-prefix additions are included. Existing backups
# are never deleted; a changed same-key object fails without overwriting.
rclone --config "$TOR_DR_RCLONE_CONFIG" copy \
  "$TOR_DR_PRIMARY_REMOTE" "$TOR_DR_OFFSITE_REMOTE/objects" \
  --immutable --transfers 2 --checkers 4 --quiet ||
  refuse 'immutable offsite copy failed'
if [[ $mode == --managed-copy ]]; then
  echo TOR_DR03_S3_COPY_OK
  exit 0
fi
# Crypt backends may not expose plain hashes: verify downloaded contents.
rclone --config "$TOR_DR_RCLONE_CONFIG" check \
  "$TOR_DR_PRIMARY_REMOTE" "$TOR_DR_OFFSITE_REMOTE/objects" \
  --download --one-way --checkers 2 --quiet ||
  refuse 'offsite object verification failed'

stamp=$(date -u +%Y%m%dT%H%M%SZ)
nonce=$(python3 -c 'import secrets; print(secrets.token_hex(8))')
object="recovery-keys/$stamp-$nonce.age"
age -r "$TOR_DR_AGE_RECIPIENT" -o "$work/sealed.age" "$TOR_DR_SECRET_BUNDLE" ||
  refuse 'offline-recipient sealing failed'
[[ -s "$work/sealed.age" ]] || refuse 'empty sealed keys'
rclone --config "$TOR_DR_RCLONE_CONFIG" copyto \
  "$work/sealed.age" "$TOR_DR_OFFSITE_REMOTE/$object" --immutable --quiet ||
  refuse 'sealed-key upload failed'
rclone --config "$TOR_DR_RCLONE_CONFIG" cat \
  "$TOR_DR_OFFSITE_REMOTE/$object" > "$work/check.age" ||
  refuse 'sealed-key download failed'
cmp -s "$work/sealed.age" "$work/check.age" ||
  refuse 'sealed-key ciphertext mismatch'
printf 'TOR_DR03_S3_AND_KEYS_OFFSITE_OK %s\n' "$object"

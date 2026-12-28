#!/usr/bin/env bash
# Shared CI setup; callers retain their own optional OS dependency fallback.
set -e

if [[ $# != 1 || ( "$1" != install && "$1" != install-and-probe ) ]]; then
  echo "Usage: $0 install|install-and-probe" >&2
  exit 2
fi

# Ubuntu 24.04 retains its established browser baseline. Ubuntu 26.04
# requires the first officially supported Playwright version.
version="${TOR_CI_PLAYWRIGHT_VERSION:-1.56.1}"
case "$version" in
  1.56.1|1.61.0) ;;
  *) echo 'Unsupported CI Playwright version' >&2; exit 2 ;;
esac
npm install --no-save "playwright@$version"
npx playwright install --only-shell chromium

if [[ "$1" == install-and-probe ]]; then
  node -e "if(require('playwright/package.json').version !== process.argv[1]) process.exit(1); require('playwright').chromium.launch({headless:true}).then(b=>b.close()).catch(e=>{console.error(e);process.exit(1)})" "$version"
fi

// Explicit grant to one newly registered author in disposable browser CI.
const { execFileSync } = require('node:child_process');

function grantBookCreationForIsolatedCi(email) {
  const raw = process.env.TEST_DATABASE_URL || process.env.DATABASE_URL || process.env.APP_URL;
  if (process.env.GITHUB_ACTIONS !== 'true' || !raw) {
    throw new Error('Book creation fixture requires disposable GitHub CI');
  }
  const url = new URL(raw);
  if (!['postgres:', 'postgresql:'].includes(url.protocol)
      || url.hostname !== '127.0.0.1' || (url.port && url.port !== '5432')
      || url.pathname !== '/tor_ci' || url.username !== 'tor_app'
      || url.search || url.hash
      || !/^[a-zA-Z0-9._+-]+@(?:example\.test|example\.invalid|tor-ci\.example)$/.test(email)) {
    throw new Error('Refusing non-disposable book creation fixture');
  }
  const out = execFileSync('psql', [
    '-X', '-A', '-t', '-q', '-v', 'ON_ERROR_STOP=1', '--dbname', raw,
    '--command', "UPDATE users SET can_create_books=true WHERE email_normalized='" + email + "' RETURNING id",
  ], { encoding: 'utf8', timeout: 15000, stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  if (!/^[1-9][0-9]*$/.test(out)) throw new Error('Expected exactly one author fixture');
}

module.exports = { grantBookCreationForIsolatedCi };

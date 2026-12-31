'use strict';

const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');

// For current-schema FLOW and REC browser tests only. Legacy analytics,
// migrated schemas and privileged fixtures have different isolation rules.
module.exports = function browserPgFixture(db, execute = execFileSync) {
  let parsed;
  try { parsed = new URL(db); } catch { throw new Error('Invalid browser fixture database'); }
  if (parsed.protocol !== 'postgresql:' || parsed.hostname !== '127.0.0.1' ||
      parsed.port !== '5432' || parsed.pathname !== '/tor_ci' || parsed.username !== 'tor_app' ||
      parsed.search || parsed.hash) {
    throw new Error('Expected the disposable loopback tor_ci application database');
  }

  // Keep credentials out of argv and ignore inherited libpq connection overrides.
  const env = {
    PATH: process.env.PATH, PGHOST: '127.0.0.1', PGPORT: '5432',
    PGDATABASE: 'tor_ci', PGUSER: 'tor_app', PGPASSWORD: decodeURIComponent(parsed.password),
    PGCLIENTENCODING: 'UTF8', PGCONNECT_TIMEOUT: '5',
    PGOPTIONS: '-c statement_timeout=5000 -c lock_timeout=2000',
  };
  function sql(statement, values) {
    const args = ['-XAtq', '-w', '-v', 'ON_ERROR_STOP=1'];
    if (values) {
      for (const [key, value] of Object.entries(values)) {
        assert.match(key, /^[a-z]+$/);
        args.push('-v', key + '=' + value);
      }
      args.push('--single-transaction', '-f', '-');
    } else {
      args.push('-c', statement);
    }
    return execute('psql', args, {
      encoding: 'utf8', env, input: values ? statement : undefined,
    }).trim();
  }
  function scalar(statement, values) {
    const raw = sql(statement, values);
    assert.match(raw, /^\d+$/, 'expected one nonnegative integer');
    const result = Number(raw);
    assert.ok(Number.isSafeInteger(result), 'unsafe fixture integer');
    return result;
  }
  function userId(email) {
    return scalar("SELECT id FROM users WHERE email_normalized=:'email';", { email });
  }
  function publicBook(identity, title) {
    return scalar(`INSERT INTO books(source_identity,target_language,title,visibility,access_level)
      VALUES(:'identity','ru',:'title','public','basic') RETURNING id;`, { identity, title });
  }
  function publishFreeChapter(book, title, body) {
    assert.ok(Number.isSafeInteger(book) && book > 0);
    // psql captures each returned ID on the same connection. A failed
    // publication rolls back the chapter and its first version together.
    const raw = sql(String.raw`
      INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
        VALUES(:'book',1,:'title','public','free',0) RETURNING id AS chapter \gset
      INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
        VALUES(:'chapter',1,:'body') RETURNING id AS version \gset
      INSERT INTO chapter_publications(chapter_id,version_id)
        VALUES(:'chapter',:'version') RETURNING chapter_id,version_id;
    `, { book, title, body });
    assert.match(raw, /^[1-9]\d*\|[1-9]\d*$/);
    const [chapter, version] = raw.split('|').map(Number);
    assert.ok(Number.isSafeInteger(chapter) && Number.isSafeInteger(version));
    return { chapter, version };
  }
  return { sql, scalar, userId, publicBook, publishFreeChapter };
};

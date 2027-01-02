'use strict';
// Exact 192 historical migrations plus the reader/account/book compatibility overlay, without retirement.
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');

module.exports = function legacyAnalyticsDatabase() {
  const db = process.env.LEGACY_ANALYTICS_DATABASE_URL;
  assert.ok(db, 'explicit LEGACY_ANALYTICS_DATABASE_URL is required');
  assert.equal(process.env.APP_URL, db, 'browser fixture and server database must match');
  const url = new URL(db);
  assert.equal(url.protocol, 'postgresql:');
  assert.equal(url.hostname, '127.0.0.1');
  assert.equal(url.port, '5432');
  assert.equal(url.username, 'tor_app');
  assert.equal(url.pathname, '/tor_ci_legacy_analytics');
  assert.equal(url.search, '');
  assert.equal(url.hash, '');
  const proof = execFileSync('psql', ['-X','-A','-t','-q','-v','ON_ERROR_STOP=1',
    '--dbname',db,'--command',`SELECT current_database()='tor_ci_legacy_analytics'
      AND current_user='tor_app'
      AND (SELECT count(*)=203 AND bool_and(success)
                   AND count(*) FILTER (WHERE version<=202611163827)=192
                   AND max(version) FILTER (WHERE version<=202611163827)=202611163827
                   AND array_agg(version ORDER BY version) FILTER (WHERE version>202611163827)
                       =ARRAY[202999100310,202999100311,202999100312,202999100314,202999100834,202999219564,202999220207,202999230102,202999230103,202999230104,202999230105]::bigint[]
           FROM _sqlx_migrations)
      AND EXISTS(SELECT 1 FROM pg_constraint
                 WHERE conname='books_guest_read_rollout_closed'
                   AND conrelid='public.books'::regclass AND convalidated)
      AND to_regclass('public.rec_analytics_invalidations') IS NOT NULL
      AND to_regclass('public.book_related_directed_links') IS NOT NULL
      AND to_regclass('public.book_creator_promo') IS NOT NULL
      AND to_regprocedure('public.rec_retire_analytics_batch(integer)') IS NULL
      AND NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgname='retired_collection_write_fence')`], {
    encoding:'utf8', env:{...process.env,PGOPTIONS:'-c statement_timeout=5000 -c lock_timeout=2000'},
  }).trim();
  assert.equal(proof, 't', 'legacy suite must never write retired fixtures into the retirement schema');
  return db;
};

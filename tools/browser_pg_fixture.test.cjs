'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fixture = require('./browser_pg_fixture.cjs');
const db = 'postgresql://tor_app:fixture%40test@127.0.0.1:5432/tor_ci';

test('reject other databases, roles and connection overrides before starting psql', () => {
  for (const bad of [db.replace('tor_ci', 'other'), db.replace('5432', '5433'),
    db.replace('tor_app', 'postgres'), db.replace('127.0.0.1', 'example.test'),
    db + '?host=example.test', db + '#fragment', 'invalid']) {
    assert.throws(() => fixture(bad, () => assert.fail()), /database/);
  }
});

test('one application database, bounded SQL, no password in argv and quoted psql variables', () => {
  const calls = [];
  const pg = fixture(db, (file, args, options) => {
    calls.push({file, args, options});
    return calls.length === 3 ? '31|52\n' : '7\n';
  });
  assert.equal(pg.userId("reader's@example.test"), 7);
  assert.equal(pg.publicBook('ci:book', "Reader's book"), 7);
  assert.deepEqual(pg.publishFreeChapter(7, 'Test', 'Chapter text'), {chapter: 31, version: 52});
  for (const {file, args, options: {env, input}} of calls) {
    assert.equal(file, 'psql');
    assert.ok(args.includes('--single-transaction') && args.includes('ON_ERROR_STOP=1'));
    assert.equal(env.PGHOST, '127.0.0.1');
    assert.equal(env.PGUSER, 'tor_app');
    assert.equal(env.PGDATABASE, 'tor_ci');
    assert.equal(env.PGPASSWORD, 'fixture@test');
    assert.match(env.PGOPTIONS, /statement_timeout=5000 -c lock_timeout=2000/);
    assert.ok(!args.join(' ').includes('fixture'));
    assert.ok(!input.includes("Reader's") && !input.includes("reader's"));
  }
  assert.match(calls[0].options.input, /email_normalized=:'email'/);
  assert.match(calls[1].options.input, /:'title'/);
  assert.equal(calls[2].options.input.match(/\\gset/g).length, 2);
  assert.match(calls[2].options.input, /INSERT INTO chapter_publications/);
});

test('reject ambiguous results and propagate failed SQL', () => {
  for (const raw of ['', '1\n2', 'NaN', '-1', '9007199254740992']) {
    assert.throws(() => fixture(db, () => raw).scalar('SELECT 1'));
  }
  const pg = fixture(db, () => { throw new Error('transaction failed'); });
  assert.throws(() => pg.publishFreeChapter(1, 'a', 'b'), /transaction failed/);
  assert.throws(() => pg.publishFreeChapter(0, 'a', 'b'), assert.AssertionError);
});

'use strict';
// ENOT-09. Run a second real web process on the disposable reader database.
// Neither the shared reader server nor the PostgreSQL service is stopped.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { createServer } = require('node:net');
const { setTimeout: delay } = require('node:timers/promises');
const { supportTranscript } = require('./enot_registration_review.cjs');

function fixture(viewport) {
  assert.equal(process.env.GITHUB_ACTIONS, 'true', 'requires disposable GitHub CI');
  const db = new URL(process.env.APP_URL);
  assert.ok(['postgres:', 'postgresql:'].includes(db.protocol));
  assert.equal(db.host, '127.0.0.1:5432');
  assert.equal(db.pathname, '/tor_ci');
  assert.equal(db.username, 'tor_app');
  assert.ok(!db.search && !db.hash);
  assert.ok(['desktop', 'mobile'].includes(viewport));
  const port = viewport === 'desktop' ? 3171 : 3172;
  const listen = '127.0.0.1:' + port;
  return { port, listen, origin: 'http://' + listen };
}

async function assertFree(port) {
  const probe = createServer();
  probe.listen(port, '127.0.0.1');
  await once(probe, 'listening');
  await new Promise((resolve, reject) => probe.close(e => e ? reject(e) : resolve()));
}

async function withWeb(server, exercise) {
  await assertFree(server.port);
  const child = spawn('./target/debug/tor-web', [], {
    stdio: 'ignore',
    env: {
      DATABASE_URL: process.env.APP_URL,
      TOR_LISTEN_ADDR: server.listen,
      TOR_PUBLIC_ORIGIN: server.origin,
      TOR_AUTH_ENABLED: '1',
      TOR_DEMO_MODE: '0',
      TOR_COVER_WORKER_ENABLED: '0',
    },
  });
  const closed = new Promise(resolve => child.once('close', resolve));
  try {
    await once(child, 'spawn');
    const alive = () => child.exitCode === null && child.signalCode === null;
    const until = Date.now() + 30000;
    let ready = false;
    while (alive() && Date.now() < until) {
      try {
        const response = await fetch(server.origin + '/readyz', {
          signal: AbortSignal.timeout(1500), redirect: 'error',
        });
        if (response.status === 200 && (await response.text()).trim() === 'ok') {
          ready = true;
          break;
        }
      } catch {
        // The socket may not be listening during startup.
      }
      await delay(150);
    }
    assert.ok(ready && alive(), 'disposable TOR process did not become ready');
    await exercise();
    assert.ok(alive(), 'disposable TOR process exited during the browser check');
  } finally {
    if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
    const timer = setTimeout(() => child.kill('SIGKILL'), 5000);
    try {
      await closed;
    } finally {
      clearTimeout(timer);
    }
    await assertFree(server.port);
  }
}

async function visit(page, url) {
  const response = await page.goto(url);
  assert.equal(response.status(), 200);
  assert.equal(page.url(), url, 'unexpected redirect after restart');
}

async function toggleFollow(page, origin, book, enabled) {
  const action = enabled ? 'follow' : 'unfollow';
  const names = ['Следить за книгой', 'Отписаться от книги'];
  const button = active => page.getByRole('button', { name: names[Number(active)], exact: true });
  await visit(page, origin + book);
  assert.ok(await button(!enabled).isVisible(), 'unexpected initial subscription state');
  const [reply] = await Promise.all([
    page.waitForResponse(r => r.url() === origin + '/me' + book + '/' + action
      && r.request().method() === 'POST'),
    button(!enabled).press('Enter'),
  ]);
  assert.equal(reply.status(), 303);
  await button(enabled).waitFor({ state: 'visible' });
}

async function verifyRestart(browser, data) {
  const { staff, viewport, owner, reader, bookId, chapterId, scheduledDraftId } = data;
  for (const id of [bookId, chapterId, scheduledDraftId]) assert.match(id, /^[1-9]\d{0,18}$/);
  assert.match(staff.thread, /^\/odmen\/support\/\d+$/);
  const server = fixture(viewport);
  const base = server.origin;
  const book = '/books/' + bookId;
  const status = base + '/me' + book + '/registration-status';
  const options = { viewport: reader.viewportSize(), serviceWorkers: 'block' };
  const contexts = [];
  async function fresh(cookies = []) {
    const context = await browser.newContext(options);
    contexts.push(context);
    await context.addCookies(cookies);
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    return page;
  }
  try {
    // Same host, different loopback port. A real user command must commit
    // through this child before it exits. No SQL writes or saved cookie files.
    await withWeb(server, async () => {
      const first = await fresh(await reader.context().cookies(base));
      await toggleFollow(first, base, book, true);
      await first.context().close();
    });
    await withWeb(server, async () => {
      const member = await fresh(await reader.context().cookies(base));
      const author = await fresh(await owner.context().cookies(base));
      const reviewer = await fresh(staff.moderator);
      const admin = await fresh(staff.admin);
      const guest = await fresh();
      await visit(member, base + '/me/library?view=saved');
      const saved = '#saved-books a[href="' + book + '"]';
      assert.equal(await member.locator(saved).count(), 1);
      await visit(member, base + '/me/library');
      const resume = '/read/' + chapterId + '#p-1';
      await member.locator('a[href="' + resume + '"]').press('Enter');
      await member.waitForURL(base + resume);
      assert.ok(await member.getByText('PUBLIC B06 new').isVisible());
      assert.equal((await member.request.get(status)).status(), 404);
      const redirect = await author.request.get(status, { maxRedirects: 0 });
      assert.equal(redirect.status(), 303);
      assert.equal(redirect.headers().location, book + '#book-state');
      await visit(author, base + book + '#book-state');
      assert.equal(await author.locator('#book-state').count(), 0, 'approved book has no pending notice');
      assert.ok(await author.locator('.book-owner-actions').isVisible());
      assert.ok(await author.locator('#chapters .owner-toc-row a[href="/reader/' + chapterId + '"]').isVisible(),
        'approved chapter is readable after restart');
      assert.equal((await guest.request.get(base + book)).status(), 200);
      await visit(author, base + '/me/library?view=saved');
      assert.equal(await author.locator(saved).count(), 0);
      await visit(reviewer, base + '/moderation/books/registrations');
      const thread = base + staff.thread;
      for (const denied of [reviewer, member, author]) {
        assert.equal((await denied.request.get(thread)).status(), 403);
      }
      const { question, answer } = supportTranscript(bookId);
      for (const [page, url] of [[author, base + '/support'], [admin, thread]]) {
        await visit(page, url);
        const messages = page.locator('#support-messages');
        for (const line of [question, answer]) {
          assert.equal(await messages.getByText(line, { exact: true }).count(), 1);
        }
      }
      await visit(guest, base + book);
      assert.equal((await guest.request.get(base + '/reader/' + scheduledDraftId)).status(), 404);
      await toggleFollow(member, base, book, false);
      await member.reload();
      assert.ok(await member.getByRole('button', { name: 'Следить за книгой', exact: true }).isVisible());
    });
    console.log('ENOT09_RESTART_OK ' + viewport + ' four roles, bookmark, position, subscription, support and draft ACL');
  } finally {
    await Promise.all(contexts.map(context => context.close()));
  }
}

module.exports = { verifyRestart };

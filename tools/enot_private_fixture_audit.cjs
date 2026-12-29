'use strict';
// ENOT-00: only synthetic private records through the existing test reader UI.
// No changes to the runtime, no public publications and no real account data.
const assert = require('node:assert/strict');
const capture = require('./enot_reader_audit.cjs');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');

const personalScreens = ["/personal-books/{id}","/personal-books/{id}/edit","/personal-books/{id}/chapters/new","/personal-books/{id}/chapters/{chapter_id}","/personal-books/{id}/chapters/{chapter_id}/edit"];
const publicTargets = [["/books/{id}/like","/books/1/like"],["/books/{id}/report","/books/1/report"],["/books/{id}/room","/books/1/room"],["/books/{id}/share","/books/1/share"],["/me/books/{id}/rate","/me/books/1/rate"],["/reader/{id}/thanks","/reader/101/thanks"]];

function missed(ids, name, width, error) {
  for (const id of ids) console.log('ENOT_UI_CAPTURE ' + JSON.stringify({
    screen_id:'GET ' + id, width, fixture:'private-reader-fixture',
    result:'fixture_error', error_type:error.name
  }));
}

module.exports = async function fixtureAudit(context, base, out, name, width, height) {
  if (process.env.GITHUB_ACTIONS !== 'true') return;
  assert.equal(base,'http://127.0.0.1:3098');
  assert.match(name,/^(desktop|mobile)$/);
  await capture(context,base,out,name,width,height,publicTargets,'existing-reader');
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.setDefaultNavigationTimeout(6000);
  try {
    try {
      assert.equal((await page.goto(base+'/collections')).status(),200);
      const creation = page.locator('details.collection-create');
      assert.equal(await creation.count(),1,'collection creation disclosure missing');
      if (!(await creation.evaluate(node=>node.open))) {
        await creation.locator(':scope > summary').click();
      }
      assert.ok(await creation.evaluate(node=>node.open),'creation disclosure did not open');
      const form = creation.locator('form[action="/collections"][method="post"]');
      await form.locator('[name=title]').fill('Подборка для визуального осмотра '+name);
      await form.locator('[name=visibility]').selectOption('private');
      await Promise.all([page.waitForURL(/\/collections\/[1-9][0-9]*$/),
        form.locator('button[type=submit]').click()]);
      const collection = new URL(page.url()).pathname;
      assert.match(collection,/^\/collections\/[1-9][0-9]*$/);
      await page.setViewportSize({width,height});
      await reviewPrivateMatrix(page, {
        surface:'collection', variant:'owner', width, out,
        check:async label => {
          const manage=page.locator('.tor-collection-manage');
          assert.ok(await manage.isVisible(),label+': owner management missing');
          if (!(await manage.evaluate(node=>node.open))) {
            await manage.locator(':scope > summary').click();
          }
          assert.ok(await manage.evaluate(node=>node.open),label+': management disclosure did not open');
          // A grid item blockifies inline-flex to flex. Closed details also
          // hide the delete control; require shared classes on all actions
          // and inspect computed geometry only on the visible buttons.
          const actions=await manage.locator('button[type="submit"]').evaluateAll(nodes =>
            nodes.map(node=>({shared:node.classList.contains('ui-button'),
              visible:node.getClientRects().length>0,
              display:getComputedStyle(node).display})));
          assert.ok(actions.length >= 3 && actions.every(action=>action.shared &&
            (!action.visible || ['flex','inline-flex'].includes(action.display))),
            label+': unstyled management button '+JSON.stringify(actions));
          for (const action of ['Сохранить','Найти']) {
            const button=manage.getByRole('button',{name:action,exact:true});
            const box=await button.boundingBox();
            assert.ok(box && box.width>0 && box.height>=36,label+': unusable '+action);
          }
          assert.equal(await manage.locator('form[method="post"]')
            .filter({has:page.locator('input[name="csrf_token"]')}).count(),
            await manage.locator('form[method="post"]').count(),
            label+': protected forms missing CSRF');
          assert.ok(await manage.locator('input[name="expected_revision"]').count()>=2,
            label+': revision guards missing');
          assert.ok(await manage.locator('input[name="title"].ui-input').isVisible(),
            label+': title field missing');
          assert.ok(await manage.locator('select[name="visibility"].ui-select').isVisible(),
            label+': visibility field missing');
        }
      });
      await capture(context,base,out,name,width,height,[
        ['/collections/{id}',collection], ['/collections','/collections'],
      ],'private-reader-fixture');
    } catch (error) {
      missed(['/collections/{id}'],name,width,error);
      throw error;
    }
    try {
      assert.equal((await page.goto(base+'/personal-books/new')).status(),200);
      const form = page.locator('form[action="/personal-books/new"]');
      await form.locator('[name=title]').fill('Личная книга для визуального осмотра '+name);
      await form.locator('[name=description]').fill('Пример личной заметки. Данные не опубликованы.');
      await Promise.all([page.waitForURL(/\/personal-books\/[1-9][0-9]*$/),
        form.locator('button[type=submit]').click()]);
      const book = new URL(page.url()).pathname;
      assert.match(book,/^\/personal-books\/[1-9][0-9]*$/);
      assert.equal((await page.goto(base+book+'/chapters/new')).status(),200);
      const chapterForm = page.locator('form[action="'+book+'/chapters/new"]');
      await chapterForm.locator('[name=title]').fill('Первая глава');
      await chapterForm.locator('[name=content_markdown]').fill('Это синтетический текст личной главы.\n\nВторой абзац для проверки переноса и читаемости.');
      await Promise.all([page.waitForURL(/\/personal-books\/[1-9][0-9]*\/chapters\/[1-9][0-9]*$/),
        chapterForm.locator('button[type=submit]').click()]);
      const chapter = new URL(page.url()).pathname;
      assert.ok(chapter.startsWith(book+'/chapters/'));
      await capture(context,base,out,name,width,height,[
        [personalScreens[0],book],[personalScreens[1],book+'/edit'],
        [personalScreens[2],book+'/chapters/new'],[personalScreens[3],chapter],
        [personalScreens[4],chapter+'/edit'],['/personal-books','/personal-books'],
        ['/personal-books/new','/personal-books/new'],
      ],'private-reader-fixture');
    } catch (error) {
      missed(personalScreens,name,width,error);
      throw error;
    }
  } finally { await page.close(); }
};

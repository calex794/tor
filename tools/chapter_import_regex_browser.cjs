'use strict';
const assert=require('node:assert/strict');

async function inspectRegex(page,file) {
  const pattern=page.locator('#import-local-pattern');
  const expression=page.locator('#import-local-regex');
  const check=page.locator('#chapter-import-preview');
  const editor=page.locator('#import-local-editor');
  const summary=page.locator('#import-local-pattern-stats');
  const error=page.locator('#import-local-file-error');
  assert.equal(await expression.isHidden(),true);
  await file.setInputFiles({
    name:'custom-heading.txt',mimeType:'text/plain',
    buffer:Buffer.from('前言\n第3章 开始\nТекст 😀\n第4章 结束\nКонец\n'),
  });
  await pattern.selectOption('custom');
  await expression.fill('(?=bad)(1)');
  await check.click();
  await error.waitFor({state:'visible'});
  assert.match(await error.textContent(),/Некорректное регулярное выражение/);
  assert.equal(await editor.isHidden(),true);
  assert.equal(await page.locator('#chapter-import-confirm').isDisabled(),true);
  await page.locator('#import-local-regex-example').selectOption({label:'第123章 标题'});
  await check.click();
  await editor.waitFor({state:'visible'});
  assert.match(await summary.textContent(),/Найдено заголовков: 2/);
  assert.deepEqual(await page.locator('#import-local-rows tr').evaluateAll(rows=>rows.map(row=>row.dataset.number)),['1','2','3','4']);
  assert.equal(await page.locator('#chapter-import-confirm').isEnabled(),true);
  await expression.fill('^No match (\\d+)$');
  assert.equal(await editor.isHidden(),true);
  assert.equal(await page.locator('#chapter-import-confirm').isDisabled(),true);
  await check.click();
  await editor.waitFor({state:'visible'});
  assert.match(await summary.textContent(),/Заголовки не распознаны/);
  assert.equal(await page.locator('#import-local-view').inputValue(),'source');
  await pattern.selectOption('auto');
  assert.equal(await expression.isHidden(),true);
  assert.equal(await editor.isHidden(),true);
  console.log('TOR_IMPORT_LOCAL_REGEX_OK custom heading, invalid syntax, no match, safe reset');
}
module.exports={inspectRegex};

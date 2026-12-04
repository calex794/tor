// Explicit offline acceptance. Requires the real pinned private assets and
// existing Playwright Chromium; never expose or copy these files to static roots.
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

async function main() {
  const root = process.argv[2];
  assert(root && path.isAbsolute(root), 'absolute private font directory required');
  const fixture = JSON.parse(execFileSync('cargo', [
    'run', '--quiet', '--locked', '-p', 'tor-reading', '--example',
    'protected_font_fixture', '--', root,
  ], { encoding: 'utf8' }));
  assert.equal(fixture.profile_count, 30);
  assert.equal(fixture.fixtures.length, 30);
  let total = 0;
  const profiles = fixture.fixtures.map((item, index) => {
    assert.equal(item.id, 'profile_' + String(index).padStart(2, '0'));
    const bytes = fs.readFileSync(path.join(root, item.id + '.woff2'));
    assert.equal(bytes.length, item.size);
    assert.equal(createHash('sha256').update(bytes).digest('hex'), item.sha256);
    total += bytes.length;
    return { id: item.id, html: item.html, font: bytes.toString('base64') };
  });
  assert.equal(total, fixture.total_bytes);
  const browser = await chromium.launch({ headless: true });
  try {
    for (const width of [1440, 390]) {
      const page = await browser.newPage({ viewport: { width, height: 900 } });
      await page.setContent('<main id="fixture"></main>');
      const result = await page.evaluate(async (items) => {
        const fixture = document.querySelector('#fixture');
        const canvas = document.createElement('canvas');
        canvas.width = 1200;
        canvas.height = 100;
        const ctx = canvas.getContext('2d');
        let reference;
        let differentMappings = 0;
        let previousText;
        const signature = (font, text) => {
          ctx.clearRect(0, 0, canvas.width, canvas.height);
          ctx.font = '32px "' + font + '"';
          ctx.textBaseline = 'top';
          ctx.fillText(text, 4, 4);
          const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
          if (!pixels.some((value, i) => i % 4 === 3 && value > 0)) {
            throw new Error('font produced no visible pixels');
          }
          return canvas.toDataURL();
        };
        for (const item of items) {
          const raw = Uint8Array.from(atob(item.font), c => c.charCodeAt(0));
          const face = new FontFace(item.id, raw.buffer);
          await face.load();
          document.fonts.add(face);
          if (face.status !== 'loaded') throw new Error('font unavailable: ' + item.id);
          fixture.innerHTML = item.html;
          fixture.style.fontFamily = '"' + item.id + '"';
          const text = fixture.textContent;
          if (text.includes('Жёлтый') || ![...text].every(c => /\s/u.test(c) ||
              (c.codePointAt(0) >= 0xe000 && c.codePointAt(0) <= 0xf8ff))) {
            throw new Error('plaintext escaped fixture');
          }
          if (previousText && text !== previousText) differentMappings++;
          previousText = text;
          const glyphs = [...text].filter(c => !/\s/u.test(c));
          const samples = new Set(glyphs.slice(0, 6).map(c => signature(item.id, c)));
          if (samples.size < 4) throw new Error('missing glyphs or tofu: ' + item.id);
          const pixels = signature(item.id, text);
          if (reference === undefined) reference = pixels;
          if (pixels !== reference) throw new Error('profile glyph output differs: ' + item.id);
          if (fixture.scrollWidth > fixture.clientWidth + 1) {
            throw new Error('fixture overflows viewport: ' + item.id);
          }
          document.fonts.delete(face);
        }
        return { profiles: items.length, differentMappings };
      }, profiles);
      assert.equal(result.profiles, 30);
      assert.equal(result.differentMappings, 29);
      await page.close();
      console.log('PROTECTED_FONT_BROWSER_OK width=' + width + ' profiles=30');
    }
  } finally {
    await browser.close();
  }
}

main().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});

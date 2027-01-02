'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {ImportRegexMatcher}=require('../crates/web/assets/chapter-import-regex.js');
const {scanSource}=require('../crates/web/assets/chapter-import-local.js');
const raw=String.raw;

test('custom full-line expressions, capture number, Unicode, case and optional anchors',()=>{
  const examples=[
    [raw`^\s*Глава\s+(\d+)\s*[:—-].*$`, 'гЛАВА 42 — Название',42,{ignoreCase:true}],
    [raw`^第(\d+)章.*$`, '第123章 龙',123,{}],
    [raw`^(\d{1,6})[.)]\s+.+$`, '555. Название',555,{}],
    [raw`(?i)(?:chapter|part)\s+(\d+)(?:\s+.*)?`, 'PART 7 Hello',7,{}],
    [raw`^#*\s*(\d+)\s*\$`, '## 8 $',8,{}],
    [raw`^(\d+)(.*)$`, '123abc',123,{}],
    [raw`^(\d+?).*$`, '123abc',1,{}],
    [raw`^(\d{1,3})\d*$`, '123456',123,{}],
    [raw`^(?:a|ab)(\d+)$`, 'ab12',12,{}],
  ];
  for(const [expression,line,want,options] of examples)assert.equal(new ImportRegexMatcher(expression,options).match(line),want,expression);
  const number=new ImportRegexMatcher(raw`Глава\s+(\d+)`);
  assert.equal(number.match('Это Глава 2'),null);
  assert.equal(number.match('Глава 2 продолжение'),null);
  assert.equal(number.match('Глава 0'),0);
  assert.equal(number.match('Глава 1000001'),0);
  assert.equal(new ImportRegexMatcher('(abc)').match('abc'),0);
});
test('explicit sequential numbering counts only matching headings, never preamble',()=>{
  const matcher=new ImportRegexMatcher('^第[一二三四五六七八九十]+章.*$',{sequence:true});
  assert.equal(matcher.match('前言'),null);
  assert.equal(matcher.match('第一章 开始'),1);
  assert.equal(matcher.match('正文'),null);
  assert.equal(matcher.match('第二章 继续'),2);
});
test('unsupported syntax and excessive compiled state size fail before scanning',()=>{
  for(const expression of [
    '', 'x'.repeat(257), 'abc', '(?=a)(1)', '(?<=a)(1)', '(?<number>1)', raw`(a)\1`,
    '(1', '(1)[z-a]', '(1)[a[b]]', '(1){65}', '(1){3,2}', '(1)**', '(1)(?:x{64}){64}', '(1)(?:(?:){64}){64}{2}', '(1)(?:(?:(?:){64}){64}){64}', '(1)\\',
  ])assert.throws(()=>new ImportRegexMatcher(expression),/Некорректное/,expression);
});
test('ambiguous and nested quantifiers use bounded state work instead of backtracking',()=>{
  const matcher=new ImportRegexMatcher(raw`^(a+)+(\d+)$`);
  assert.equal(matcher.match('a'.repeat(4096)),null);
  assert(matcher.steps<100_000);
  const nested=new ImportRegexMatcher(raw`^(?:a?|b*)*(\d+)$`);
  assert.equal(nested.match('a'.repeat(1000)+'12'),12);
  const limited=new ImportRegexMatcher(raw`^.*(\d+)$`,{budget:100});
  assert.throws(()=>limited.match('a'.repeat(200)),/слишком затратен/);
});
test('differential whole-line matching against native regex for supported nonempty captures',()=>{
  const expressions=[
    raw`(?:a|ab)*(\d+)(?:z|zz)?`,raw`a{0,3}(\d{1,3})\d*`,
    raw`[ab]+?(\d+).*`,raw`(?:x?y)*(\d+?)\d*`,
    raw`(?:ab|a)*(\d+)(?:ab|a)*`,
  ];
  const lines=['','1','1234','a123z','abab12zz','aa111','ab12ab','xyz','yxy123','xy12','aa12aa'];
  for(const expression of expressions){
    const matcher=new ImportRegexMatcher(expression);
    const native=new RegExp('^(?:'+expression+')$','u');
    for(const line of lines){
      const match=native.exec(line);
      const expected=match?Number(match[1]):null;
      assert.equal(matcher.match(line),expected,expression+' / '+line);
    }
  }
});
test('real streaming source preserves boundaries, Unicode, preamble and existing chapters',async()=>{
  const input='Предисловие\r\n第1章 开始\r\nOld\r\n第2章 继续\r\nBody 😀\r\n第3章 终\r\nEnd';
  const file=new Blob([input]);
  const index=await scanSource(file,'utf-8',{kind:'custom',expression:raw`^第(\d+)章.*$`});
  assert.equal(index.count,4);
  assert.equal(index.range(0).number,null);
  assert.equal((await index.body(0,false)).text,'Предисловие\n');
  index.setOccupied([1]);
  assert.equal(index.stats().selected,2);
  assert.equal((await index.row(2)).title,'第2章 继续');
  assert.equal((await index.body(2,false)).text,'Body 😀\n');
  assert.equal(index.range(3).end,file.size);
  const auto=await scanSource(new Blob(['Глава 1 Название\nТекст\nChapter 2 More\nText']),'utf-8');
  assert.equal(auto.count,2);
  await assert.rejects(()=>scanSource(file,'utf-8',{kind:'custom',expression:'(?=bad)'}),/Некорректное/);
});
test('4200 detected chapters without a count cap or whole-source copy',async()=>{
  const file=new Blob([Array.from({length:4200},(_,i)=>'§ '+(i+1)+' — Заголовок\nТекст\n').join('')]);
  const index=await scanSource(file,'utf-8',{kind:'custom',expression:raw`^§\s+(\d+)\s+—.*$`});
  assert.equal(index.count,4200);
  assert.equal(index.range(4199).number,4200);
});

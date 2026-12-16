'use strict';
// H-02/H-11: numeric-only evidence on existing authenticated HOME pages.
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const {writeReport}=require('./client_perf_metrics.cjs');
async function captureHome(page,probe,label){
  assert.equal(new URL(page.url()).pathname,'/');
  await page.waitForTimeout(100);
  const home=await page.evaluate(()=>{
    const coverPath=/^\/covers\/[1-9]\d*\/card\.webp$/;
    const coverImages=[...document.querySelectorAll('img[src]')]
      .filter(image=>coverPath.test(image.getAttribute('src')||''));
    const loaded=coverImages.filter(image=>image.complete&&image.naturalWidth>0);
    const bookLinks=[...document.querySelectorAll('a[data-flow-link][href^="/books/"]')];
    const resources=performance.getEntriesByType('resource').filter(entry=>{
      const url=new URL(entry.name,location.origin);
      return url.origin===location.origin&&coverPath.test(url.pathname);
    });
    return {
      links:bookLinks.length,uniqueBooks:new Set(bookLinks.map(a=>a.getAttribute('href'))).size,
      recommendationLinks:document.querySelectorAll('[data-rec-panel] a[data-rec-link]').length,
      coverTags:coverImages.length,loadedCovers:loaded.length,
      loadedCoverPixels:loaded.reduce((sum,img)=>sum+img.naturalWidth*img.naturalHeight,0),
      coverResources:{count:resources.length,
        transferBytes:resources.reduce((sum,r)=>sum+r.transferSize,0),
        encodedBytes:resources.reduce((sum,r)=>sum+r.encodedBodySize,0),
        decodedBytes:resources.reduce((sum,r)=>sum+r.decodedBodySize,0),
        zeroTransfer:resources.filter(r=>r.transferSize===0).length},
    };
  });
  return {home,performance:await probe.snapshot(label)};
}
function reportHome(browser,dir,filename,fixture,results){
  const report={schema:'tor.client-perf-auth-home.v1',
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    chromium:browser.version(),fixture,complete:true,results};
  writeReport(dir,filename,report);
  console.log('TOR_CLIENT_PERF_HOME '+JSON.stringify({
    fixture,sha:report.sha,chromium:report.chromium,
    results:results.map(({sample,...row})=>({...row,home:sample.home,
      heap:sample.performance.heap.usedSize,dom:sample.performance.dom.nodes,
      wireBytes:sample.performance.network.cdpEncodedBytes,
      visibility:sample.performance.page.visibility,
      lcpMs:sample.performance.page.webVitalsDiagnostic.lcpMs})),
  }));
}
module.exports={captureHome,reportHome};

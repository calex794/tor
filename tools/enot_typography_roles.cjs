// Real page typography guard for ENOT-UI-TYPE-01.
// Use an independent numeric reference, not the same CSS token under test.
const assert=require('node:assert/strict');
const scales={
  page:[1.5,1.25,.8,1.875],
  compact:[1.375,1.125,.7,1.75],
  card:[1.375,1.15,.8,1.625],
  section:[1.125,1,.45,1.375],
  book:[1.5,1.25,1,2],
};

async function assertHeadingRole(locator,roles,label){
  assert.ok(await locator.isVisible(),label+': heading missing');
  const metrics=await locator.evaluate(node=>{
    const css=getComputedStyle(node);
    const rect=node.getBoundingClientRect();
    return {font:parseFloat(css.fontSize),root:parseFloat(getComputedStyle(document.documentElement).fontSize),
      viewport:innerWidth,client:node.clientWidth,scroll:node.scrollWidth,
      width:rect.width,height:rect.height};
  });
  const expected=roles.map(role=>{
    const [min,rem,vw,max]=scales[role];
    return Math.max(min*metrics.root,Math.min(rem*metrics.root+vw*metrics.viewport/100,max*metrics.root));
  });
  assert.ok(expected.some(px=>Math.abs(metrics.font-px)<.15),
    label+': heading outside typography role '+JSON.stringify({metrics,roles,expected}));
  assert.ok(metrics.width>0&&metrics.height>0&&metrics.scroll<=metrics.client+1,
    label+': heading clipped '+JSON.stringify(metrics));
  console.log('TOR_TYPE_ROLE '+JSON.stringify({label,roles,...metrics}));
}
module.exports={assertHeadingRole};

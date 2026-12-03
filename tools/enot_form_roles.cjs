// ENOT-UI-FORM-01: measure real owner controls without changing submitted data.
const assert=require('node:assert/strict');

async function assertFormControl(page,selector,labelSelector,label) {
  const metrics=await page.locator(selector).evaluate((node,labelSelector)=>{
    const s=getComputedStyle(node);
    const caption=labelSelector?document.querySelector(labelSelector):null;
    const cs=caption&&getComputedStyle(caption);
    const parent=caption&&getComputedStyle(caption.parentElement);
    const font=parseFloat(getComputedStyle(document.documentElement).fontSize);
    return {font:parseFloat(s.fontSize),rootFont:font,
      height:node.getBoundingClientRect().height,captionFont:cs&&parseFloat(cs.fontSize),
      gap:parent&&parseFloat(parent.rowGap),width:node.getBoundingClientRect().width,
      parentWidth:node.parentElement.getBoundingClientRect().width};
  },labelSelector);
  assert.ok(metrics.height>=43.9,label+': control below 44px '+JSON.stringify(metrics));
  assert.equal(metrics.font,metrics.rootFont*(labelSelector?1:.875),label+': control typography');
  if(labelSelector){
    assert.equal(metrics.captionFont,metrics.rootFont*.875,label+': field label typography');
    assert.equal(metrics.gap,8,label+': field label spacing');
  }
  assert.ok(metrics.width<=metrics.parentWidth+1,label+': control overflows parent');
  console.log('TOR_UI_FORM '+JSON.stringify({label,...metrics}));
}
async function assertFormPanel(page,selector,label){
  const values=await page.locator(selector).evaluate(node=>{
    const css=getComputedStyle(node);
    return [css.paddingTop,css.paddingRight,css.paddingBottom,css.paddingLeft].map(parseFloat);
  });
  assert.ok(values.every(v=>v>=16&&v<=24),label+': inconsistent panel padding '+JSON.stringify(values));
}
module.exports={assertFormControl,assertFormPanel};

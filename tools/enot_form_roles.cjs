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
// Inspect existing protected forms without reading their values or submitting.
async function assertStyledPostForms(page, selector, label) {
  const forms = page.locator(selector);
  assert.ok(await forms.count() > 0, label + ': required forms missing');
  for (const form of await forms.all()) {
    assert.equal(await form.locator('input[type="hidden"][name="csrf_token"]').count(), 1,
      label + ': missing CSRF');
    const metrics = await form.evaluate(node => {
      const controls = [...node.querySelectorAll('input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]), select, textarea, button[type="submit"]')];
      const width = document.documentElement.clientWidth;
      const visible = controls.filter(control => control.getClientRects().length > 0);
      return {
        count: controls.length,
        visible: visible.length,
        shared: controls.every(control => control.classList.contains(
          control.matches('select') ? 'ui-select' : control.matches('textarea') ? 'ui-textarea' :
          control.matches('button') ? 'ui-button' : 'ui-input')),
        fitted: visible.every(control => {
          const box = control.getBoundingClientRect();
          return box.height >= 36 && box.width > 0 && box.left >= -1 && box.right <= width + 1 &&
            (!control.matches('button') || ['flex', 'inline-flex'].includes(getComputedStyle(control).display));
        })
      };
    });
    assert.ok(metrics.count > 0 && metrics.visible > 0 && metrics.shared && metrics.fitted,
      label + ': shared form geometry ' + JSON.stringify(metrics));
  }
  console.log('TOR_UI_SHARED_FORM ' + label + ' PASS');
}
module.exports={assertFormControl,assertFormPanel,assertStyledPostForms};

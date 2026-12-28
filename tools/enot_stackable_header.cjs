// ENOT-UI-SPACE-01: actual owner-page header geometry, no injected markup.
const assert=require('node:assert/strict');

async function assertStackableHeader(page,nextSelector,label) {
  const header=page.locator('.ui-page-header--stackable');
  assert.equal(await header.count(),1,label+': expected one shared header');
  assert.ok(await header.isVisible(),label+': missing header');
  const metrics=await header.evaluate((node,nextSelector)=>{
    const content=node.querySelector(':scope > .ui-page-header__content');
    const next=document.querySelector(nextSelector);
    if(!content||!next)return null;
    const rect=el=>{
      const r=el.getBoundingClientRect();
      return {top:r.top,bottom:r.bottom,width:r.width,height:r.height};
    };
    const children=[...content.children].map(rect).filter(r=>r.height>0&&r.width>0);
    if(!children.length)return null;
    const c=rect(content),h=rect(node),n=rect(next);
    const actions=[...node.children].filter(el=>el!==content).map(rect)
      .filter(r=>r.height>0&&r.width>0);
    const css=getComputedStyle(node);
    return {
      viewport:innerWidth, documentWidth:document.documentElement.scrollWidth,
      direction:css.flexDirection, basis:getComputedStyle(content).flexBasis,
      contentBottomSpace:c.bottom-Math.max(...children.map(r=>r.bottom)),
      contentTopSpace:Math.min(...children.map(r=>r.top))-c.top,
      nextGap:n.top-h.bottom,
      actionGaps:actions.map(r=>r.top-c.bottom),
      headerWidth:h.width,contentWidth:c.width,
    };
  },nextSelector);
  assert.ok(metrics,label+': missing header content or following section');
  assert.ok(metrics.contentWidth<=metrics.headerWidth+1,label+': header exceeds its container');
  assert.ok(metrics.documentWidth<=metrics.viewport+1,label+': horizontal overflow');
  if(metrics.viewport<=680){
    assert.equal(metrics.direction,'column',label+': narrow header must stack');
    assert.equal(metrics.basis,'auto',label+': horizontal basis became vertical space');
    assert.ok(metrics.contentBottomSpace>=-1&&metrics.contentBottomSpace<=8,
      label+': unused space after title copy '+JSON.stringify(metrics));
    assert.ok(metrics.contentTopSpace>=-1&&metrics.contentTopSpace<=8,
      label+': unused space before title copy '+JSON.stringify(metrics));
    assert.ok(metrics.actionGaps.every(gap=>gap>=-1&&gap<=16),
      label+': action separated from its context '+JSON.stringify(metrics));
    assert.ok(metrics.nextGap>=-1&&metrics.nextGap<=32,
      label+': excessive space before content '+JSON.stringify(metrics));
  }
  console.log('TOR_UI_HEADER '+JSON.stringify({label,...metrics}));
}
module.exports={assertStackableHeader};

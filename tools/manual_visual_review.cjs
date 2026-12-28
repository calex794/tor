'use strict';
// Raster captures are for an explicitly requested visual review, never a release gate.
function manualVisualReviewEnabled(env = process.env) {
  return env.TOR_VISUAL_REVIEW === '1' &&
    (env.GITHUB_ACTIONS !== 'true' || env.GITHUB_EVENT_NAME === 'workflow_dispatch');
}
async function captureManualReview(page, directory, filename, options = {}) {
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename);
  if (!manualVisualReviewEnabled()) return false;
  const path = require('node:path');
  if (path.basename(filename) !== filename || !filename.endsWith('.png')) {
    throw new Error('manual review requires a single PNG filename');
  }
  await require('node:fs/promises').mkdir(directory, {recursive:true});
  await page.screenshot({...options, path:path.join(directory,filename)});
  return true;
}
module.exports = { manualVisualReviewEnabled, captureManualReview };

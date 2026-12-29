'use strict';
// Raster captures are for an explicitly requested visual review, never a release gate.
function manualVisualReviewEnabled(env = process.env) {
  if (env.TOR_VISUAL_REVIEW !== '1') return false;
  if (env.GITHUB_ACTIONS !== 'true' || env.GITHUB_EVENT_NAME === 'workflow_dispatch') return true;
  if (env.GITHUB_EVENT_NAME !== 'pull_request' || !env.GITHUB_EVENT_PATH ||
      !env.GITHUB_REPOSITORY) return false;
  // Integration CI opts in only for a labeled same-repository PR. Check the
  // event independently; a plain environment flag is not PR authorization.
  try {
    const event = JSON.parse(require('node:fs').readFileSync(env.GITHUB_EVENT_PATH, 'utf8'));
    const pr = event.pull_request;
    return pr?.head?.repo?.full_name === env.GITHUB_REPOSITORY &&
      pr?.base?.repo?.full_name === env.GITHUB_REPOSITORY &&
      Array.isArray(pr.labels) && pr.labels.some(label => label?.name === 'visual-review');
  } catch {
    return false;
  }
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

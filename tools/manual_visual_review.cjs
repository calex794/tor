'use strict';
// Raster captures are for an explicitly requested visual review, never a release gate.
function manualVisualReviewEnabled(env = process.env) {
  return env.TOR_VISUAL_REVIEW === '1' &&
    (env.GITHUB_ACTIONS !== 'true' || env.GITHUB_EVENT_NAME === 'workflow_dispatch');
}
module.exports = { manualVisualReviewEnabled };

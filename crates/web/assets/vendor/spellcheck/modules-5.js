// Pinned third-party utilities.
// Upstream is-buffer, git blob da9bfdd7dc14e3c6717a876a1d27ac72b69a6c81
torSpellModules["is-buffer"] = function (module, exports, require) {
/*!
 * Determine if an object is a Buffer
 *
 * @author   Feross Aboukhadijeh <https://feross.org>
 * @license  MIT
 */

module.exports = function isBuffer (obj) {
  return obj != null && obj.constructor != null &&
    typeof obj.constructor.isBuffer === 'function' && obj.constructor.isBuffer(obj)
}
};

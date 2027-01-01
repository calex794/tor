// Static CommonJS bridge for pinned modules; no eval, network or Node runtime.
const torSpellModules = Object.create(null);
const torSpellLoaded = Object.create(null);
function torSpellRequire(id) {
  if (Object.hasOwn(torSpellLoaded, id)) return torSpellLoaded[id].exports;
  const factory = torSpellModules[id];
  if (!factory) throw new Error("Missing spelling module");
  const module = { exports: {} };
  torSpellLoaded[id] = module;
  function localRequire(request) {
    if (!request.startsWith(".")) return torSpellRequire(request);
    const parts = id.split("/").slice(0, -1);
    for (const part of request.split("/")) {
      if (part === "..") parts.pop();
      else if (part !== ".") parts.push(part);
    }
    return torSpellRequire(parts.join("/"));
  }
  factory(module, module.exports, localRequire);
  return module.exports;
}

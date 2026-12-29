"use strict";

// C-06 / D-06. These fixtures dedicate one buyer to each viewport. Read
// the whole purchase set in one snapshot so a missing purchase cannot look
// like an unopened chapter. Issuance alone never proves browser delivery.
const assert = require("node:assert/strict");

function firstExposureRows(pg, buyer) {
  assert(Number.isSafeInteger(buyer) && buyer > 0);
  const output = pg(
    "SELECT p.id, p.chapter_id, p.version_id, p.first_grant_tracking_version, " +
    "e.object_kind, extract(epoch FROM e.granted_at)::text, " +
    "(e.user_id, e.chapter_id, e.version_id) = (p.user_id, p.chapter_id, p.version_id) " +
    "FROM chapter_purchase_facts p LEFT JOIN chapter_purchase_first_exposures e " +
    "ON e.purchase_id = p.id WHERE p.user_id = " + buyer + " ORDER BY p.id"
  );
  return output ? output.split("\n").map(line => line.split("|")) : [];
}

// 'opened' follows the actual fixture visit order, independent of SQL ordering.
// Keep the original timestamp at PostgreSQL precision across retries and V2.
function trackFirstExposures(chapters, purchaseIds) {
  const first = new Map();
  return (rows, opened) => {
    assert(Array.isArray(rows) && rows.length === chapters.length,
      "expected one purchase fact per checkout item");
    assert(Number.isInteger(opened) && opened >= 0 && opened <= chapters.length);
    for (const [index, chapter] of chapters.entries()) {
      const id = purchaseIds.get(String(chapter.id));
      assert(typeof id === "string" && /^[1-9][0-9]*$/.test(id));
      const matches = rows.filter(row => row[0] === id);
      assert(matches.length === 1, "missing or duplicated purchase");
      const [, chapterId, version, tracking, kind, timestamp, sameEdition] = matches[0];
      assert(chapterId === String(chapter.id) && version === String(chapter.version),
        "purchase no longer points to the pinned edition");
      assert(tracking === "c06-first-issue-v1", "unknown tracking is not an unopened chapter");
      if (index >= opened) {
        assert(kind === "" && timestamp === "" && sameEdition === "",
          "checkout, replay or a sibling grant marked an unopened purchase");
        continue;
      }
      assert(kind === "chapter" && sameEdition === "t" && /^[0-9]+(?:[.][0-9]+)?$/.test(timestamp),
        "expected the first chapter grant for this buyer and edition");
      if (!first.has(id)) first.set(id, timestamp);
      assert(timestamp === first.get(id), "retry changed the first issuance time");
    }
  };
}

module.exports = { firstExposureRows, trackFirstExposures };

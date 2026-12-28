# MATCH-03 — recommendation administration workspace

F recommendation policy + H-08/H-11/H-12. Existing NEwBOO admin/recommendations.html is the presentation reference, not its retired measurement/model architecture.
- State, saved organic shares, preview, model/version, editorial and audit history are separated; actual enable flag shown. Saved 50/40/10 and 70/30 defaults only on explicit action; 0 is valid. Two compact groups, server-rendered sums, optional local JS warning without requests/storage/tracking. Native forms and CSP remain; invalid save returns 422 with explanation and no write.
- Restore defaults separate from save; history shows date and ratios, exact actor/operation identifiers under details. Revision restoration creates a new revision. Existing CAS, CSRF, live-role and read-only preview boundaries preserved.
- Preview form keeps IDs and explains them, uses existing GET and shared admin shell. No verified bounded book/chapter picker in this route; no invented endpoint. Contextual control algorithms/activation untouched.
- Real PG/Chromium: no-JS saved sums, invalid submit and unchanged DB, JS draft sums with no persistence, save including zero, defaults, audit rollback and ACL. Existing history and no proof tests retained. Candidate CI/manual acceptance pending; no deployment.

# ACCOUNT-DROPDOWN

A single account trigger (avatar, bounded name, chevron) opens the shared
native HTML auto popover on desktop and compact headers. The menu groups
existing reader, author and account links, with CSRF-protected POST logout
at the bottom. Escape, outside click, keyboard navigation and native
disclosure remain usable under script-free CSP. No new routes, database
lookups, balance projection or authorization rules.

The Book V14 shell uses the same menu, without a nested disclosure.
The existing mobile navigation is retained as a fallback; unsupported
popover browsers retain a link to the cabinet. Current appearance controls
stay separate, including the native Book V14 theme control.

Acceptance: real Chromium with authenticated, guest and JavaScript-disabled
sessions; 320/390/640/1440 viewports; bounded menu, keyboard and light-dismiss,
no header layout shift, content-fitted width (no unused horizontal column),
guest isolation, no CSRF disclosure on admin reports.
No unconditional screenshot output.

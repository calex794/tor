# Shared outer shell geometry

The site uses one outer container width (1344 CSS pixels maximum) and one horizontal gutter (20 px, 14 px at widths up to 640 px). The header, footer, catalog, home, library, author/account workspace, book detail, moderation and admin shell use the same token from site.css. Internal reader text widths, narrow forms, quote cards and modal widths stay independent. The book page retains its specialized native header controls; only the outer edges are shared.

The root reserves a stable vertical scrollbar gutter so navigation between short and tall pages cannot move a centered container. Browsers without scrollbar-gutter support retain a vertical scrollbar.

Acceptance: real Chromium navigation across public pages and authenticated catalog/library/account pages at a fixed viewport, desktop wide and mobile; admin shell geometry in both themes; and a short-to-long document check with classic scrollbars. Compare bounding rectangles rather than screenshots alone. No routing, data, authorization or deployment changes.

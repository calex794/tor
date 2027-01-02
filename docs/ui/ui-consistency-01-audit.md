# UI-CONSISTENCY-01 — R01: инвентарь реализации и источников данных

Дата: 02.01.2027. Исходная проверенная ревизия main: `595a2ab1981262c42fbd2cb2062da83552af1005`.
PR [#2214](https://github.com/calex794/tor/pull/2214), ветка h/ui-consistency-01. [Roadmap](ui-consistency-01.md), [реестр 26 пакетов](https://app.notion.com/p/44932a84beec81fd8075db22a5964b25).
Статус: **R01 в работе; статическая выборочная сверка и трассировка всех пакетов, не полная функциональная приёмка**. Файлы ниже проверены по исходному SHA, если прямо не отмечено «путь из дерева» (наличие пути не доказательство поведения). Новых runtime-изменений в этом коммите нет.

## A. Baseline и способ проверки

- Git tree по указанному SHA: 4973 entries, 4392 blobs, truncated=false. Это инвентарь, не заявление о построчном анализе 4392 файлов.
- Compare main...h/ui-consistency-01 до этого коммита: ahead 1, behind 0, один добавленный roadmap. Проверенные AGENTS.md, architecture/modules.toml, docs/roadmap/{decisions-v1.md,api-v1.md,data-and-events.md,tasks.tsv,README.md}, визуальный контракт #2112.
- Main exact-SHA push checks: [Repository rules](https://github.com/calex794/tor/actions/runs/53224183714), [Integration CI](https://github.com/calex794/tor/actions/runs/53224183787), [Rust fuzz smoke](https://github.com/calex794/tor/actions/runs/53224183701) — success. Запрошен список jobs Integration CI: 25/25 success (select, preflight, demo tests/release, current/historical pg-rec-browser, author-cover, postgres-runtime reading/foundation/commerce, s3-cover-build, reader-browser, pg-reading-analytics, image, purchased-v1-recovery, s3-provider, f02-100k, sealed-remote-copy, crypto, paid-private-e2e free/import/paid, visual, migrations, ci-required). Это baseline main, не приёмка PR.
- CI не доказывает ещё не реализованные требования. Не измерены SQL plans, counts/latency, нагрузка, браузерные снимки нового дизайна. Дальнейшие замеры R01.4 — обязательны.
- Правила: H только интерфейс, A–G владеют бизнес-фактами; I — общие контракты/миграции/wiring. Сохранить production target 400/limit 600 и tests 800/1000; не заменять архитектурные проверки собственными послаблениями.

## B. Матрица требований

Статусы: **P** — частичная действующая основа, требуется доработка/интеграция; **G** — видимый разрыв в проверенном коде; **D** — зависимость/исключение; **Q** — обнаруженная семантическая коллизия/не подтверждённый источник. Ни один пакет не принят полностью по этому аудиту. Для ранних диапазонов 1–110 соблюдаем тематическую трассировку, а не изобретаем номера; 187–191 имеют повторную нумерацию, поздние решения важнее.

Сокращения путей: W=crates/web/src, WT=crates/web/tests, B=crates/books/src, C=crates/reading/src, D=crates/commerce/src, E=crates/social/src, E-disc=crates/discussions/src, F=crates/recommendations/src, Ref=crates/referrals/src. Tests в последнем столбце — существующие кандидаты из git tree + требуемые новые проверки; не утверждение, что все тесты уже проверяют новый контракт.

| Пакет/номера | Статус | Существующая основа и конкретный разрыв | Этап / владелец | Проверка |
| --- | --- | --- | --- | --- |
| 1 / 1–7 | P/G | W/pages/book_detail_presentation.rs: человекочитаемый original_language уже есть; W/book_follow_page/owner_preview.rs: независимый вывод исходных полей. Аудит create form и server target_language ещё нужен. Не менять identity (source_identity,target_language). | R03.1 B/H | auth_postgres/h_author_index_cases.rs + create/empty/ru |
| 2 / 8–15 | G | W/book_follow_page/owner_preview.rs: notice() формирует большую section с объяснением, причиной и состоянием; сохранить retry, CSRF, live owner check и noindex, перенести статус. | R03.2 B/H | pending/rejected/approved/blocked + negative ACL |
| 3 / 16–25 | P/G | owner_preview.rs и pages/book_detail_presentation.rs разные renderer/projection; canonical /books/{id} уже есть. Общий visual renderer, реальные tabs, links/statistics, без закрытой metadata leak. | R03.1–2 B/C/E/H | paid_private, author_cover_pg_visual_smoke, exact-book V14 |
| 4 / 26–35 | P | W/author_pages/owned_book_list.rs использует owner_cover_action; owner_preview тоже. Проверить resume, zero chapters/follow/library и четыре tabs. 32 source only properties, 34 no switch. | R03.2–3 B/C/E/H | c08_pending_library_http_pg, cover/follow/zero chapter |
| 5 / 36–50 | P/G | W/book_follow_page/owner_toc.rs и B/services/author_toc.rs: scheduled/republishing/delayed state, read_state, отдельные действия, GET на settings/chapter-order. Не возвращать отдельный TOC manager; единая компактная таблица, pencil, title/editor/read. | R03.4 B/C/D/H | author_shared_toc_visual.cjs, paid_author_pg, scheduled_release_http_pg |
| 6 / 51–65 | P/G | owner_toc.rs: кнопка «Групповые действия» ведёт на отдельную страницу; в дереве B/repositories/postgres/chapter_bulk_schedule{,_change}.rs и scheduled_release_http_pg/bulk_* tests. Переиспользовать команды, добавить inline selection/preview/result, проверить доступные price/delete operations. | R02.4/R03.5 B/D/H | bulk_schedule, bulk_schedule_change, bulk_archive, bulk_publish, new mixed authorization |
| 7 / 66–80 | P/G | C/repositories/book_stats.rs: opens/purchases/thanks уже есть; OwnerTocChapter не содержит этих метрик и comments. Batch page projection, first release date. 68 income excluded, 74–75 fixed columns. | R03.6 B/C/D/E-disc/H | book_stats_http_pg + TOC batch / first release / no income |
| 8 / 81–95 | D | Исключён, #2202 и #2205. Только navigation/visual contract; editor internals не трогать. | External / R03 | integration regression |
| 9 / 96–110 | P/G | W/author_pages/owned_book_list.rs + B/services/owned_book_list.rs: basic owner card, canonical link, cover lazy; DTO только id/title/state/chapter_count/paid_count/last_release_date. Требуется final compact card, independent statuses, 4 actions, richer read projection. | R04.1–2 B/C/D/E/H | h_author_index_cases + visual/card ACL |
| 10 / 111–125 | G | B/repositories/postgres/owned_book_pages.rs: search title or exact decimal id, filter all/moderation/unpublished, order id desc; нет согласованного DTO для остальных фильтров/сортировок/total. | R04.3 B/H | query bounds, multilingual search, filters/count/sorts |
| 11 / 126–140 | G/D | В проверенном owner list нет bulk book selection; domain commands надо инвентаризировать прежде чем адаптировать. 137–138 исключены, никаких bulk delete/withdraw book. | R02.4/R04.4 B/D/H | preview + stale CAS + partial results + no delete |
| 12 / 141–155 | P | B/repositories/postgres/book_delayed_schedule/preview.rs: QueuePreview {waiting,legacy_schedules,blocked,next_moscow,last_moscow,reserve_days}, schedule and cursor/gap forecast. Использовать текущую семантику Moscow slots; пакетный порт, не вызов preview на каждую карточку. | R04.5 B/H | scheduled_release_http_pg + empty/disabled/completed/blocked + forecast parity |
| 13 / 156–176 | G | owned_book_pages.rs PAGE_SIZE=30, before=id; catalog_pagination.rs keyset both directions, не snapshot изменяемых метрик. Не заменять на OFFSET; R02.2–3. | R02/R04.3 B/C/F/H/I | mutable score/order, insert/delete, ACL revoke, return scroll, 25/50/100 |
| 14 / 177–191 | P/G | templates/account_nav.html + W/pages/account/workspace.rs: общая static nav, active route mapping, details groups; /me/layers highlights My Books. Нужен capability-aware menu, tabs/parents, counters. Preserve 2177/2084/2112/2055. | R05.2/R06.1–2 H/A–F | account_line_browser.cjs, account_library_navigation.cjs, ui_shell_* |
| 15 / 192–219 | P/G | W/auth/account_home.rs: name, replies, follow unread, revision counts, achievements, verified continue reading + separate paid-only; W/pages/account/account_resume.rs take(2) each, не три recent books. Author capability/read model/first-income gate отсутствуют в этой проекции. | R05.1/3 B/C/D/E/H | account_overview_contract.cjs + capability matrix |
| 16 / 220–234 | P/G | W/auth/settings_routes.rs: отдельные GET/POST /me/settings, /me/security/sessions, /me/notification-settings + email proof and password API; existing page handlers. Need tabs/canonical GET, preserve POST, settings/permissions inventory, no phantom integrations. | R05.4 A/C/E/F/H | account_settings_http_pg, account_sessions_http_pg, password_change_http_pg, native_account_forms.cjs |
| 17 / 235–249 | P/G | E/repositories/mail.rs mailbox preview/sent_at + activity keyset; group_mail.rs GroupConversation only id/title/is_creator, GroupMessage no timestamp in DTO; E-disc/repositories/inbox.rs received reply projection. Need group metadata/unread source, discussion tabs and draft scoping. | R06.1–2 E/H | mail_http_pg, support/e08_group_mail_http.rs, existing appeal tests |
| 18 / 250–267 | P/G | E/repositories/notifications.rs: UserNotification id/kind/title/body/url/created_at/is_read, list_section, mark_read/mark_all_read, policy filters before LIMIT; W/auth/notifications.rs current digest and routes. Need grouped presentation, categories, per-category mark, stable list, aggregate counts. | R06.3 E/C/H | mail_http_pg/support/e08_notification_open, privacy browser, read policy |
| 19 / 268–282 | P/G | E/repositories/creator_follows.rs FollowedCreator period_id/creator_user_id/display_name/started_day/source_book; W/auth/creator_follows.rs page 20 by period cursor; W/pages/creators.rs minimal card/unfollow. Need allowed stats/updates grouped per book, lazy, paid/access semantics, per-creator settings; 279 removed, 280 inline. | R06.4 E/B/C/D/H | follows HTTP, actor-scoped new chapters, paid acquired/free/denied tiles |
| 20 / 283–298 | P/G | E/repositories/book_collections.rs: owner/title/description/visibility/revision, list(viewer) LIMIT 50, detail LIMIT 100; W/auth/collections.rs CRUD, rate/comments. Saved collection relation/count not verified; no fiction. | R06.5 E/B/H | s009_collections_http_pg + visibility/covers/saving/filters |
| 21 / 299–314 | P | D/domain/layers.rs: Prepaid30Days/Lifetime, status active/hidden/blocked and one published_terms pair; W/auth/layer_routes/layer_books/* and D repositories for composition/offers/entitlements/sales exist (tree). Separate owner list, real terms, bounded metrics, preserve grants. | R07.1 D/H | layer_checkout_http_pg, layer_picker_http_pg, layer_storefront_http_pg |
| 22 / 315–329 | P/G | B/services/personal_books.rs DTO id/title/description; B/repositories/personal_books.rs owner-scoped list LIMIT 100, chapters LIMIT 1000. Need projections/filters/paging, common visuals only, no storage/rights/public commerce changes. | R08.1 B/C/H | s033_personal_http_pg; long list + cross-actor denial |
| 23 / 330–348 | P/Q | C/repositories/book_stats.rs one-book report, daily last 30 UTC, unique lifetime, current rating sums/votes, chapter page; W/auth/book_stats_http.rs CSV, continuation_stats.rs separate. Historical period-unique, rating change, subscription/collection history not proved; purchases gross != earnings. | R07.2/5 C/B/E/D/F/H | book_stats_http_pg, continuation_stats_http_pg; exact metric/date/report |
| 24 / 349–370 | P/Q | D/repositories/creator_finance.rs totals wallet/combined/gross/reversed/immature/mature/holds/reserved/available, earnings/refund/payout rows. W/auth/creator_finance/statement.rs tabs accrued/refunds/requests bounded 50/50/30, not requested tabs/full history. Payout feature opt-in OFF by default, posted != bank settlement. Need first-income capability and ledger-authoritative period data. | R05.1/R07.3–5 D/H | s039_payout_* PG, refunds/reversal/history/share/negative actor |
| 25 / 371–381 | P/Q | W/auth/rankings.rs existing private book pair comparison/ordinal placements (NOT user points); F/services/achievements.rs 6 thresholds 1/10/50/100/250/500 unique completed chapters. Ref/repositories/postgres.rs ReferralOverview counts active/under_review/blocked/expired + code; W/pages/referrals.rs explicitly without earnings/invited identities. Need preserve these semantics; source/authorization for 371–374/378/380 unresolved. | R08.2–3 F/H | f05_ranking_cases.rs, s046_achievements_http_pg, referral_share_browser_smoke.cjs |
| 26 / 382–400 | P/G | shared account_workspace(), current nav/template, UI-VISUAL-CONTRACT and shell tests. Need shared components/data contracts and evidence across all screens. | R02/R09 H/I/all owners | check_feature_layout.py, check_roadmap.py, ui_shell_contract.test.cjs, ui_shell_coverage.py, Integration CI |

Coverage: 26/26 пакетов внесены в карту, диапазон 1–400 покрыт с явным 81–95 external и 137–138/279/34 исключениями; не считать это 400 реализованными функциями. Нужна детализация подкоманд и источников на конкретном этапе, без изменения решения владельца.

## C. Доказанные особенности источников

### C1. Owner list и стабильный порядок

`crates/books/src/repositories/postgres/owned_book_pages.rs`:
- Один вызов SQL, CTE candidates → page AS MATERIALIZED → CROSS JOIN LATERAL aggregate, page_size+1; owner scope before LIMIT. Это не N+1 HTTP/SQL calls, но lateral агрегат выполняет per-book DB work: оценить EXPLAIN, не объявлять линейный scan устранённым.
- Фильтры legacy all/moderation/unpublished. SQL исключает deleted/admin_hold. Не расширять owner access произвольно: сверить approved BOOK-STATE #2173 и права участника; не приравнивать «показывать состояние» к праву читать/изменять закрытый объект.
- Порядок id DESC + before id защищает forward pagination от вставки новых больших ID, но не обеспечивает фиксированный порядок mutable metrics, total/filter membership и возврат. Catalog current keyset сохранять там, где он соответствует контракту, не выдавать его за snapshot.
- R02: сначала benchmark and bounded snapshot design. Live ACL at read and mutation, no cross-user token, no long PG transaction; revoked rows not leaked through count/cover. Смена metrics не сдвигает order, refresh starts new snapshot. Не создавать persistent list cache без лимитов.

### C2. Queue и TOC

- B/repositories/postgres/book_delayed_schedule/preview.rs: current schedule cursor, calendar Moscow, gap-aware offsets, skip disabled/empty/blocked. Reuse shared forecast; reserve must match slot projection, not count/chapters_per_day approximate.
- B/services/author_toc.rs includes display_order_revision, scheduled_utc, in_delayed_queue, queue_date_moscow, republishing, reader_visible; retain revision and current purchase rights. Owner_toc render gates paid editor/read href; cannot add universal read link that bypasses these checks.
- Current chapter bulk scheduling/archive/publish tests are candidate reuse. Product-specific deletion, price and payment transition behavior must use owner services and current contracts. Do not equate archive with deletion until checked.

### C3. Analytics

- C/repositories/book_stats.rs report() uses short repeatable-read read-only transaction; configured statement_timeout 750ms, lock_timeout 75ms, transaction_timeout 850ms, work_mem 2MB, no parallel workers. Keep bounded work.
- opens / anonymous / authenticated / repeated / distinct registered all-time, first authenticated daily, purchases, gross purchase_minor, completion, thanks, current bookmarks/likes, work/translation ratings. Chapter stats do not contain comments. 30 UTC days only in current daily query; day rows represent firsts, not arbitrary-period distinct readers. No valid reconstruction of unique period readers by summing daily uniques or chapter uniques.
- Source tables visible: book_chapter_open_daily, book_open_readers, book_chapter_open_readers, chapter_purchase_facts, reader_chapter_completions, chapter_thanks, reader_library_items, book_likes, user_book_star_ratings. Existing snapshots of current state are not historical add/remove or rating events.
- Existing /books/{id}/stats CSV and continuation reports reuse; ensure actor authorization at HTTP and domain port, do not export raw reader identity.
- R01.3 remaining: exact event schema/retention, query plans, comments counts, character counts without loading full chapter text, roles/aliases/taxonomy, unread definition, cross-book unique count, exports. Missing history = unavailable, not zero.

### C4. Financial and Layer facts

- D/repositories/creator_finance.rs owns exact money and refund/hold/reserve projections. W/auth/creator_finance.rs only reserves payout when TOR_CREATOR_PAYOUT_REQUESTS_ENABLED=1; do not activate from UI changes. Current posted text explicitly says bank transfer unconfirmed. Keep that distinction.
- First-income gate should come from authoritative historical book-related accrual fact, not current available balance, current gross net or number of books. Reader-wallet topups/referral rewards not book earnings. Verify Layer/adjustment history and actor retention with D before implementing.
- D/domain/layers.rs explicitly supports prepaid_30d/lifetime. One current offer/term is represented; do not display both prices unless actual published options support them. Existing grants are immutable. Sales, active accesses, composition revision and income must be D-owned projections; new collage must honor book visibility. No mass edit.

### C5. Social data and privacy

- Direct mailbox supports preview/time and mutable activity sort; group projection currently lacks those fields. Inspect group membership/message facts and unread consumer before extending, no fabrication of unread or exposure outside group.
- Notification list already filters by actor, source policy and section before LIMIT; keep dedup/grouping separate from individual record IDs and read-state. #305 may affect revision unread semantics. Do not group private bodies or financial/moderation decisions. Low queue and error grouping require actual authorized events; no simulated notification records.
- Creator follows use period_id and source book; count/last activity/chapters are separate authorized projection. Need batch sources with B/C/D access; use public actor view for book count, own entitlement for paid lock/check, no private text.
- Collections list/CRUD exists; saved collections and save counts not confirmed by inspected DTO or list query, check other modules/migrations first. Do not confuse rating/like with save or collection with Layer/personal folders.
- Private drafts of messages must remain scoped to actor/dialog and never reused on another account. No new server draft store until ownership and retention are specified.

### C6. Product semantics requiring owner clarification — independent work can proceed

Q01 (371–374): existing /me/rankings is explicitly «Выберите книгу, которая понравилась больше. Ваш рейтинг виден только вам.»; it renders ranked_books with place and tie. F-05/S008 personal book ranking; open PERF-STATIC-19 #2204 relates to deterministic ranking. The proposed mockup used user place and points, but the approved 381 says algorithms unchanged. Preserve pairwise comparison, no invented global user leaderboard, points, or scoring rules. Achievements (375–376) can reuse real thresholds/progress (F-12/S046), without turning them into points. User needs to decide if a separate user-score feature is actually wanted; not silently add it.

Q02 (378,380): pages/referrals.rs explicitly documents private dashboard «without earnings or invited identities». Existing ReferralOverview exposes attribution counts and codes, not earnings/identity. Review S052 policy, other authoritative reward facts and privacy permission; if no reward model exists, keep unavailable (not 0 PC). History may require privacy-preserving status/date without identity. Do not expose invitee name or introduce reward rules merely because the draft mockup used them. Continue existing link and counts.

Q03: 1–7 auto-Russian target on HTML create only. Existing identity and API contract include target_language. Audit actual form and defaults; preserve API/identity and existing non-Russian data, coordinate with B/I if a contract change is genuinely needed. Do not overwrite all language values.

## D. Parallel branches: file-level overlap check

All eleven listed are open at this audit; exact heads recorded to detect drift. File examples from changed-filenames response, not claim that every file will conflict. No cherry-picks performed.

| PR | Head | Changed files | Relevant intersection / boundary |
| --- | --- | ---: | --- |
| #2173 | b0429af5920c12b6186c91a6a1d3ba457b704066 | 4 | crates/contracts/src/access/book_state.rs; use contract, not second state model |
| #2174 | 50f45837ab01078cfac9b2a1144e69ba7e896f0c | 93 | book_detail_http.rs, pending.rs, book_detail_shelves.rs, library add/action, notification_delivery, author index tests; high collision risk R03/R04/R06 |
| #2180 | 895bf83cd5272284164424e65f092ce028440bb3 | 7 | pages/library.rs, library/navigation.rs, shell.rs, C08 test, reader_visual_smoke; no library nav duplicate |
| #2183 | 603d781ccd249c62639440c864c9500e5e15905b | 45 | library_page.rs, auth_postgres, reader/author visual tests; global shell/CSP not duplicated |
| #2189 | 77d1d61e86ac984ee0ae66ee63f1413bb8a35644 | 52 | books/services/author_toc.rs and import subsystem; interface only |
| #2190 | ba14d74dea9460abddc47579d72d4ed6ab814e4f | 5 | paid registration draft form; preserve gates, coordinate TOC/edit |
| #2202 | d2333f6763e4b96019c0fb887c68d4ae3ba5abac | 14 | tools/author_chapter_visual_smoke.cjs; no editor duplication |
| #2205 | 7af94829446d491dd26d805c68e27f7dc9fb0f63 | 35 | tools/author_chapter_visual_smoke.cjs; no spellcheck duplication |
| #2207 | 0dfddb462172774dec6147adc80fa90e5221f56d | 17 | admin-specific docs/browser helpers; do not change admin shell |
| #2200 | 94c4f37c603e70226fce1f05940857912fa6899a | 10 | security dashboard out of scope |
| #2185 | a947feb7eb59631cfc83eb66342cda8ec8f6cde5 | 5 | tools/author_chapter_visual_smoke.cjs; preserve explicit save |

Other known intersections: #2204 personal ranking algorithm; #305 read/unread revision; #204 paid purchased V1; #391 taxonomy. Exact current HEAD/file overlap for these and TEAM-REDESIGN still to resolve before respective stages. Keep H and I coordination for shared tests and files.

## E. Acceptance inventory and remaining audit work

Available test paths from source tree:
- Owner/book: WT/auth_postgres/h_author_index_cases.rs, WT/book_follow_http_pg, WT/book_stats_http_pg.rs, WT/scheduled_release_http_pg/{bulk_archive,bulk_publish,bulk_schedule,bulk_schedule_change,delayed_template}.rs, WT/paid_author_pg, tools/author_shared_toc_visual.cjs, tools/author_chapter_visual_smoke.cjs.
- Account: WT/account_access_audit_pg.rs, WT/account_sessions_http_pg.rs, WT/account_settings_http_pg.rs, WT/auth_postgres/h_account_cases.rs, tools/account_overview_contract.cjs, tools/shared_shell_geometry.cjs, tools/native_account_forms.cjs.
- Community: WT/mail_http_pg.rs, WT/support/e08_group_mail_http.rs, WT/support/e08_notification_preferences.rs, WT/s009_collections_http_pg.rs, tools/mail_browser_pg.cjs, tools/s015_notification_privacy_browser_pg.cjs.
- Finance/reading: WT/layer_checkout_http_pg.rs, WT/layer_picker_http_pg.rs, WT/s039_payout_{admin,post,quote}_http_pg.rs, WT/s039_payout_step_up_pg.rs, WT/continuation_stats_http_pg.rs, WT/paid_grants_s3_pg, WT/s033_personal_http_pg.rs.
- Ranking/referral: WT/auth_postgres/f05_ranking_cases.rs, WT/s046_achievements_http_pg.rs, tools/ranking_visual_smoke.cjs, tools/referral_share_browser_smoke.cjs.
- Performance/architecture: tools/check_feature_layout.py, tools/check_roadmap.py, tools/ui_shell_audit.cjs, tools/ui_shell_contract.cjs, tools/ui_shell_coverage.py, tools/ui_shell_measurements.cjs, tools/client_perf_acceptance.cjs, tools/client_perf_scale.cjs, tools/client_perf_private_toc.cjs, tools/client_perf_real_paid_toc.cjs.

Remaining:
- [ ] R01.1 finish route/feature wiring and source/test implementation inspection, authoritative V14 retrieval, remaining branch collisions.
- [ ] R01.2 decompose audit ranges into individual executable acceptance items where exact product wording known. 26/26 packages mapped above.
- [ ] R01.3 finish data sources, schema/events/retention and permissions; classify available vs unavailable metrics. Resolve Q01/Q02 without blocking unrelated work.
- [ ] R01.4 run real PG baseline and visual captures on exact main with test fixtures: counts 0/1/25/100/large, repeated mutable pages, long TOC, actor permissions; collect EXPLAIN, query count, p50/p95, payload, memory. Existing main CI green is not a replacement.
- [ ] R01.5 resolve remaining collisions and I review for new contracts/snapshots/aggregates; then close R01 gate.

No VPS action, no SQL migration, no runtime code, no feature enabled. Status of R02–R09 remains planned.

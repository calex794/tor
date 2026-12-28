# FLOW-08 — редакционное продвижение собственных книг

## Принятое основание и область

[S042, решение владельца от 11 ноября 2026](https://app.notion.com/p/40432a84beec81378f36e7e103841e6c)
и [BR-047](https://app.notion.com/p/3f632a84beec8140a38fc8ee06a3e58f)
задают первый период: каталог состоит из собственной продукции, платных
рекламодателей пока нет. Администратор вручную назначает книги в отдельном
редакционном режиме. Платная кампания не создаётся даже с нулевой ценой.
Владение областью F зарегистрировано как `tor-ads`; I связывает её с A/B/H.

Платные Legacy / Chapter Ads, wallet, escrow, settlement, publisher earnings,
реферальные выплаты и долги остаются отдельной будущей областью
[ADS-01…16](../roadmap/ads-execution-contract.md). Этот пакет их не завершает.
Наличие платных глав для редакционного назначения не требуется.
«Сюрприз» — отдельный сценарий; фиксированные места ниже не заменяют его.

## Три исходных места и пилотная промополоса

| Ключ | Действительный путь | Положение |
| --- | --- | --- |
| `home_promo_strip` | `/` | HOME-PROMO-01: до 40 уникальных редакционных книг в горизонтальной витрине над главной; при наличии витрины прежняя редакционная полка не дублируется |
| `home_featured` | `/` | отдельная полка «Выбор редакции», fallback для промополосы |
| `book_detail_related` | `/books/{id}` | блок других книг после связанных книг |
| `chapter_end_free` | `/reader/{chapter_id}`, `/read/{chapter_id}` | после текста доступной бесплатной главы |

В каталоге, поиске, платной читалке, сохранённом снимке библиотеки и приватном
административном тексте таких блоков нет. PROMO-P1 добавляет только редакционную
полосу для существующей публичной B-книги; не добавляет внешнюю ссылку Boosty,
скидку, пакет, новую рекламную оплату или пользовательскую атрибуцию.
Полоса использует существующие A/B/REC проверки и анонимный FLOW proof.
Публичный rollout остаётся default OFF под TOR_EDITORIAL_PROMOTION_ENABLED. `/read/{id}` здесь — только текущая
опубликованная бесплатная глава с повторной проверкой сессии и прав. На карточке и после
главы текущая книга исключается. Карточки содержат экранированный заголовок,
явную подпись редакционного выбора и обычную ссылку на книгу. Текста глав,
произвольных рекламных HTML, внешних URL и оплачиваемых обещаний нет.

`TOR_EDITORIAL_PROMOTION_ENABLED=1` включает публичные места; по умолчанию
они выключены. Управление доступно и при выключенной выдаче, с явным
сообщением о состоянии. Изменение флага требует перезапуска; rollout или
выкладка не являются частью слияния исходников.

## Управление без JavaScript

`GET /odmen/promotion/editorial` выводит форму создания, расписание, статус,
предпросмотр и ссылки на агрегаты. `POST` того же пути принимает обычную
`application/x-www-form-urlencoded` форму. Ссылка из кабинета есть только
у действующего администратора. Анонимный запрос получает 401, читатель и
модератор — 403. Каждый ответ закрытый: `Cache-Control: no-store`,
`X-Robots-Tag: noindex, nofollow`. Прежде чем разбирать пользовательские
ошибки, обработчик проверяет живую сессию и роль A.

| Действие | Условие | Следующее состояние |
| --- | --- | --- |
| `create` | доступная B-книга, допустимое расписание | `draft`, revision 1 |
| `update` | `draft` или `paused`, точная revision | то же состояние, revision +1 |
| `activate` | `draft` или `paused`, конец в будущем, текущая доступность книги | `active`, revision +1 |
| `pause` | `active`, точная revision | `paused`, revision +1 |
| `end` | любое незавершённое состояние, точная revision | терминальное `ended`, revision +1 |

Книга и место после создания неизменяемы. Для другой книги/места создаётся
новое назначение; активное расписание сначала приостанавливается.
`active` означает выдачу только в полуоткрытом интервале `[starts_at,ends_at)`;
будущее начало не запускает показ немедленно, истёкший конец прекращает его
без зависимости от фоновой задачи. Приоритет 0–100, более высокий раньше.
Даты — RFC3339 с явным смещением, точность до секунды; сервер нормализует их
в UTC. Интервал больше нуля и не больше 366 суток.

Каждая форма получает независимый случайный 43-символьный base64url
`command_key`, CSRF и `expected_revision`. Same-Origin обязателен. Повтор
того же ключа и нормализованного payload возвращает прежнюю квитанцию,
в том числе после последующих изменений. Тот же ключ с иным payload и
устаревшая revision дают 409. Ключ хешируется SHA-256, сам ключ не хранится.
Параллельные повторы сериализуются advisory-lock по администратору и ключу.

В одной PG-транзакции повторно проверяются действующие A user, session и
administrator role с `FOR SHARE`, затем меняется назначение, пишутся квитанция
и неизменяемый журнал. SQL-триггеры требуют тот же живой session digest,
исключают смену источника и завершённой записи. Прямое удаление назначения
запрещено; разрешён лишь каскад при удалении B-книги. Журнал и квитанции
содержат действия администраторов, не читателей, и остаются после удаления
книги. Никаких записей D/кошелька, чтения или профилей нет.

## Выдача и ограничение работы

`rec_materializable_books` остаётся B-владельцем обнаружимости: public,
active, без hold/deleted/pending_deletion, с допустимым возрастом аудитории.
Назначение и активация заново проверяют этот источник. Выдача одним SQL
проверяет текущую сессию A, активный аккаунт, adult opt-in или pro_adult grant,
текущее пользовательское «Скрыть» P1 и доступность исходной книги страницы.
Гость получает только basic/general. Перед приёмом наблюдения общая FLOW
служба также проверяет текущие права и назначение.

Выборка сначала фильтрует текущую доступность и права, удаляет повторения
книги, затем берёт не более 40 карточек для `home_promo_strip` и не более четырёх для остальных мест по `priority DESC,id`. Для верхней витрины это граница списка, а не число видимых в окне карточек. HOME-PROMO-02 циклически сдвигает книги внутри каждого равного приоритета на одну позицию каждые пять минут UTC; высший приоритет остаётся впереди. При наличии активного размещения свободные места до общего лимита 40 заполняются доступными новинками каталога, с отдельной органической атрибуцией.
Недоступные или повторяющиеся ранние назначения не вытесняют доступную
следующую книгу. Для места `chapter_end_free` дополнительно исключается
редакционная книга с явно несовместимыми жанрами: когда у исходной и
продвигаемой книги заданы непустые наборы жанров, нет общих жанров и нет
общих тегов. Совпадение хотя бы одного тега позволяет тематический мост.
Если жанры одной книги не заполнены, несовместимость не доказана: такую
кампанию не скрываем. Для главной и карточки книги этот фильтр не
применяется; при отказе продвижения свободные места полки занимают
органические рекомендации по действующим квотам. Это ограничение контекста,
а не персональное отслеживание и не гарантия коммерческой конверсии.
Объём ответа и время SQL ограничены; равномерное
распределение и коммерческая цель не обещаются. Управление — keyset по ID,
50 записей + один признак
следующей страницы, без OFFSET и полного списка в ответе.

SQL имеет statement timeout 750 ms и lock timeout 75 ms; вся дополнительная
публичная операция ограничена 400 ms, административная — 950 ms. Ошибка
редакционного блока оставляет основную страницу/текст доступными и убирает
блок. Ошибка административного отчёта даёт 503, не ложный пустой результат.

## Одна служба наблюдений FLOW

Доверенный SSR-рендерер получает `ObservationIssuer` из общего runtime FLOW
и передаёт `CardObservation {book_id,surface,editorial:{campaign_id,revision,slot}}`.
В HTML появляется только непрозрачный серверный `data-flow-proof` и
`data-flow-link` на ссылке. Коллектор не извлекает доверенные campaign/book
поля из произвольного авторского HTML. Предпросмотр использует issuer `None`
и не создаёт возможностей, показов или переходов.

`PgEditorial` реализует `EditorialObservationGuard`: точные кампания,
revision, книга и место должны ещё действовать, расписание быть текущим,
книга — доступной в B. Интегратор передаёт тот же guard в общий коллектор.
`60%` видимости не меньше `1000 ms` при видимой вкладке — наблюдавшийся
показ; DOM-вывод, возможность выдачи, показ и переход считаются раздельно.
Отсутствующий сигнал, отключённый JavaScript или блокировка коллектора не
доказывают нулевую экспозицию. Это наблюдения карточек, не уникальные люди,
не оплачиваемые показы и не защита финансового settlement от мошенничества.

Кампания ведёт на
`/odmen/audience/exposure?source=editorial&campaign={id}&days=7`.
Узкий `EditorialObservationGuard::campaign_book` сообщает общему отчёту
единственную назначенную книгу, включая черновик до первого события и
завершённую кампанию. Отчёт повторно применяет текущую доступность B.
Неизвестная кампания — 404; чужие книги каталога не входят в её строки,
books/unknown или группы. Смена книги в прежней кампании запрещена SQL и
сервисом, поэтому ретаргетинг не прячет историю другой книги.
Organic и editorial можно фильтровать независимо. Подтверждённое чтение
ведётся отдельным каноническим отчётом C. Наличие чтения книги в том же
периоде **не приписывается** редакционному размещению: индивидуальной цепочки
«показ → переход → чтение» в текущем договоре нет.

## Проверяемая приёмка

| Путь | Что обязан доказать |
| --- | --- |
| `cargo test -p tor-ads --lib` | строгая форма команды, временные границы, нормализация дат |
| `cargo test -p tor-ads --test editorial_pg -- --ignored --test-threads=1` | реальный PG, конкурентный replay, CAS, аудит, SQL-роль/сессия, возраст/Hide, расписание, три места, пагинация, отсутствие денежных/читательских фактов |
| `cargo test -p tor-web --test editorial_http_pg -- --ignored --test-threads=1` | живые HTTP-формы, права до ошибок ввода, CSRF/Origin, статусы, три реально встроенных места, self-exclusion, выключенный rollout, блокировка SQL не ломает главу |
| `node tools/editorial_pg_browser.cjs` | Chromium, native forms с выключенным JS, создание/активация/пауза/правка/завершение, 390/1440, скриншоты, действительные страницы, отзыв роли |
| `TOR_EDITORIAL_EXPECT_OBSERVATIONS=1 node tools/editorial_pg_browser.cjs` | итоговое объединённое wiring: реальные proof/view/click общих агрегатов и отсутствие счёта предпросмотров |

Тесты используют только отдельную loopback PostgreSQL `tor_ci`. Применение
и повтор миграции, CI и браузер на объединённом SHA обязательны; локальные
проверки отдельных частей не заменяют итоговую интеграционную приёмку.


## HOME-PROMO-01 — восстановление верхней книжной витрины (10.12.2026)

По решению владельца исходная однокнижная полоса заменяется горизонтальной витриной по образцу NEwBOO: до 40 уникальных действующих назначений, нативная прокрутка, обложка и название со ссылкой на Book, без клонирования DOM и без автопрокрутки. Проверка актуальности и дедупликация предшествуют LIMIT. Все три оформления сохраняют горизонтальный верхний ряд. Обложка подтверждается существующим пакетным B-read максимум для 40 id; без доступного адаптера, при отсутствии безопасной публичной обложки или при timeout используется штатный placeholder. На одну карточку — своё доказательство FLOW; отрендеренная карточка не означает видимость или оплачиваемый показ. Общий бюджет двух альтернативных мест 400 мс сохранён. Другие места и денежные контракты не меняются.

Приёмка: PG 42 кандидата, hold и дубли до LIMIT; SSR 40 карточек максимум, escaping, индивидуальные proof, честное отсутствие обложки; Chromium 390/1440, три кампании, горизонтальная прокрутка, no-JS и fallback после паузы. Метаданные последней главы и нагрузочная оценка увеличенного числа proofs — дальнейшие этапы. Ротация и органическое заполнение расширены следующим срезом HOME-PROMO-02; их приёмка отдельна. Ветка/Draft без деплоя до приёмки.


## HOME-PROMO-02 — ротация и органическое заполнение

- Ротация без истории читателя: после live ACL, расписания и дедупликации, внутри каждого приоритета циклический порядок ID по floor(epoch UTC / 300). Все позиции проходятся за N интервалов для неизменной группы из N книг. Это не гарантия фактических показов и не NEwBOO weighted pacing; более низкие приоритеты могут не попадать в список при заполнении старшими. Остальные места сохраняют строгий прежний порядок.
- Заполнение только при наличии хотя бы одной действующей книги верхнего слота и менее 40 занятых мест. F/REC возвращает до (40-N) новых книг по created_at/id после live actor ACL, проверок действующей сессии, Hide и исключения занятых ID. Отсутствие редакционного назначения сохраняет прежний fallback, а не создаёт новую пустую кампанию. Органические карточки маркированы «Из каталога», редакционные — «Выбор редакции». Organic proof имеет editorial=None, никаких платёжных или персональных событий.
- Дополнительная выборка до 75 мс, обложки до 100 мс, обе в остатке общего бюджета 400 мс. При сбое заполнения остаются уже отобранные редакционные книги; при сбое обложек — placeholder. Не меняются частотные ограничения, биллинг и право доступа к книгам/главам.
- Тесты: PostgreSQL rotation/order/cap, organic session/revocation/hide/exclusion, SSR unique and mixed proof, Chromium 390/1440 и no-JS; измерения на реальном объёме остаются обязательными до заявления о стоимости. Метаданные последней главы ещё не подключены.


## HOME-02A — weighted selection foundation (11.12.2026)

Product basis: [HOME V1 in Notion](https://app.notion.com/p/43132a84beec814b9d35f00f4b2bafa8). Replaces strict priority and equal-cohort rotation only for the upper home editorial slot. All other slots retain strict `priority DESC,id` and cap four. SQL first applies the unchanged live session/age/Hide/visibility/schedule rules and deduplicates campaigns per Book. It then returns at most 512 distinct eligible home candidates. If more than 512 qualify, select successive circular ID windows of length 512 using a five-minute UTC bucket; every candidate in a stable set is considered across consecutive windows, but weights are relative to the selected pool, not globally guaranteed. Returned rows are bounded; the SQL window still visits eligible rows and needs EXPLAIN/load proof. The five-minute seed is inherited as a temporary stable public window, not per-reader state. No new identity, history, money, background job or schema.

`domain/home_allocation.rs` implements source-independent integer weighted sampling without replacement, stable ordering by Book ID, bounded 512 candidates/40 slots, zero-weight exclusion, rejection of duplicate/invalid input and deterministic SHA256 public seed/draw. Each draw uses relative weights of remaining candidates; high weights raise chances but do not permanently exclude low ones. Existing priority 0..100 maps to weight priority+1 for this editorial adapter only, so historical priority 0 is not silently disabled. Neither this mapping, pool cap nor seed interval is a final configurable policy. Observed impressions are not selection probabilities. Owner diversity, cross-source quotas, fully organic shelf at zero campaigns, exploration, pacing from valid aggregates, admin settings and paid campaigns remain separate slices. Organic fill and other public routes unchanged. Preserve both parent PRs and accept on exact head before merge.

Tests: deterministic permutation, 10000-seed first-slot frequencies against 40/30/20/10, low-weight reachability, invalid inputs and integer extremes; existing PostgreSQL home scenario now varies priorities and compares returned order to the allocator on the actual transaction bucket, still validates hold/dedup/40 and unchanged fallback cap; Chromium scrolls the observed card into view because no campaign owns the first position. No changes to money, privacy, authorization or live rollout.


## HOME-03A — source-aware owner diversity (11.12.2026)

[HOME V1](https://app.notion.com/p/43132a84beec814b9d35f00f4b2bafa8). Introduces a pure bounded allocator for unique, already authorized Book candidates: Paid/Editorial/Organic source identity, actual optional owner_user_id, positive integer weight, hard paid/editorial ceilings and organic fallback. No user identity is stored. A zero ceiling or zero weight excludes candidates; duplicate Book across any sources fails closed rather than relabeling it. Upstream mixed-source deduplication remains necessary. The current live adapter uses the existing editorial candidate query and canonical books.owner_user_id; only HomePromoStrip changes. The other three slots retain their strict ordering and cap. Current SSR still fills organics separately; full mixed-source serving and fully organic zero-campaign fallback are NOT connected in this slice. Paid serving stays disabled.

The requested owner cap is max(1,floor(target*owner_percent/100)) for a nonempty target; unknown owner stays None as one conservative group, never fabricated IDs. Target is the maximum fill under hard source limits and total capacity. Enumerate the eight min-cut subsets of three source categories to find the smallest feasible owner cap; each weighted draw must preserve feasible completion. Thus no premature cap relaxation solely because a greedy draw exhausted an owner quota. Spacing avoids the preceding two owners when a feasible pick exists; may relax spacing locally, not a guarantee of optimal arrangement. Current editorial-only adapter: 40 slots, owner 30%, gap two, no paid; temporary engineering defaults pending configurable policy. Candidate rows <=512, integer arithmetic, O(8*N*slots) lookahead plus bounded owner-cap search. No new SQL migrations, billing, routes, or individual history. Exact source quotas for actual mixed serving remain a separate decision and integration.

Tests: three-source hard caps and organic fallback, disabled paid, adversarial greedy trap, unknown-owner scarcity, spacing and deterministic permutation, 576 exhaustive six-candidate inventory/quota scenarios compared with an independent subset oracle, invalid input and zero weight. PG home fixture uses 50 campaigns across four actual owners (20/10/10/10), live hold, duplicate, 40 unique and <=12 per owner. Validate exact head CI; load/EXPLAIN and post-merge acceptance remain outstanding.


## HOME-03B — mixed home serving (11.12.2026)

Replaces sequential editorial rendering then REC catalogue fill with one F-owned selection snapshot. Both pools share the same live discovery/session/age/Hide gate, canonical owner ID and one source-aware allocator. At most 256 eligible editorial rows in rotating ID windows and 256 most recently created organic rows enter the allocator; total <=512, output <=40. Active top-slot assignments are classified exclusively as editorial before pool limits and never relabelled as organic to bypass the ceiling. Temporarily editorial <=10, paid=0, owner 30%, gap two, organic weight=1 and editorial weight=priority+1; these are provisional defaults pending versioned admin settings, not paid inventory or promised campaign exposure. When there are enough independent organic candidates, the rest of the shelf is organic. If the catalogue contains only assigned books or insufficient eligible nonassigned books, the shelf can be shorter than 40 rather than violating source ceilings. A separate future decision can permit independently selected organic appearances of books with active campaigns without laundering attribution. The organic pool is still recent books, not the full long-tail or popularity model.

SSR follows allocator order, individual source/proof/label, unique Book, optional canonical covers. With no active top campaign, render a real organic-only shelf, without editorial CSS marker; historical lower HomeFeatured still available if the top shelf has no editorial card. Suppress both optional places on the existing explicit stop flag; other slots remain unchanged. Live invalid sessions never become guest on error; shared outer home budget 400ms, selection up to 250ms and covers up to 75ms within 325ms. A timeout may omit the optional shelf. No new routes, schema, finance, personal tracking or S3 chapter reads. Old home_organic_fill REC method remains tested as compatibility API but is no longer used by this home route; removal requires separate callers audit.

Tests: real PG mixed 16 active/44 ordinary books across four owners, 40 unique, <=10 editorial/<=12 per owner, campaign revision, hold/Hide, invalid/revoked session, all assignments paused -> 40 organic; SSR preserves interleaved order and attribution; existing HTTP/browser tests now require an organic shelf after pausing upper campaigns and preserve lower fallback and explicit stop. Need exact-head CI and real load evidence.


## HOME-03C — catalogue-wide exploration, provisional pool budget (12.12.2026)

The 512 limit is a working candidate/allocator bound, NOT a catalogue size limit and not a measured optimum. Supersedes the fixed 256/256 split and newest-only organic pool from HOME-03B. Up to 256 active editorial candidates retain the existing circular window. Organic receives the remaining budget (256–512), including at most one quarter for newest eligible books. The rest is a circular ID-keyset walk across the publicly classified catalogue: start at a deterministic UTC five-minute bucket pivot over the positive public Book ID span, advance by 192 ID positions per bucket, query ascending IDs at/after the pivot, then wrap to IDs below it to fill remaining slots. Exclude recent IDs and all eligible active top assignments from both parts; same live discovery/session/age/Hide gate, unique Book IDs, no new user state. The minimum exploration capacity is 192, equal to the step, so every eligible ordinary Book can enter a candidate window over a sweep of a stable ID span (subject to live eligibility; recent candidates already enter separately). ID gaps and catalogue changes affect coverage time, this is not uniform sampling or a guaranteed impression. Bounds use existing public Book index predicates; SQL plans, actual rows visited and latency remain unmeasured. No ORDER BY random() on the whole catalogue. A later policy adds popularity/deficit signals and calibrated pool limits. Existing temporary source caps, owner rules and no-paid policy unchanged.

Regression: disposable PG fixture of 800 books, 400 newest by one owner and 400 older across three owners. Requires 40 unique ordinary cards, participation of older inventory and <=12 from newest owner. Exact-head tests required. No schema, deployment or new financial operations.

### HOME-02A synchronization with A4

The accepted A4 candidate-first CTE is shared by the strict and weighted
paths. Only the home promo strip changes terminal ordering and cap:
bounded rotating window of up to 512 authorized winners, then weighted
sampling to 40. Non-home SQL is byte-for-byte A4, with the original four
parameters; receipt/host/genre regression retained. The read-only
transaction commits before CPU-only allocation, not while holding a
connection for sampling. No cached rights, new visibility predicate,
session change, timeout or pool setting. HOME-02A remains a preparatory
allocator, not the target mixed 40-card policy or a demonstrated speedup.
Full CI on synchronized head required; old 40-top-priority HTTP fixture
cannot validate a weighted sampler because its membership contract differs.

### HOME-03A synchronization and acceptance repair

The mixed pool now deduplicates active editorial assignments before applying
the same live visibility gate by book ID. The organic pool, source ceilings
(10 editorial, zero paid in mixed preview), owner policy, rotating cursor
and exact ACL remain unchanged. Other strict placements retain A4 SQL
byte-for-byte; editorial-only owner metadata is hydrated only after the
bounded weighted pool. Both allocation paths commit before CPU-only work.

Prior CI 48869975426 showed 20/25 success. Three editorial PG assertions
reached fixture cleanup and failed on book_members foreign keys. Cleanup
now removes only the memberships of that test's own synthetic books before
book deletion. The prior S3 test detected origin images in the new strip
because it was rendered after the public homepage CDN pass. The strip
uses the existing trusted read-only CDN resolver in the remaining
homepage budget (up to 75ms), keeping origin fallback and all existing
CDN/CSP assertions. Also fix the nested-if lint. The independent browser
CSP failure remains unclassified; do not weaken that test. New exact-head
full CI required; no speedup or acceptance claim until measured.

## HOME-04A — qualified observation evidence and neutral-safe pacing (12.12.2026)

FLOW already owns anonymous observations and registered-worker health. Do not query that owner's tables from tor-ads or run one full admin report per candidate. A narrow `PgExposure::home_observation_snapshot` internal batch reads at most 256 trusted campaign/book scopes, exact `home` / `home_promo_strip`, one completed 24-hour UTC window after the 900s proof grace, and current canonical materializability. Counts and `PgExposureHealth::report_in` share one repeatable-read snapshot. Require all 24 hours acknowledged through the 902-second settlement tail, no known loss/error, >=20 rendered and >=80% registered proof acknowledgement. Missing counts, incomplete health, withheld/invalid scope, and invalid counts never qualify as measured zero. A qualified zero means zero accepted callbacks, not zero human attention. Whole operation <=950ms deadline, not a per-home-request budget; do not invoke the full health read on every GET /. No new identity, storage, schema or financial authority.

`domain/home_pacing.rs` defines deterministic integer per-mille multiplier, historical 0.3..2.0 clamp on target/observed ratio, neutral 1.0 without a positive explicit target or qualified evidence. Match campaign/book and exact latest closed 24h window; checked_at must be recent <=300 seconds, not future, and after the 902-second tail. No invented 1000/day target; no assumption that campaign duration starts before this whole window. Weight zero remains disabled, positive weight never silently becomes zero, extreme counts and weights cannot overflow. The FLOW aggregate has no revision dimension; caller must verify that the target applies to the whole window and account for changes. The new port and pure computation are NOT wired into public serving or enabled by default. Need target policy, revision/schedule alignment, bounded cache/refresh, stale and error fallback, and load calibration before live application. Client-reported observations are not billable impressions and cannot authorize settlement or guarantee SLA. Organic deficit and popularity sources remain separate.

Tests: exact closed-window/slot/campaign/book scoping, incomplete health and missing/small sample, bounded batch, stale and mismatched evidence, neutral unknown, measured zero, integer extremes. Real disposable PG health fixture plus unit tests. Do not count as passed before exact-head CI. No production changes.


## HOME-04B — optional targets and aggregate-only serving integration (12.12.2026)

NEwBOO parity reference: [pacing.py](https://github.com/HeisLuka/newboo/blob/17125ef758a791e9630505c14d24f7fe65aed228/backend/app/advertising/algorithms/pacing.py), [feed API](https://github.com/HeisLuka/newboo/blob/17125ef758a791e9630505c14d24f7fe65aed228/backend/app/advertising/api/v1/feed.py), [cache](https://github.com/HeisLuka/newboo/blob/17125ef758a791e9630505c14d24f7fe65aed228/backend/app/advertising/services/feed_cache_service.py). Python assumed 1000 per UTC day, absent record=0, scaled target by day progress, computed clamp 0.3..2.0 and held a subject-keyed 5s feed cache. Preserve weight correction but avoid these assumptions and personal cache. Initial TOR policy deliberately uses a rolling closed 24h window rather than partial calendar day. A just-created or changed campaign can remain neutral for about one day plus close/refresh delay; this is a conservative departure, not full parity of intraday pacing. No fixed impressions promise.

Additive F+I migration `202999211462_editorial_observed_view_target.sql`: nullable positive bigint, only `home_promo_strip`. Existing rows stay NULL; the existing admin role, CSRF, revision, receipt and audit guards are unchanged. Target absent is skipped in normalized JSON, preserving legacy idempotency payload; target present participates in payload hash. Draft/paused campaign can set or clear target through existing native form; active update still denied. No target on other slots, no monetary fields. Administrative report displays target, not achieved impressions. Migration/wiring require integrator review before release.

Public serving reads the current campaign revision, target, schedule and updated_at in its existing authorized repeatable-read transaction. Use a cached weight only for the same campaign/book/revision/target if the current active schedule and unchanged revision cover the entire closed 24h window. Otherwise neutral. The ads-owned target port returns a rotating global active window <=256, then eligible targets; current viewer filtering still happens in the normal serving query. Targets are joined to owner-qualified FLOW evidence by campaign/book; no direct ads read of observation tables. Cache is one process-local aggregate snapshot (not per viewer), at most 256 target records, on-demand refresh at most once per 60s reservation, read-only outer 2s deadline, not awaited by GET /. A failed refresh clears snapshot; stale (>300s), future, mismatched and unavailable evidence leave base weight. A cold/missing cache or viewer-specific pool mismatch is neutral. Rotating target scope, 60s interval, closed-window choice and size are provisional engineering decisions; load/coverage and position distribution require measurement. No new worker persistence, personal state, billing, paid serving or ACL changes. Existing source/owner caps remain in force; no target or weight guarantees actual visibility. Phase may require better intraday pacing after evidence and policy calibration.

Unit: canonical optional input, legacy normalized hash shape, non-home rejection, exact target/revision matching and stale fallback, single refresh reservation. PG: target persisted, same command replay, different payload conflict, active update denied, pause/update/clear, newly activated target excluded until full window. Native HTTP and Chromium use target field and check report/storage. Existing HOME-04A unit/PG evidence tests still apply. Need exact-head CI, actual migration replay, cache/PG performance and complete runtime pacing proof; no deployment.

### HOME-04 synchronization with A4 and HOME-03A

The current campaign winner, target, revision and complete-window predicate
travel through the accepted candidate-first selection. Keep the 256/512
pool bounds, live ACL, source and owner caps, organic cursor and early
transaction release from the synchronized parent. Preserve the A4 receipt
and host regression, fixture cleanup and late-cover projection. No changes
to existing strict placement SQL, observation qualification, optional
target semantics or migration bytes. Apply the 13 rustfmt hunks observed
in previous preflight/REC acceptance to the synchronized source, without
suppressing checks. The aggregate-only cache remains shared per process,
never per reader; its refresh cost and coverage still require HTTP
measurement. Integration and REC acceptance on the exact new head are
required; do not merge before parent acceptance.

### HOME-03A fixture retirement and main retarget

HOME-02A #1759 exact dd25e131 passed 25/25, repository rules and
PERF-STATIC, squash merged at 798a850c. All six accepted path blobs
match that merge. Retarget this child to main and require fresh full CI.
The 6674e740 CI passed 23/25, including S3/CDN and browser acceptance;
the three editorial PG tests again failed only in cleanup, now because
revenue_share_assignments references book_members. Replace hard
deletion of owned synthetic books with admin_hold and assert zero
materializable fixture books. Keep financial and membership history
intact, revoke and verify fixture extra-owner/viewer sessions, and
retain those isolated identities until disposable database reset.
Unowned synthetic books retain their original deletion path. No
production migration, permission bypass, disabled constraint or
weakened allocation assertion. Test-only cleanup correction.

### HOME-04 CI repair

Exact 380f8abe passed formatting; the REC acceptance and reading
analytics failures were the same owned fixture cleanup FK, repaired
in HOME-03A above. Collapse the nested refresh completion condition
as required by Clippy; preserve reservation identity, stale/failed
snapshot clearing and the existing lock lifetime. No runtime policy
or migration changes. Repeat exact-head CI after parent synchronization.

### HOME-05A stack synchronization

The main branch already contains the accepted HOME-02A through HOME-04B
foundation. Preserve its A4 strict/weighted serving SQL and candidate-first
campaign visibility, fixture retirement/session assertions, and early
transaction release. HOME-05A adds explicit-interest scoring and reserved
candidate retrieval on top of that foundation. The mixed home query now
selects campaign winners before the candidate-ID visibility lookup while
retaining its relevance projection and complete pacing-window predicate.
The CDN projection retains the HOME-05A 350ms/50ms budget and explicit opt-in.
The ENOT test isolation fix is inherited from main. Do not infer either
functional acceptance or a speedup until exact-head CI and load evidence.

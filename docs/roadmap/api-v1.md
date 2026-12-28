# TOR — HTTP API v1: выбранные маршруты, поля, статусы и контракты

> **Planned AUTH-READ v1 (#1349):** [book-level guest excerpt contract](../contracts/auth-read-guest-preview-v1.md). Default-open existing reader API remains unchanged; restricted guest reader beyond the configured open chapter prefix returns a bounded excerpt instead of any full source or grant, with authenticated full FREE reading at the same chapter URL. New owner settings endpoint is proposed, not mounted.

**Назначение:** исполнителям A–H не придумывать имена маршрутов, сериализацию, ограничения и семантику ошибок. Этот документ — **контракт для новой реализации TOR**, а не утверждение, что маршруты уже доступны. Сохраняемые из `bokarust` HTML URL указаны в [decisions-v1](decisions-v1.md); они вызывают те же службы, что JSON API. Поле `id` в новых JSON API — положительная десятичная строка, время — UTC RFC3339; деньги — целое число копеек.

## Общие договорённости

- Каждый JSON endpoint возвращает `Content-Type: application/json`; ошибки в конверте `{"error":{"code":"...","message":"...","request_id":"..."}}`.
- Внешний пользователь получает только документированный публичный response DTO, а не SQL row. **Единственный ключ повтора JSON API** — заголовок `Idempotency-Key` (строго 43 символа base64url без padding из 32 случайных байтов) у всех отмеченных ниже создающих/изменяющих операций; **в JSON body ключ не дублируется и не принимается** (лишнее поле = 422 `UNKNOWN_FIELD`). Тот же actor+key+canonical payload → исходный ответ и тот же ID; тот же ключ+другой payload → 409 `IDEMPOTENCY_CONFLICT`. Для HTML форм донорский `command_key` остаётся скрытым полем и преобразуется в **тот же use-case**, отдельного HTTP-заголовка от обычной формы не требуют.
- Поля строк, length, диапазоны проверять **до** бизнес-команды и повторно ограничениями БД. Статусы: 400 malformed JSON/cursor, 401 нет сессии, 403 роль отказана для известного объекта, 404 скрытый/неразрешённый объект, 409 конфликт версии/повтора, 413 слишком большое тело, 422 семантически неверные поля, 429 ограничение частоты, 503 инфраструктурный отказ. Никакая 404-страница/JSON не содержит скрытой цитаты или metadata.
- HTML и JSON команды разделяют один `service`. У cookie mutating POST/PATCH/DELETE всегда Origin и CSRF. У JSON API не делать обход «поскольку API». `request_id` генерируется на границе `web`, redacted logs.

**Правило валидатора:** для JSON POST/PATCH, помеченного идемпотентным, `Idempotency-Key` отсутствует → 422 `IDEMPOTENCY_KEY_REQUIRED`; неправильная длина/алфавит → 422 `INVALID_IDEMPOTENCY_KEY`; повтор того же actor+key с другим телом → 409. Внутреннее имя `command_key` в PG совместимо с донорскими таблицами и заполняется значением из заголовка, не из JSON тела. Для фонового job применяется тот же ключ в объекте команды. Нельзя возвращать результат по ключу одного Actor другому. JSON не должен незаметно игнорировать неизвестные поля.

## A — аккаунты (владелец tor-accounts)

| Метод+путь | Тело/выход | Право; успех | Отказ и тест |
| --- | --- | --- | --- |
| POST `/register`, POST `/login`, POST `/logout` | Уже существующие `application/x-www-form-urlencoded`: `email,password,csrf_token`; при регистрации обязателен `confirm_password` (точное совпадение), пароль 8–128 символов; legacy display_name при регистрации необязателен, при отсутствии сервер создаёт нейтральное имя независимо от email; login без display; logout только csrf | Гость/владелец; серверная cookie, redirect/HTML. **Сохранить из bokarust** | duplicate email 409/форменный отказ; неверный Origin и cookie; лимит 4096 байт |
| GET `/me` | HTML личный кабинет | Текущая сессия, no-store | Гость не видит данные |
| GET `/api/v1/me` | `{id,display_name,handle,adult_enabled,delivery_settings}` | Только текущий Actor, 200 | 401 без cookie, никакого password_hash |
| GET `/users/by-handle/{handle}` | HTML публичного профиля по закреплённому handle | 200 для активного аккаунта, регистр латиницы не важен; no-store, noindex | 404 для неизвестного, некорректного или неактивного аккаунта; без email и приватных настроек |
| PATCH `/api/v1/me` | `{display_name?,handle?,adult_enabled?,delivery_settings?,expected_revision}` | Владелец, 200 + новая revision; первая успешная установка уникального handle бесплатна; существующие handle сохранены и считаются закреплёнными | 409 stale revision, HANDLE_UNAVAILABLE или HANDLE_LOCKED при попытке изменить/удалить закреплённый handle; 422 PRIVATE_EMAIL при использовании собственной почты в публичном имени; невозможно выставить чужой UserId |
| POST `/api/v1/me/password` | `{current_password,new_password,csrf_token}` | Владелец; revoke previous sessions | 401/403, 422 weak password, старый token недействителен |
| GET/POST `/auth/yandex/*` | `state,nonce,code` по OAuth; вход disabled до config | callback связывает только verified provider subject | неверный state/callback даёт отказ, matching email не proof |
| GET `/api/v1/admin/auth-events` | bounded chronological page | Только admin | чужой 403, PII/tokens redacted |

Никакой client-provided `actor_id` не принимается как право пользователя. В основе — `users.email_normalized`, `sessions.token_hash` и `auth_attempts.key_hash` из донорских SQL.

> **D-001 supersedes the old every-edit-retained rule (21.11.2026):** repeated edits of an unpinned current chapter count as one *retained logical edition*, not permanently accumulating V2/V3/etc. Purchases, saved free editions and historical Layer grants pin exact bytes. Existing `version_id`, idempotency results, verified S3 receipts, and in-flight grants must remain referentially consistent; this table records the **target contract**, not an implemented change. See [#1178](https://github.com/calex794/tor/issues/1178) and [Notion decision](https://app.notion.com/p/41d32a84beec812d9e4ac80f08e6809). S3 versioning and physical GC remain disabled.

## B — книги, главы, команды (tor-books, tor-teams)

| Метод+путь | Request / response | Права/commit | Негативный случай |
| --- | --- | --- | --- |
| POST `/api/v1/books` | `{source_identity,target_language,title,visibility:"draft"}` → `{id,revision:1}` | Actor с правом авторства; одна каноническая книга | same identity/language 409; чужой не редактирует |
| PATCH `/api/v1/books/{book_id}` | `{title?,description?,genre_ids?,visibility?,expected_revision}` → `{id,revision}` | Владелец/автор с разрешением | stale rev 409; blocked/draft не раскрывать гостю |
| POST `/api/v1/books/{book_id}/chapters` | `{chapter_no,title,body_markdown,access_level:"free|paid",price_minor,expected_book_revision}` → `{chapter_id,version_id,edit_revision}` | Пользователь с правом редактирования, не использовать JSON-суммы в float | body>50000 chars/price mismatch 422; повтор same key даёт тот же ID |
| PATCH `/api/v1/chapters/{id}` | `{title,body_markdown,expected_revision}` → `{version_id,edit_revision}` | Verified immutable physical materialization; old unpinned head retires *logically* under D-001, pinned editions stay available | 409 stale editor; never mutate a pinned body/SHA/AAD or expose unfinished S3 upload |
| POST `/api/v1/chapters/{id}/publish` | `{expected_revision,version_id}` → `{published_version_id,published_at}` | Владелец + атомарный outbox event | 2 одновременных publish ≠ 2 release events |
| POST `/api/v1/chapters/{id}/schedule` | `{version_id,publish_at_utc,expected_revision}` → `{schedule_id,status:"scheduled"}` | Владелец, worker через G | отменённое расписание, отозванная роль, просроченный lease — не публиковать |
| DELETE `/api/v1/chapters/{id}/schedule` | `{expected_revision}` → `204` | Только actor с правом управления | stale scheduler не выпускает |
| GET/POST `/api/v1/teams`, POST `/api/v1/teams/{id}/invites` | `{name}`, `{invitee_id,role}` → id/статус | TeamOwner, инвайт подтверждает приглашённый | чужой не принимает, двойной invite безопасен |
| POST `/api/v1/books/{id}/transfer` | `{new_owner_id,expected_revision}` → новый owner | Транзакция membership+owner | 2 параллельных transfer не дают двойное владение |
| GET `/api/v1/teams/{id}/analytics.csv` | потоковый CSV | Только разрешённый член команды | чужой 403, большой экспорт bounded |

**Сохраняемые HTML:** `/books/new`, `/me/books`, `/books/{book_id}/chapters` и формы редактирования, существующие в bokarust. Не внедрять JSON-путь как второй автономный writer: и формы, и JSON вызывают одну доменную операцию.

## C — чтение, прогресс и личная библиотека (tor-reading)

| Метод+путь | Request/response | Право/инвариант | Тест |
| --- | --- | --- | --- |
| GET `/books/{id}`, `/reader/{chapter_id}` | SSR published card и только бесплатная текущая версия | 200 только public; no-store для текста | draft и admin hold 404, в ответе нет markdown |
| GET `/api/v1/books/{id}/toc?limit=100&after=token` | `{items:[{chapter_id,chapter_no,title,access_level}],next_cursor}` | только разрешённая публичная мета, без body | 501 глава: все доступны постранично, gap/duplicate нет |
| GET `/api/v1/chapters/{id}/read?purchase_id=...` | `{chapter_id,version_id,access,content_access:{mode:"public_s3|grant_required",url?,grant_endpoint?}}` **без `body_markdown`** | free/published → public S3 URL; purchased/member → только метаданные и grant endpoint после D-проверки exact pinned version | 403/404 без тела, cached forbidden, никакого paid plaintext |
| PUT `/api/v1/me/progress/free` | `{chapter_id,version_id,block_id,char_offset,expected_revision}` → `{revision,updated_at}` | actor читает разрешённую версию; не rollback newer progress | concurrent stale 409; отсутствие покупки не даёт платный доступ |
| PUT `/api/v1/me/progress/purchased` | `{purchase_id,chapter_id,version_id,block_id,char_offset,expected_revision}` → `{revision,updated_at}` | FK на `chapter_purchase_facts`, отзыв проверяется каждый раз | куплена V1, опубликована V2, возвращаем место V1/P |
| GET `/api/v1/me/library` | `{items:[...],next_cursor}` | только свой actor; purchased и bookmarks различать | нельзя увидеть чужую библиотеку |
| POST/DELETE `/api/v1/me/library/{book_id}` | 204/состояние | только личная закладка, не entitlement | добавление бесплатно не открывает paid |

**P0: прямая выдача платных глав через S3** — [канонический контракт v1](../contracts/paid-delivery-v1.md). `POST /api/v1/reader/chapters/{chapter_id}/delivery-grants` (аутентификация A, Origin/CSRF, D entitlement) → signed private S3 GET на 90 сек + AES-256-GCM scoped DEK, nonce/AAD/gzip; JSON `Cache-Control: private, no-store`, без платного текста и master KEK. `POST /api/v1/reader/chapters/{chapter_id}/assets/{object_id}/delivery-grants` — тот же контроль для приватных изображений. 401/403/404/409/429/503 без URL/DEK. Бесплатные версии — только опубликованный public S3/CDN. Браузер напрямую скачивает ciphertext S3→WebCrypto, API не проксирует тело главы. Гарантий абсолютного DRM нет: подписанная ссылка переносима до истечения TTL.

Сохраняемые HTML: `/read/{chapter_id}`, `/read/{chapter_id}/place`, `/read/{chapter_id}/place/auto`, `/me/library`, `/me/purchases`. Для 500+ глав устранить source `LIMIT 200` из полного TOC, заменить ограниченным keyset API. Точность `char_offset` — UTF-16 (emoji test).

## D — покупка и деньги (tor-commerce)

| Метод+путь | Тело и ответ | Транзакция/право | Отрицательный тест |
| --- | --- | --- | --- |
| GET `/chapters/{chapter_id}/buy` | HTML с версией и ценой | текущая опубликованная версия/сессия | скрытая/отозванная глава недоступна |
| POST `/chapters/{chapter_id}/buy` | HTML form: `csrf_token,command_key,expected_version_id,expected_price_minor` | наследуемая атомарная purchase+ledger+entitlement | double submit 1 debit, limit 2048 байт |
| GET `/api/v1/chapters/{id}/offer` | `{chapter_id,version_id,price_minor,currency:"RUB",can_purchase}` | опубликованная версия, нет paid body | mismatch version/price 409 |
| POST `/api/v1/purchases` | `{chapter_id,expected_version_id,expected_price_minor}` → `{purchase_id,version_id,balance_minor}` | **один commit** wallet debit+ledger+fact+pointer/outbox | insufficient funds 409 без побочных записей |
| POST `/api/v1/purchases/batch` | `{items:[{chapter_id,version_id,price_minor}]}` | все линии одним PG commit, уникальные главы | одна ошибка откатывает всю покупку |
| GET `/support`; POST `/support/messages` | обращение покупателя в поддержку | нет пользовательской вкладки `/me/refunds` и самостоятельного `refund-request` | чужой диалог недоступен |
| GET `/admin/finance/refunds`; POST `/admin/finance/refunds/prepare`; POST `/admin/finance/refunds/approve` | проверенная переписка, точный purchase ID, основание, CSRF и отдельное подтверждение паролем | только администратор, внутренний атомарный reversal и отзыв прав; финансовые POST выключены по умолчанию | повтор без второго зачисления, чужой ID/недействующий step-up — отказ |
| POST `/api/v1/admin/refunds/{id}/decide` | `{decision:"approve|reject",expected_revision}` | только финансовая admin роль, reversal ledger если approved | 2 concurrent admin не возвращают дважды |
| GET `/api/v1/me/wallet` | `{currency:"RUB",balance_minor,recent_entries}` | только владелец, no-store | не отдавать чужие записи |
| POST `/api/v1/me/payout-requests` | `{amount_minor,expected_revision}` | verified available earnings, не вывод через неподтверждённого внешнего провайдера | race и duplicate не увеличивают сумму |
| POST `/api/v1/wallet/topups/boosty` | **disabled**, ошибка `503 PROVIDER_NOT_CONFIGURED` до подписанного callback | никаких `verified_funding` без проверки внешнего подтверждения | неверная подпись/повтор нельзя зачесть |

**Нельзя** создавать topup через скрытый admin-mode под видом настоящей оплаты. На тестовом окружении подготовка баланса — SQL fixture, а не публичный endpoint. Внешние refund/payout требуют реальный договор и могут быть помечены blocked.

## E — социальные функции (tor-discussions,tor-social,tor-clubs,tor-support)

| Метод+путь | Данные | Право/инвариант |
| --- | --- | --- |
| POST `/api/v1/chapters/{id}/comments` | `{version_id,anchor?,body,spoiler,client_key}` → comment_id | Проверить A и C-разрешение на target; comment принадлежит единственной версии |
| GET `/api/v1/chapters/{id}/comments?limit&after` | bounded tree/excerpt, раскрытие spoiler по explicit действию | Нельзя утечь hidden paid anchor в guest payload |
| POST `/api/v1/comments/{id}/replies` | `{body,client_key}` → reply id | Один canonical thread, Inbox указывает исходный comment |
| POST `/api/v1/comments/{id}/reactions` | `{kind}` | Дубли не удваивают счётчики |
| POST/DELETE `/api/v1/users/{id}/follow` | 204 | Follow не создаёт право на платную главу |
| POST `/api/v1/users/{id}/block` | 204 | Новые DM/уведомления/личные данные закрываются сразу |
| GET/POST `/api/v1/me/collections` | private/public, book_ids, expected_revision | Только владелец правит, чужая приватная подборка 404 |
| GET/POST `/api/v1/me/messages` | peer_id, text, cursor | Только два участника, hidden previews отфильтрованы |
| GET/POST `/api/v1/clubs` | name, membership/role/status | Раздельные owner/member/moderator club и global admin |
| POST `/api/v1/reports`, GET/POST `/api/v1/admin/reports` | target_type/id, reason, decision | Только глобальный moderator/admin на решение |
| GET/POST `/api/v1/support/tickets` | guest claim token либо actor, message | Claim не позволяет захватить чужую переписку |
| GET `/api/v1/me/inbox` | bounded уведомления/упоминания с read markers | spoiler и текст платной главы не копируются в метаданные |

Формы H вызывают именно эти операции. E владеет подписками и видимостью пользовательских данных; доставку запускает G из устойчивого outbox.

## F — каталог, рекомендации, SEO, реклама (tor-search,tor-recommendations,tor-referrals)

Первый период собственных книг использует
[редакционное продвижение FLOW-08](../contracts/editorial-promotion-v1.md):
`GET/POST /admin/promotion/editorial`, только живой администратор, native form,
CSRF/Origin, command key и CAS revision. Ниже платные advertising API остаются
будущим контрактом и не включаются этим режимом.

| Метод+путь | Данные | Правило |
| --- | --- | --- |
| GET `/api/v1/books` | **сохранить массив из bokarust**, `limit=1..100` | id числовой только для старой совместимости, default20; поле body отсутствует |
| GET `/api/v1/search/books?q&genre&language&after&limit` | `{items:[{id,title,language,cover_url?,rating?}],next_cursor}` | keyset, limit1..100, недоступные книги отфильтрованы **до** limit |
| GET `/api/v1/books/{id}/recommendations` | `{items,next_cursor}` | нет приватных текстов/кешей, пустая выдача допустима |
| GET `/api/v1/reading-universe?scope=global|book|user&after` | bounded feed | только опубликованные и доступные метаданные |
| POST `/api/v1/me/rankings/choice` | `{left_book_id,right_book_id,winner_id?,defer?}` | defer/resume, повтор не удваивает рейтинг |
| GET `/sitemap.xml`, `/robots.txt` | canonical URLs | draft/deleted/hold не индексируются, staged generation и rollback |
| GET/POST `/api/v1/me/referrals` | invitation token, attribution | self-referral запрещён, деньги начисляет D |
| POST `/api/v1/ads/daily-campaigns` | `{book_id,placement_type,starts_at,ends_at,total_days,prepaid_days,offer_revision}` | legacy **только fully-prepaid**; frozen rate, real D wallet debit + ledger; idempotent |
| GET `/api/v1/me/ads/daily-campaigns` | собственные расписания, bounded page | чужому рекламодателю 403 |
| GET `/api/v1/ads/chapter/packages` | подтверждённые `price_minor,target_impressions,publisher_share_bps` | price micros не дробной копейки; [exact money](../contracts/finance-ad-exact-v1.md) |
| POST `/api/v1/ads/chapter/campaigns` | `{promoted_book_id,package_id,expected_package_revision}` | D reserve/escrow в одном PG commit, stable Idempotency-Key |
| POST `/api/v1/ads/chapter/impressions` | `{campaign_id,generation_id,assignment_id,viewability_token,observed_visible_fraction,observed_duration_ms}` | client недостоверен; F проверяет host/promoted права, assignment, 60%/1s, anti-fraud, hard budget/target |
| POST `/api/v1/ads/chapter/campaigns/{id}/cancel` | `{expected_revision}` | stop new reservations → D confirmed settlement → unused refund один раз |
| GET `/api/v1/me/chapter-ads/publisher-ledger` | только свои mature/immature ad доходы | D owner payout/hold, нет global scan |
| GET `/api/v1/me/analytics` | агрегаты | персональные данные и текст главы не логируются |

**Два рекламных продукта не объединять**: legacy размещение днями и Chapter Ads за подтверждённые показы. Денежные движения — только D. Тарифы/цель/бюджет фиксировать из immutable offer; [точная арифметика и отказные тесты](../contracts/finance-ad-exact-v1.md). Отсутствие внешней рекламной сети **не** препятствует собственной рекламе; но реальные billable flags выключены до достоверной проверки кошелька. Рекомендации F следуют [REC golden и RIL](../contracts/recommendations-golden-v1.md), личные сырые события не входят в выдачу.

## G — импорт, изображения, очередь (tor-imports,tor-ingest)

| Метод+путь | Тело/ответ | Важная проверка |
| --- | --- | --- |
| POST `/api/v1/import-jobs` | `{book_id,mode:"upload"}` → `{job_id,state:"queued"}` | загрузка **только файла**; F021/S024 crawler и URL-import заморожены, `source_url`/`mode=url` → 422 `URL_IMPORT_FROZEN` |
| POST `/api/v1/import-jobs/{id}/upload` | bounded multipart ≤32 МиБ | archive limits, MIME/magic, streaming, временное хранилище |
| GET `/api/v1/import-jobs/{id}` | `{job_id,state,completed,total,failures,checkpoint}` | владелец, после рестарта сохраняется статус |
| POST `/api/v1/import-jobs/{id}/cancel` | `{expected_revision}` | CAS; отменённый worker не продолжает писать |
| POST `/api/v1/uploads/prepare` | `{book_id,filename,kind,byte_length,sha256}` → upload_id+signed private S3 PUT | нет signed PUT без Actor, size/type/revision; staging only |
| POST `/api/v1/uploads/finalize` | `{upload_id,sha256}` → verified immutable object | HEAD/hash/magic/limits; B attach only after PG verify |
| POST `/api/v1/books/{id}/cover` | image ≤8 МиБ, пиксели ≤24MP | content-type не доверять, object hash, metadata stripping |
| GET `/api/v1/me/notifications` | bounded inbox | idempotent event delivery, preferences opt-out |
| GET `/api/v1/admin/jobs` | состояния queued/running/dead | admin-only; не создавать несуществующие в NEwBOO операции retry/cancel без нового контракта |

Порядок: job → parser → preview → **B API command** create/update chapter → B publish event в outbox → G delivery → F search / E notification. G не пишет в `chapter_versions` напрямую.

## H/I — HTML, интеграция и окружение

- H сохраняет серверный HTML с progressive enhancement, один server-rendered shell. В `web` нет SQL, security decision или бизнес-транзакции. Тест каждой формы на реальном Rust сервере+PG и двух ролях.
- I добавляет `GET /readyz`: 200 лишь после `SELECT 1` и миграции; `GET /healthz` остаётся `ok` процесса. Внутренний `/metrics` только на закрытом admin/loopback доступе, с redaction.
- I записывает один автоматизированный контрактный тест для каждого метода/пути: ответ на success, отсутствие права, schema/размер, idempotency где применимо. Исполнитель A–G реализует его в собственном `tests/<slice>_http.rs`, не переносит все в общий God-suite.
- SSR fallback `/login` и `/register` в S0 demo **не считают работающими**: до подключения PG эти страницы информируют об отключённых формах и не принимают пароль.

**Единый машиночитаемый JSON API:** [OpenAPI 3.1](../contracts/openapi-v1.json) + [правила исполнения/CSRF/cursors](../contracts/api-evolution-v1.md). JSON cookie-mutations требуют `Origin` и `X-CSRF-Token`; HTML формы сохраняют `csrf_token` field. `Idempotency-Key` только header и строго 43 символа; body его не дублирует. Все неизвестные JSON поля → 422. Этот OpenAPI охватывает 40 P0/P1 операций, вспомогательные E-роуты из таблиц ниже должны получать typed schema по мере реализации; документация не объявляет их код готовым.

## Обязательные контрольные запросы

```text
GET /healthz                                      -> 200 'ok' при живом процессе
GET /readyz                                       -> 503 без PG, 200 после миграций
GET /api/v1/books?limit=101                       -> 400 (историческое поведение bokarust)
GET /api/v1/books                                 -> JSON array (не envelope)
GET /reader/<hidden-or-unpublished-chapter>       -> 404 + 0 байт скрытого markdown
POST /chapters/<paid>/buy with same command_key    -> одна запись ledger
GET /api/v1/me/library without session            -> 401 + no-store
PUT /api/v1/me/progress/purchased for revoked buy  -> отказ + ни одной записи позиции
POST /api/v1/import-jobs to http://127.0.0.1       -> 422 + никакого соединения к localhost
```

В CI проверять контракт на текущем SHA. Если реализация расходится с принятым контрактом, **исправлять код**, а не задним числом делать тест слабее.

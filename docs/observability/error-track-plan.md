# ERROR-TRACK — единый план контроля битых страниц TOR

Статус: спецификация к реализации; ни один пункт не считается реализованным или принятым. Один пакет ERROR-TRACK-01…06, одна рабочая ветка реализации / один PR с последовательными коммитами, один финальный интеграционный прогон (обязательные проверки не сокращать). Основной владелец I, с H (интерфейс), A (права и антибот), F (SEO). Связи с существующими I-07/S062, I-13/S059, I-11/I-12/S061, A-09/S002, H-02/S001, F-08/S060; новых верхнеуровневых S/F/задач в реестре не заводим. Статусы существующих сценариев не меняются.

Исходный TOR: [main bdf28f2](https://github.com/calex794/tor/commit/bdf28f2f8608d20481abf76bbe65ac79b10224ef). Перед реализацией синхронизировать с актуальным main и проверить пересечение с открытыми PR, изменяющими edge, admin shell, SEO и CI.

## 1. Паритет и границы

NEwBOO [17125ef, middleware](https://github.com/HeisLuka/newboo/blob/17125ef758a791e9630505c14d24f7fe65aed228/backend/app/main.py#L2462-L2617) писал по завершении HTTP-запроса событие http_request с path, status, referer, route_known/family, IP, UA и correlation ID. [Unknown route](https://github.com/HeisLuka/newboo/blob/17125ef758a791e9630505c14d24f7fe65aed228/backend/app/main.py#L1652-L1761) отдельно писал path до 180 символов. Это журнал, а не доказательство существования отдельного постоянного тикет-реестра 404.

TOR уже имеет:
- [RIL middleware](../../crates/web/src/ril.rs): matched template, known/unknown, ответ, x-request-id и bounded metrics, без сырого URL.
- [ERROR-CORE](../../crates/web/src/http_error_pages.rs): оформление 404 без изменения HTTP/ACL.
- [scanner guard](../../crates/web/src/flow_runtime/scanner_guard.rs), [edge generator](../../tools/generate_edge_routes.py) и [edge proxy](../../ops/edge/nginx-proxy.conf): часть 404 генерируется до Axum.
- [SECURITY/EDGE](../security/security-intelligence.md), [report timer](../../ops/security/tor-security-report.timer): офлайн отчёты каждые 15 минут; намеренно без полных URL/Referer.
- [активность запросов](../../crates/web/src/auth/admin_traffic.rs), [общая админка](../../crates/web/src/pages/admin_shell.rs), [trace store](../observability/trace-store.md): существующие агрегаты, независимые от диагностики битых ссылок.

Новая цель: автоматический, ограниченный и доступный только администратору реестр безопасных адресов 404, включая ошибки edge и Axum, источники переходов и результат повторной проверки. Не собирать историю просмотров, не идентифицировать пользователей, не превращать реестр в блокировщик или средство обхода ACL. Не менять существующие EDGE/SECURITY схемы, RIL/Prometheus labels, правила доступа, HTTP статусы, кеширование, видимость книг и SEO. Публичный 404 может означать скрытый объект: нельзя объявлять его удалённым либо подтверждать его существование.

Путь данных: Nginx (единственная точка учёта публичного HTTP) → отдельный условный журнал → существующий Rust/операционный контур отчётов → ограниченный обезличенный снимок → SSR админка. Новых постоянных микросервисов, БД или SQL INSERT на каждый запрос нет. Прямые обращения к Axum вне публичного edge и внешние S3/CDN-запросы не входят в покрытие; показывать это явно.

## 2. ERROR-TRACK-01 — сбор (P0)

Изменять источник генерации edge-конфигурации, не редактировать generated nginx-http.conf вручную. Включать отдельный журнал только на каноническом публичном HTTPS vhost, после проверки фактической схемы ingress/fallback. Не писать его на HTTP redirect, внутренних vhost или втором прокси. Условие: итоговый status=404; GET/HEAD и нужные API-методы классифицировать раздельно, POST и другие write-запросы — только обезличенный счётчик без конкретного URL. Не логировать запрос дважды (ни в Axum, ни во втором edge). Nginx 404 без upstream и подтверждённый upstream 404 различаются; повторные upstream attempts/неоднозначный статус — unknown, не гадать.

Отдельный versioned JSONL формат tor.error_track.v1 (escape=json):
- UTC timestamp, фиксированный HTTP method category, status=404, origin=edge/upstream/unknown, route_family, bounded edge class, surface=page/asset/api/other.
- safe_path: нормализованный путь из строго ограниченного положительного allowlist, либо null. Никаких query, fragment, полного URL, IP, UA, cookie, session, user ID, request body, Authorization, S3 grant/token. Не писать сырой путь даже временно в отдельный журнал.
- source=internal/external/none/invalid; safe_source_path только для проверенного точного https://pandaolate.ru origin и такой же политики безопасного пути, без query/fragment; внешний URL/host не сохранять. Referer — неподтверждённое заявление клиента, не доказательство внутренней ссылки. Не считать пустой Referer прямым переходом или человеком.
- Допустимые path-примеры: публичные числовые /books/{id}, /reader/{id}; строго проверенные публичные slug-пути (только после проверки, что поле не является email/секретным идентификатором); безопасные имена статических файлов и заранее заданные legacy paths. Не сохранять произвольный неизвестный path, произвольные токеноподобные сегменты, percent-encoded/неоднозначные символы, traversal, приватные /me, /mail, /personal-books, /odmen, /ops, reset/confirm/invite/grant paths. Не ослаблять правила ради полноты; неизвестное/небезопасное — только агрегат. Проверить route inventory и конкретные публичные семейства. Путь ≤ 180 байт, источник ≤ 180 байт; превышение → null, не обрезка секретного сырого значения.
- Исключить существующие scanner/trap signatures, WordPress, .env, .git, health/readiness/monitoring и намеренно скрытые служебные endpoints из реестра (сохранить только фиксированные totals по причинам). Не исключать все неизвестные маршруты или всех поисковых роботов. UA/Referer не доверять как доказательству класса.
- Для намеренного ACL-masked 404 там, где это возможно без новой бизнес-проверки, использовать фиксированный внутренний признак от существующего access decision, убрать его на внешней границе (proxy_hide_header) и не сохранять путь. Нельзя раскрывать признак клиенту, менять тело/статус или делать lookup скрытого объекта для диагностики. Если нет надёжного признака: не отличать отсутствующий/скрытый ресурс, помечать как unconfirmed, не считать автоматически дефектом. Никаких дополнительных данных о ресурсе.
- Реквесты автоматической проверки исключать по доверенному локальному ingress/выделенному изолированному пути, не по присланному UA/заголовку. Не добавлять публичного обхода guard/rate limit.

Настройки по умолчанию: сбор выключен до отдельной приёмки VPS; файл отдельный от security/edge, 0640, выделенный доступ отчётному пользователю. Операционная защита: logrotate с size+time, ограничение числа ротаций, сжатие, сигнал reopen, проверка диска. Предложенные бюджеты: сырой журнал до 7 суток, 64 МиБ суммарно; hard cap должен обеспечиваться реально проверенным quota/выделенным ограниченным пространством либо эквивалентной изоляцией — одна logrotate не гарантирует жёсткий предел. Если нет безопасного hard cap, rollout сборщика блокируется. При достижении лимита потеря диагностических событий допустима и сигнализируется, сайт продолжает отвечать. Никаких log payload с секретами в error output.

## 3. ERROR-TRACK-02 — агрегатор и хранение (P0)

Добавить отдельный модуль/подкоманду в существующую операционную Rust-поставку tor-security; это самостоятельный диагностический поток, не изменение алгоритмов антибота. Разделить parsing, path policy, aggregation, storage и report view. Ownership I; слой web получает ограниченный контракт через существующие типизированные границы. Не давать tor-web доступ к исходным Nginx журналам, существующим секретным security reports или adm group.

Переиспользовать 15-минутный systemd timer и механизмы atomic write/locks в ops/security, но ошибка новой диагностики не должна останавливать публикацию старых отчётов. Сетевой доступ существующего report service оставить выключенным. Хранить отдельное состояние и безопасный экспорт с минимальными ACL: writer-only private state; sanitized snapshot в отдельном каталоге с выделенной read-only группой tor-web, без открытия других файлов. Проверить реальные service users/permissions, symlink rejection, fixed paths, schema version и bounded read.

Состояние: rolling 30 UTC days, дневные агрегаты по safe_path + surface + origin, bounded source breakdown; first_seen/last_seen, hit count, internal/external/none, top sources. Реестр не считает уникальных людей. Raw log retention 7 суток; историческая сводка 30 суток. Обновлять по durable cursor (device/inode + offset), с атомарным commit состояния и позиции, корректной обработкой rename/reopen, gzip/rotated logs, неполной строки, restart/replay; потерю/усечение помечать, не обещать полное покрытие. Одно и то же событие не считать дважды при нормальном рестарте. Не сканировать 30 суток сырого трафика каждые 15 минут.

Предлагаемые проверяемые стартовые limits: ≤ 5 000 активных безопасных paths, ≤ 5 источников на путь, ≤ 30 дневных buckets, ≤ 4 КиБ input line, ≤ 8 МиБ сериализованное state, ≤ 2 МиБ опубликованный snapshot, ≤ 32 МиБ общий state/export с временными файлами; bounded streaming processing, memory ≤ 64 МиБ дополнительно к штатному сервису. Overflow → fixed other bucket и признак partial/overflow, не бесконечная карта. Приоритет проверенных внутренних ссылок, затем частота и last_seen; не выдавать top-N за полную выборку. Предельные значения — проектные defaults, в стендовых тестах можно скорректировать только с явным обоснованием.

Отчёты: 24h / 7d / 30d (границы UTC и точность дневных buckets указать; если 24h рассчитан по календарному дню, честно подписать календарный день, либо реализовать точный rolling window). Total HTTP 404, eligible, omitted_by_policy, scanner/trap, expected ACL (только подтверждённые), invalid/dropped, unique tracked safe paths, breakdown by origin/surface/source. Суммы должны согласовываться; не складывать с SECURITY/EDGE totals. Coverage start/end, last_update, schema, overflow, freshness (не свежее 30 минут — stale), no_data / disabled / unavailable различать, не подменять нулями. При повреждении или ошибке оставить последний валидный snapshot, показать устаревание. Recheck status хранить отдельно от числа фактических 404.

## 4. ERROR-TRACK-03 — SSR админка (P0)

В существующем /odmen/security/traffic добавить ссылку/вкладку «Ошибки страниц», отдельный GET /odmen/security/traffic/errors (название — предложенный контракт). Сохранить общую admin shell «Инфраструктура и безопасность». Зарегистрировать endpoint через штатные route inventory/RIL policy/edge generator, не открывать доступ к raw snapshot. Проверять действующую сессию и administrator перед чтением данных; аноним 401/штатный login flow, обычный пользователь/автор 403, отозванный админ отказ. Никакого изменения ACL. Cache-Control private, no-store; штатные CSP/referrer/XSS меры.

Показывать окно, время обновления, наличие/качество данных, totals, фильтры по периоду/типу/источнику/статусу, пагинацию 50 (max 100), сортировку по hits/last_seen, безопасный path, источники, origin, first/last seen, состояние диагностики. Ссылка только на разрешённый локальный публичный GET; произвольные URI отображать не как href. HTML escape и строгий typed parser; не показывать реальные секреты даже в ошибке. По умолчанию список кандидатов с внутренним Referer приоритетен; подтверждённый внутренний дефект — только после независимой проверки actual link. Не назначать виновника по Referer.

Состояния: observed/unconfirmed, confirmed_broken (проверена внутренняя ссылка/публичный route), available_now (без обещания, что ссылка исправлена), resolved (исправление подтверждено и дальнейших 404 нет; новое событие переоткрывает), expected/excluded (только надёжная классификация). Без JavaScript весь просмотр/фильтрация работают. В P0 без автоматического изменения данных/URL, без redirect manager, без ручного назначения статуса «исправлено» на основе одного 200. Не утверждать готовность UI без настоящих PG/role/browser тестов.

## 5. ERROR-TRACK-04 — повторная проверка (P1)

Периодически проверять только явно разрешённые read-only публичные URL с наблюдаемыми 404, например /books/{id} и /reader/{id}. Не проверять приватные, auth, redirect/tracking, API write, purchase, grant, S3 URLs. Запрос без cookie/credentials, только к заранее заданному локальному каноническому HTTPS ingress (проверка host/TLS), без произвольного DNS/URL, внешних redirects, SSRF, заголовков пользователя и доступа в приватную сеть. Не использовать HEAD как доказательство GET; ограниченный GET, не сохранять тело, не читать полный платный/приватный текст. При redirect — фиксировать redirect и проверять лишь разрешённую same-origin цель с малым лимитом переходов; иначе inconclusive. Не обходить edge: если проверить внешний edge на стенде невозможно, отметить scope=app_only. Исключить влияние проверок на продуктовые просмотры/рекомендации и счётчики диагностируемых ошибок без ослабления публичных ограничений.

Стартовый бюджет: до 50 URL за час, concurrency 2, timeout 3 с, backoff, лимит body/redirect; recheck только когда сайт healthy. Не включать сеть в существующий PrivateNetwork report service; при необходимости отдельный ограниченный systemd oneshot/timer из того же релизного пакета, без нового постоянно работающего сервиса. В P1 сначала проверка стенда, потом явно разрешённая активация. Результат: 404 remains, valid 2xx/appropriate MIME available_now, 3xx redirect, 401/403/429/5xx/network timeout inconclusive. Два успешных наблюдения с интервалом ≥ 1 ч и отсутствие новых 404 ≥ 24 ч могут снять приоритет доступности, но подтверждение исправления внутренней ссылки требует CI/проверки источника. Новый 404 после результата переоткрывает запись.

## 6. ERROR-TRACK-05 — предотвращение внутренних битых ссылок (P1)

В существующем Integration CI добавить проверку ссылок внутри уже существующих браузерных маршрутов и synthetic PG fixtures: главная → каталог → книга → оглавление → глава, команда/профиль, библиотека/ЛК для соответствующей роли, админская навигация, SSR без JS, CSS/JS/assets. Использовать фактический DOM href/src, только локальные проверяемые read-only назначения; дедупликация, bounded link budget, не обходить права и не делать POST. Исключить ссылки logout, purchase/side effects, внешние URL и намеренные негативные fixtures; явные исключения с причинами. Проверять ожидаемый финальный статус и MIME, отсутствие redirect на login для публичного маршрута, не считать мягкий 404 успехом. Fail по подтверждённой внутренней сломанной ссылке, отчёт source page + target + status + SHA; не сохранять реальные пользовательские данные. Не создавать отдельный workflow/job без необходимости; подключить к действующим browser/edge gates, affected selector с fail-safe для неизвестных изменений.

## 7. ERROR-TRACK-06 — SEO/sitemap (P1)

Использовать существующую инфраструктуру SEO S060 и тесты scheduled_release_http_pg/seo_chapter_sitemap.rs. Проверять canonical URLs из фактически выданного активного sitemap/sitemap index (и дочерних файлов): guest GET, 200 соответствующего публичного представления, canonical/robots, нет скрытых и отложенных глав, redirect/drift, нет 404. Стенд с детерминированными PG fixture: доступная книга, отсутствующая, скрытая, отложенная, guest-prefix. Не обходить внешние ресурсы, не отправлять поисковым системам, не менять поколение SEO автоматически. В CI — полная проверка ограниченных тестовых карт; в эксплуатации при включении — ограниченные batches с cursor/coverage и rate limit, не сканировать весь каталог одномоментно. Ошибка инфраструктуры/503 не превращается в «битую ссылку». Отдельно показывать обнаруженную ссылку sitemap и источник, не прибавлять синтетический recheck к реальному числу запросов.

## 8. Матрица доказательств и CI

| Проверка | Ожидаемый результат |
| --- | --- |
| Real Nginx → Axum 404 и edge-only 404 | Одна запись на запрос; корректный origin; обычный 200/302/500 не попадает в журнал |
| WordPress, trap, монитор, private paths, encoded/query secrets, внешние referer | Исключение/обезличенный bucket, ни одного секретного значения в raw/snapshot/UI/metrics |
| Скрытая книга/глава vs отсутствующая | Не различается во внешнем ответе; явный ACL marker не экспортируется; неопределённое не объявляется дефектом |
| 100 000 случайных path/Referer, overlong/invalid JSON, log injection, giant line | Память/размер/кардинальность в пределах, overflow и drop видимы, запросы сайта не блокируются |
| Rename, gzip, duplicate rotation, partial line, restart/crash, 30d TTL, full disk, stale/missing snapshot | Нет двойного учёта при штатном replay; границы покрытия честные; state восстанавливается; old valid snapshot остаётся |
| PostgreSQL admin auth + SSR browser | Админ видит только очищенную сводку; гость/читатель/автор/отозванный админ не видят; фильтры/пагинация работают без JS |
| Recheck synthetic 404→200→404, 403/503/timeout, external redirect | Correct status, reopen, inconclusive, никакого SSRF/нового побочного эффекта |
| DOM/sitemap intentional broken fixture | CI ловит дефект, отчёт указывает source+target; исправленная fixture проходит |
| Existing RIL/SECURITY/EDGE, ACL, SEO, error page, availability | Контракты и существующие negative tests не ослаблены; сравнение до/после; отсутствие необоснованных аллокаций/latency на 200 |
| Deploy rehearsal | nginx -t, real edge smoke, systemd-analyze verify, permissions, caps, retention, disabled mode и rollback; без production deploy в PR |

Предлагаемые команды после появления кода: cargo fmt --all -- --check; cargo test -p tor-security --locked; cargo test -p tor-web --all-targets (включая соответствующие PG suites); cargo clippy --workspace --all-targets -- -D warnings; python3 -m unittest discover -s tests/architecture -v; python3 tools/check_roadmap.py; python3 tools/check_contracts.py; существующие edge VM/browser и SEO regression в .github/workflows/tor-integration.yml. Уточнить реальные target names/flags на актуальном main и добавить целевые тесты, не заявлять их запуск в планировочном PR.

## 9. Последовательность одного исполнительского PR

- [ ] 01: генератор Nginx + безопасная policy/conditional logging + real edge negative test.
- [ ] 02: parser/aggregator/state/export + bounds/restart/rotation tests, существующие report timer/release.
- [ ] 03: SSR admin page + typed contract + route policy + PostgreSQL role/browser tests.
- [ ] 04: ограниченный recheck + состояния, повторная ошибка/SSRF/ACL tests.
- [ ] 05: внутренние ссылки в существующих CI browser checks.
- [ ] 06: sitemap coverage + SEO fixtures.
- [ ] Финальная интеграция: синхронизировать main, проверить весь пакет на точном SHA, приложить ссылки на обязательный CI и артефакты, доказательства ограничений, покрытие и остаточные риски. Не сливать частично работающий пакет как выполненный.
- [ ] Отдельный этап по явному запросу: стендовый smoke/операционная приёмка VPS; фактический SHA, права, жёсткий дисковый бюджет, таймеры, источник журнала, отключение/rollback. Продакшен не включать автоматически с merge; следовать AGENTS.md §10 и docs/deployment.md.

В этом планировочном PR только документ; код, схема БД, настройки VPS, рабочие CI и статус сценариев не меняются. Точные значения retention/cap, название admin route и границы allowlist — предложенные технические решения, а не уже проверенная production конфигурация. Ограничения полноты (приватные/небезопасные path, S3 и трафик вне edge) намеренные. Если безопасно реализовать сбор на фактическом ingress невозможно, зафиксировать блокер, не расширять raw logging.

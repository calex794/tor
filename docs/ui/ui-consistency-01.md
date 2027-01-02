# UI-CONSISTENCY-01 — единый roadmap пользовательского интерфейса TOR

Статус: **R01 в работе; начата независимая реализация R02.1 / R03.1 / R05.2 / R06.1**. [Аудит и матрица соответствия](ui-consistency-01-audit.md). Согласования: 1–2 января 2027 г.
[Реестр требований (26 пакетов, исходные номера 1–400)](https://app.notion.com/p/44932a84beec81fd8075db22a5964b25) — источник продуктовых решений, исключений и приоритетов. Этот файл — исполнимый план и журнал приёмки одного интеграционного PR, а не новый дизайн. 400 — количество пронумерованных предложений, не количество принятых функций. 1–110 в реестре восстановлены по смыслу, не дословно.

## 1. Исполнение

- Один Draft PR `h/ui-consistency-01` → `main`. Внутри — небольшие предметные коммиты и девять контрольных этапов; никакого прямого push в main, отдельных PR на каждую страницу, незапрошенного merge или deployment.
- Назначение: H-01/H-04/H-05/H-07/H-08/H-09/H-11/H-12 с релевантными сценариями из [tasks.tsv](../roadmap/tasks.tsv). Изменения бизнес-логики выполняет её существующий владелец A–G; общие контракты, миграции, карта модулей и wiring — через I по AGENTS.md. Сохранить исходные S и тесты; не вводить вторую систему авторизации, финансов, событий, storage или очередей.
- Перед реализацией: [AGENTS.md](../../AGENTS.md), [decisions](../roadmap/decisions-v1.md), [HTTP](../roadmap/api-v1.md), [данные и события](../roadmap/data-and-events.md), [roadmap](../roadmap/README.md), [визуальный контракт](inventory/ui-visual-contract-20261229.md), действующий BOOK-V14 и актуальные согласованные версии свойств/состояний.
- Для каждого этапа указать старое и новое поведение, владельца данных, сценарий S, точные пути/контракты, тест позитивный и негативный (PG, браузер, права), SHA и результаты CI. Отдельно: не применимо с причиной / уже существует с доказательством / новое / зависимость / отсутствуют исторические данные. Не отмечать готовность по макету или одному коммиту.
- Соблюдать более строгий AGENTS: цель production-файла до 400 строк, существующий запрет выше 600; тесты предупреждение после 800, блокировка после 1000. Не ослаблять проверку размера и feature-layout. HTTP → service → repository; SSR-компоненты переиспользуются; междоменные порты через contracts.
- Принятые решения не перепроектировать. Технические варианты сравнивать только для открытых вопросов, фиксировать их evidence; при продуктовой коллизии обратиться к владельцу проекта. Общие тесты по затронутым областям на каждом этапе, расширенные при ACL, SQL, деньгах и общих типах, полный CI на финальном интеграционном SHA.

## 2. Зависимости и границы

Состояния проверены при составлении плана 02.01.2027, не являются обещанием дальнейшего состояния. Повторно сверять HEAD, merge и changed files до каждого пересечения.

| Связь | Направление | Действие в этом PR |
| --- | --- | --- |
| #2161 (слит по реестру) | BOOK-UNIFY | Развивать каноническую страницу, не возвращать отдельную книгу ЛК |
| #2173, #2190 (открыты) | BOOK-STATE, платные главы до модерации | Использовать итоговый контракт четырёх статусов/прав; не создавать второй lifecycle |
| #2174, #2185 (открыты) | Свойства V8, формы | Переходы к свойствам, общая геометрия; не переписывать V8 и обработчики |
| #2180 (открыт) | Боковое меню библиотеки | Не дублировать изменения меню; интегрировать общую стабильную выдачу |
| #2183 (открыт) | GLOBAL-UI | Не переписывать шапку, поддержку, глобальный вид/CSP; согласовать общие токены |
| #2189 (открыт) | IMPORT-30MB | Ссылки и восстановление списка после импорта, не парсер и не storage |
| #2202, #2205 (открыты) | Редактор, орфография | Только навигационные и визуальные контракты; пакет 8 снят |
| #2207, #2200 (открыты) | Админка, безопасность | Не менять административную оболочку/аналитику безопасности |
| TEAM-REDESIGN | Команды | Ссылка и общий контракт пагинации/видимости; не делать повторный redesign |
| #2177, #2084, #2112, #2055 (слиты по сверке) | Меню, выход, геометрия, общий shell | Сохранить принятые контракты и регрессионные проверки |

Открытый #391 (таксономия) и #305 (read/unread V2), #204 (права закреплённой V1) также требуют проверки пересечений, если затрагиваются соответствующие данные. Не cherry-pick чужую незавершённую разработку без сверки; независимую работу продолжать, зависимый этап не считать принятым до интеграции. Не изменять реальные тарифы Layer, алгоритм рейтинга/приглашений, расчёт денег, правила очереди, S3/шифрование, Panda Telegram, глобальный SEO, редактор или админку за рамками согласованного интерфейса.

## 3. Карта этапов

| Этап | Результат | Пакеты / требования | Предпосылки |
| --- | --- | --- | --- |
| R01 | Аудит и матрица соответствия | 1–400 | актуальный main |
| R02 | Общие UI и data-контракты | 168–176, 382–400 | R01, I для общих контрактов |
| R03 | Страница книги, оглавление | 1–80; 81–95 исключены | R02, BOOK-UNIFY/STATE |
| R04 | Мои книги, операции, очереди | 96–176 | R02–03, STATE, существующий scheduler |
| R05 | Условный ЛК, обзор, настройки | 177–234, 369–370 | R02, read projections R04 и финансовый ledger |
| R06 | Почта, обсуждения, уведомления, подписки, подборки | 235–298 | R02, R05, разрешённые источники данных |
| R07 | Layer, статистика, финансы | 299–314, 330–370 | R02, R04–05, D/B/C/E/F projections |
| R08 | Личные книги, рейтинг, приглашения | 315–329, 371–381 | R02, R05, общая читалка/редактор по контракту |
| R09 | Интеграция и финальная приёмка | 1–400, 382–400 | R01–08, актуальные зависимости |

Внутри одной ветки допустимы независимые подпакеты при ясном владении файлами. Не заводить дополнительные PR в рамках UI-CONSISTENCY-01. Число этапов не равно проценту реализации.

## R01. Аудит и трассировка

Статус: в работе; [R01 audit](ui-consistency-01-audit.md) — 26/26 пакетов сопоставлены с этапами и существующими проекциями, исходный main 25/25 CI, 11 PR проверены по HEAD и changed files. Реальная нагрузочная/визуальная база и полный аудит источников ещё не завершены. При составлении roadmap проверены Notion, AGENTS.md, основные roadmap-документы, `tasks.tsv`, UI-VISUAL-CONTRACT, открытые PR, выборочные файлы main.
Наблюдения: `crates/web/templates/account_nav.html` ещё содержит details-группы, отдельные группы/апелляции/пароль/сеансы. `crates/web/src/author_pages/owned_book_list.rs` уже использует каноническую ссылку, owner cover action, lazy image, но содержит старые проекции и интеграцию списка Layer. `crates/web/src/book_follow_page/owner_preview.rs` имеет отдельную закрытую проекцию и большой notice; защита и private response обязательны. Это начальный аудит, не доказательство отсутствия всех функций.

- [ ] R01.1 Зафиксировать точный base SHA, открыть дерево маршрутов/feature-layout, тесты, схемы, existing UI; проверить #2173/#2174/#2180/#2183/#2189/#2190/#2202/#2205 и TEAM-REDESIGN.
- [ ] R01.2 Создать матрицу coverage в этой ветке: номер/диапазон требования, статус, существующий путь, владелец, этап, тест, evidence. Для 1–110 не изобретать точные номера; выделить поздние решения и исключения.
- [ ] R01.3 Проверить владельцев и источники каждого счётчика: главы, платность/гранты, первые публикации, слоты, отзывы/оценки/благодарности, подписки, сообщения, unread, аналитика, Layer, ledger, рейтинг/рефералы. Разделить UI, read projection, новые события/команды, внешние зависимости.
- [ ] R01.4 Зафиксировать baseline производительности (сценарии на 0/1/25/100/много книг и глав, SQL, payload, latency, explain, браузерная геометрия). Сверить действующие тесты и эталон BOOK-V14; зарегистрировать новые screen types в shell-contract.
- [ ] R01.5 Разрешить пересечения с параллельными PR; план миграций/владения и безопасного включения согласовать с I. Не подменять неизвестные показатели нулём.

Gate: вся область 26 пакетов имеет этап и критерий; открытые вопросы/зависимости явны; baseline и сценарии привязаны к SHA. Аудит не завершён только потому, что существует этот документ.

## R02. Архитектурный фундамент

- [ ] R02.1 Общие SSR-компоненты: навигация, заголовок, вкладки URL/aria-current, поиск/filter/sort, pager, карточки и пустые состояния, статусы, hints, counters, bulk bar; progressive enhancement, общая тема, keyboard/focus. Сохранить геометрию #2112: 1344 max, 288/272 sidebar, 24/16 gap, 32/20 top, 56 bottom; проверять существующие breakpoints 320, 390, 768, 800, 801, 1024, 1100, 1101, 1440 (не переопределять дизайн других семейств).
- [ ] R02.2 Стабильная выдача: фиксированный порядок и неизменяемый ID tie-break, новый snapshot только при явном refresh/изменении фильтров/сортировки; новый контент не вклинивается; показатели обновляются без перестановки. Back/forward восстанавливает выдачу, страницу, размер и scroll. Один контракт для /me/books, каталога, библиотеки, профилей переводчиков, команд, прочих согласованных списков.
- [ ] R02.3 Технический выбор фиксации: измерить существующие cursor/query paths, сравнить ограниченный actor/query-scoped snapshot ordered IDs и версионные read models. Не выдавать OFFSET или keyset по изменяемой метрике за стабильность. Без долгоживущей транзакции. Зафиксировать лимиты/TTL/инвалидирование/ресурсный бюджет по измерениям; expired snapshot — понятное обновление, не незаметная пересортировка. Снимок не разрешает доступ: фильтрация актуальных ACL при каждом чтении, новые выдачи при изменении прав, никакой выдачи устаревших закрытых ID/счётчиков другому actor.
- [ ] R02.4 Массовый выбор ID, Shift-range, выбор страницы/выдачи; серверный preview и execute с bounded batches, CSRF/Origin, idempotency/revision существующего контракта, повторная авторизация каждого объекта, итог success/skipped/failed. Зафиксировать поведение при изменении состава/цены/состояния между preview и execute. Не выполнять скрытно по изменившемуся фильтру.
- [ ] R02.5 Пакетные read projections по разрешённым ID, lazy-load, bounded inputs, агрегаты, typed ports, недоступное ≠ 0, точные money types, единые форматы времени/символов/PC; безопасное escaping, no-store для приватного.
- [ ] R02.6 Архитектурные проверки: reuse компонентов, запрет дублирующих sidebar/CSS/JS/второй auth, file/layout limits, N+1, screen registry; не ломать existing gates.

Gate: PG/браузер доказывают отсутствие повторов/пропусков из-за изменения сортируемых метрик между страницами; добавление и удаление объектов, истечение снимка, смена прав, back, multi-select, чужой токен, отсутствие JS. Приватный снимок не выдаёт чужих данных. Геометрия и a11y обеих тем.

## R03. Страница книги и оглавление

Пакеты 1–7 (1–80), S019/S020/S021/S022/S025/S048/S058, H-04/H-07/H-09; editor 81–95 вне scope.
- [ ] R03.1 Сверить BOOK-V14 и унифицировать общую разметку и метаданные public/owner/closed /books/{id}: убрать ru, пустого автора, дубли; русский title, оригинальное и альтернативное под ним; кликабельные переводчик/команда/таксономия, символьный объём, статистика, реальные отдельные оценки. Язык перевода автоматически русский при создании; язык оригинала и фильтр сохранить.
- [ ] R03.2 Компактный административный статус под названием, причина с ACL, обычная одобренная без бейджа; вкладки Главы/Комментарии/Отзывы/Связанные только по функциональности и правам; свойства/статистика/ошибки слева; не раскрывать закрытую книгу через SEO, рекомендации, счётчики или metadata. Ссылка оригинала только в свойствах, без reader-mode switch.
- [ ] R03.3 Cover click для владельца; начальное/продолженное чтение по реальному прогрессу; zero chapters и approved позволяют library/follow; компактное пустое. В TOC добавить/импорт, сохранение маршрутов.
- [ ] R03.4 Единая таблица оглавления: владелец title→editor, отдельно Читать; читатель title→reader; карандаш→быстрые свойства (title/price/paid/delay/delete), без ellipsis. Опубликованные и отложенные по общему порядку, без покупки своих глав; слот дата/время или часы без выдуманной даты, менее контрастные прочитанные; scroll и сортировка.
- [ ] R03.5 Bulk главы (выбор страницы/Shift/все): цена, paid/free, delay/undelay, удаление с подтверждением. Использовать текущие команды и revision/ACL; не разрушить приобретённую редакцию. Удаление книги не входит.
- [ ] R03.6 Две колонки owner TOC: просмотры/покупки и комментарии/спасибо; без дохода/настраиваемых колонок; относительная дата первого выпуска, hover exact, полная дата в editor; batch metrics и mobile. Сохранить первый выпуск/ID/историю при повторной отложке. Не менять алгоритм scheduler, paid grants, S3/GC.

Gate: guest/reader/owner/team/revoked/blocked/deletion/pending/rejected/approved-zero, free/paid/acquired, old/new immutable versions, bulk preview and stale revision, 0/1/long TOC, no JS, mobile+desktop. PG and browser verify no data leak, purchase, first release and ordering preserved. Reuse existing paid/S3/reader tests.

## R04. Мои книги

Пакеты 9–13 (96–176), H-04/H-07, S019/S020/S021/S026/S030/S058. Нумерация 96–110 не целиком принята; окончательный макет главнее.
- [ ] R04.1 Одна компактная горизонтальная карточка: cover 94×141 ориентир, высота ~160, 8–10 padding/4–6 row gap, без аннотации и второго режима; RU title / secondary, genre/tag, категория/роль/checkbox top-right. Cover click, title→book. Метрики главы/платные/очередь/рейтинг+votes/спасибо/качество+votes. Объём в символах исключён из карточки уточнением пользователя 02.01.2027. 4 быстрых действия +Глава/Импорт/шестерёнка/Статистика, без Ещё; дата регистрации, просмотры/день, доход PC/день и месяц с ACL. Действия по роли/состоянию.
- [ ] R04.2 Четыре независимых translation states ongoing/completed/paused/abandoned; planned не новая опция; rare admin status под ролью справа, без пустой полосы/бейджа обычной книги; цвет и причина. Не создавать альтернативную модель #2173.
- [ ] R04.3 Header count/create right, search по всем названиям и ID; filters translation/admin/team incl no team/category/role/schedule/reserve; sort release/registration/title/chapter count/month income/day views/reserve + direction; найдено, сброс при active; 25 default/50/100, no pager if one page, запоминание, debounce и возврат. Применить R02 snapshot и lazy covers. Layer перенести в R07.
- [ ] R04.4 Bulk books: status, team assign/remove, price paid chapters, enable/disable schedule and settings, auto-open settings; preview и отчёт, серверные доменные команды/ACL. 137–138 исключены — ни массовой подачи, ни отзыва удаления книг. Индивидуальное удаление через свойства.
- [ ] R04.5 Реальная очередь: count + дни по слотам, зелёный >=7, жёлтый >=3 и <7, красный <3/empty; выключена — count only; completed empty без warning; admin pause без ложного запаса. Hover next/last, click schedule, фильтры <3/<7, пакетно. Не отдельная строка или страница очередей.

Gate: сравнение с утверждённой карточкой, 0/1/25/100 и длинные названия, stable metrics и filters, права на участника/владельца, реальные сценарии disabled/admin pause, перестановка/повторный выпуск, bulk mix allowed/denied/stale, нельзя массово удалить книгу; финансовые ACL, отсутствие N+1 и регрессий импорта.

## R05. Оболочка ЛК, Обзор, Настройки

Пакеты 14–16 (177–234), 369–370; H-01/H-03/H-08/H-11, S002 и связанные account scenarios.
- [ ] R05.1 Server-side capability projection: читатель, первая зарегистрированная книга до модерации и с 0 глав, участник перевода без владения, существующий пакет, финансовая история после передачи/удаления. «Мои книги» всегда для регистрации первой, личные книги независимо; скрывать недоступные авторские разделы, не ручной toggle. Финансы/финансовые виджеты только после первого фактического дохода с книг, затем сохранять при нуле/выводе/удалении; читательский PC независим.
- [ ] R05.2 Единое меню: Обзор, Библиотека, Подписки на авторов, Подборки, Уведомления, Почта, Обсуждения; Книги и авторство — Мои книги, Мои пакеты книг, Мои команды, Статистика, Финансы автора, Личные книги (условно); Аккаунт — Мой рейтинг, Приглашения, Настройки. Без details-групп desktop, компактные mono-icons, мобильное раскрытие, parent aria-current, стабильная ширина, счётчики без нулей. Exchange/refunds без изменений. Не возвращать Create/Logout в меню.
- [ ] R05.3 Обзор: баланс PC, библиотека, новые непрочитанные главы, последние 3 продолжения, авторские views/day, income/day/month при первом доходе, график 7/14/30/90, очередь/low reserve, ошибки/модерация; deep links с filters. Пустые блоки скрыть; не дублировать analytics. Реальные bounded projections.
- [ ] R05.4 Settings tabs Профиль/Безопасность/Уведомления/Рекомендации/Исключения, URL, старые GET в нужную вкладку, сохранять POST/CSRF. Avatar click, публичные данные, email verification; password/sessions/devices/existing links; type/channel notifications conditional author; существующие recommendation/exclusion contracts. Только действующие функции, dirty save и предупреждение при уходе. Telegram не переписывать.
- [ ] R05.5 Интеграция capability/read models с R06/R07; старые deep links работают до и после redirect.

Gate: matrix reader/first book/participant/team member/deleted books/Layer history/first income/zero balance/revoked; direct URL и SSR tests, password/session revocation, no CSS-only ACL; вкладки не сдвигают shell, no unsaved data loss, mobile, count consistency.

## R06. Читательские и социальные разделы

Пакеты 17–20 (235–298), H-08, S011/S012/S014/S057 и E/F/C соответствующие сценарии.
- [ ] R06.1 Почта: tabs Личные сообщения/Группы, two-pane desktop/mobile list-thread, scroll return; реальные unread/time/preview, fixed composer, draft per actor+dialog с проверкой при смене аккаунта/отзыве доступа. Сохранить existing send, pagination, membership, ACL/CSRF и replay. Не вводить новый чат.
- [ ] R06.2 Обсуждения: Ответы/Мои комментарии/Апелляции, название книги/главы, точный anchor, inline reply, статус и reason апелляции, существующая модерация.
- [ ] R06.3 Уведомления: All/Unread/Reader/Author/System, conditional author tab; группировать chapters per book, errors per book, low queues; не объединять moderation/finance, сохранить individual IDs. Read one/all/category; относительное/точное время, прямые links; stable list, «Новые уведомления», не копировать почту; синхронизировать counts и link settings. Уточнить реальные типы и event owners; без генерации фиктивных событий.
- [ ] R06.4 Подписки: avatar/nick→profile, count visible books, last release, new unread, since; search nickname/ID, sort activity/name/date/count, stable paging, per-creator notifications, unsubscribe. 279 нет, 280 заменён: inline collapsed expandable grouped books+chapter tiles, lazy fetch, books by last release, chapters TOC, unread only. Серый free; золотистый paid+lock или acquired+check, title/PC hint, доступная icon/label; не путать наличие гранта и платность, не выдавать недоступное.
- [ ] R06.5 Подборки: Мои/Сохранённые/Публичные, create, four-cover mosaic (не раскрывать недоступные covers), title/count/saves/visibility/creator/update, search/sort/stable paging, gear/bookmark; без длинной аннотации, не смешивать библиотечные папки и Layer.

Gate: E/PG/Browser actor isolation, чужие dialog/group/collection IDs, удалённая/скрытая книга, unread групп не уничтожает individual states, новые события не сдвигают страницы, group previews XSS, drafts/logout, paid tile purchase/read routes, keyboard/mobile themes. Проверить #305 и event replay.

## R07. Layer, статистика и финансы

Пакеты 21, 23, 24 (299–314, 330–370), B/D/C/E/F domain owners; S031/S032/S034/S035/S038/S039/S041 и остальные подтверждённые сценарии по матрице.
- [ ] R07.1 «Мои пакеты книг» отдельная страница, create, collage, name→package, count, actual tariffs/status/active accesses/purchases/month income, gear/statistics, filters/pager. Не придумывать тарифы 30 дней/бессрочно из макета. Existing preview/compose/terms, grandfathered buyers, доступ к существующим Layer без книг; без bulk.
- [ ] R07.2 Метрики: all/specific book, 7/30/90/365/custom, views vs unique readers (не суммировать daily unique как period unique), thanks/comments/library adds/follows/unfollows/original&translation rating changes, previous comparable period, chart switch, book compare/chapter drilldown, continuation stats, CSV. Проверить фактическую доступность истории; новые измерения только с момента достоверного сбора, неизвестное прочерк, без fabricated backfill. Bounded aggregates/read ports, не raw scans на каждый HTTP.
- [ ] R07.3 Ledger-based finance tabs Обзор/По книгам/Операции/Выплаты; available vs processing; today/yesterday/current/previous month and range/chart; sources, books/chapters/Layer, own share/net, refunds/adjustments, filters, stable paging/CSV; actual payout states. Не менять суммы, распределение, возвраты или выплаты; отличать gross turnover/net accrual/withdrawable; не раскрывать чужие начисления.
- [ ] R07.4 Capability from first actual book-related income incl retained financial history; reuse R05, not balance >0/current income >0. Verify scope of own books/transferred/deleted and historic participant. Consistent date boundaries/timezone with existing ledger; exact minor units.
- [ ] R07.5 Источники и стоимость вычислений: event-to-projection владельца, идемпотентность/replay, индексы/refresh/backfill только авторитетных событий и через I; CSV actor isolation, escape formula cells, bounded/streaming export. Не изменять ledger исторически ради UI.

Gate: PG transactions, actual grant and payout history, revenue/reversal/share reconciliation, zero vs missing, first income and retained history, no finance leak after ownership transfer, no Layer entitlement loss, chart totals vs sources, counts at date boundaries; performance budget and real browser drilldowns; no fake financial values.

## R08. Личные книги, рейтинг, приглашения

Пакеты 22, 25 (315–329, 371–381); C/reading, F/referrals, existing accounts/ratings, H-05/H-11.
- [ ] R08.1 Личные книги (owner only): count/create, cover placeholder if unavailable, title/chapters/chars/last edit, search/sort/stable pagination, title→TOC, gear, read/+chapter. Common reader/editor/TOC visuals, no paid/publication controls; отдельные server routes/ACL/storage. Не включать в публичную аналитику, авторство или доходы. Editor internal work stays #2202/#2205.
- [ ] R08.2 Rating: current position/points, chart and history, achievements/progress, use real existing score sources; no algorithm changes or fictitious history. Independent of registered books.
- [ ] R08.3 Referrals: actual count/rewards, copy link, private paginated invitation history; no new reward rules/PII leak. Available without books.
- [ ] R08.4 Cross-page navigation and return to R05, a11y and exact geometry in empty/nonempty states.

Gate: real owner isolation for personal text and direct URLs, no payment or public inclusion, reader progress and edit workflows, rating history and progress from facts, referral reward reconciliation/private fields, mobile/desktop.

## R09. Комплексная приёмка

- [ ] R09.1 Обновить ветку с актуальным main, сверить зависимости, устранить conflicts с сохранением approved contracts; пересчитать всю coverage matrix. Все принятые строки mapped to evidence; excluded/duplicate/other PR marked with reasons. Нет unresolved product blocker; отсутствующая история данных не выдумана.
- [ ] R09.2 Repository rules, feature-layout/file limits, roadmap checker, formatting, clippy/check, affected Rust/JS unit suites, real PG HTTP tests (clean schema + migrations + existing data where applicable). Check no route/CSRF/Origin/auth regressions.
- [ ] R09.3 Реальная браузерная приёмка всех затронутых типов экранов по shell-contract, both themes, widths 320/390/768/800/801/1024/1100/1101/1440, keyboard and native no-JS routes; no jump/overflow, active parent, actual actions, screenshots and measurements on same SHA. Не принимать число screenshot без проверки содержимого.
- [ ] R09.4 Негативные матрицы: guest, reader, owner, translator, team member, revoked user, admin according existing contracts; pending/rejected/approved-zero/blocked/deleting/deleted; free/paid/acquired, old pinned edition, other actor's IDs, stale snapshot, expired/replayed commands, concurrent bulk/release/finance changes. Preserve security, privacy, access and money.
- [ ] R09.5 Performance: SQL counts do not scale per card/chapter, bounded read/export/snapshot memory, concurrency, indexes/explain, 0/1/25/100 and large lists, long TOC, slow network, lazy load; compare same baseline from R01 and document regressions. Use measured budget, not invented thresholds.
- [ ] R09.6 Full mandatory Integration CI on exact final HEAD, all required checks green, no skipped unknown deps/relaxed gates; evidence links, visual review, final coverage, remaining limitations. Ready for review only then; merge and deployment governed by AGENTS and user request.

## 4. Traceability — 26 packages

| Package | Source numbers | Work | Notes |
| --- | --- | --- | --- |
| 1 | 1–7 | R03.1 | Language and fields |
| 2 | 8–15 | R03.2 | Moderation |
| 3 | 16–25 | R03.1–2 | Common page |
| 4 | 26–35 | R03.2–3 | 32 properties only; 34 rejected |
| 5 | 36–50 | R03.4 | 37 title editor; 38 pencil; 39 no ellipsis |
| 6 | 51–65 | R02.4/R03.5 | Chapter bulk allowed |
| 7 | 66–80 | R03.6 | 68 income removed; 74–75 fixed columns |
| 8 | 81–95 | External #2202/#2205 | Excluded, integration links only |
| 9 | 96–110 | R04.1–2 | Final card controls; range not all individually approved |
| 10 | 111–125 | R04.3 | Search/filter/sort |
| 11 | 126–140 | R02.4/R04.4 | 137–138 rejected, no bulk deletion books |
| 12 | 141–155 | R04.5 | Real slots/queue |
| 13 | 156–176 | R02.2–4/R04.3 | Stable list everywhere in scope |
| 14 | 177–191 | R05.2/R05.4/R06.1–2 | Reused numbering 187–191, final semantics |
| 15 | 192–219 | R05.1/R05.3 | Capability + overview |
| 16 | 220–234 | R05.4 | Settings |
| 17 | 235–249 | R06.1–2 | Mail/discussions |
| 18 | 250–267 | R06.3 | Notifications |
| 19 | 268–282 | R06.4 | 279 removed, 280 inline list + access colors |
| 20 | 283–298 | R06.5 | Collections |
| 21 | 299–314 | R07.1 | Layer |
| 22 | 315–329 | R08.1 | Personal books |
| 23 | 330–348 | R07.2/R07.5 | Nonfinancial metrics |
| 24 | 349–370 | R07.3–5/R05.1 | First income then history |
| 25 | 371–381 | R08.2–3 | Rank/referrals |
| 26 | 382–400 | R02/R09, all stages | Shared components, architecture and acceptance |

## 5. Control points and status log

| Gate | State | Commit / CI / evidence |
| --- | --- | --- |
| R01 | In progress; 26/26 packages mapped, baseline CI verified, 11 PR checked | [audit](ui-consistency-01-audit.md); b093b01aa0713d38a36361e1fc2c9c61239d825c; performance/data/remaining overlaps pending |
| R02 | In progress: shared SSR links, frozen owner-list pilot | 1b5e0f7, 0222067, d970d9b, d45a01a, ef5fd1a, 452d81f; runtime acceptance pending |
| R03 | In progress: shared metadata fallback/owner | ec48e91; language/empty fields, tests added |
| R04 | In progress: owner-list search, sorting and pagination pilot | d45a01a, ef5fd1a, 452d81f; PG and browser acceptance pending |
| R05 | In progress: one Mail sidebar destination | 1b5e0f7; other capability/menu work pending |
| R06 | In progress: mail tabs + notification/digest navigation | 1b5e0f7, 0222067, d970d9b; other reader sections pending |
| R07 | Planned | — |
| R08 | Planned | — |
| R09 | Planned | — |

For each closed work item append exact SHA, code/tests, PG/browser run links, observed result and remaining limitation. Do not mark an entire gate complete by counting unchecked items or estimates. Update existing Notion registry with links and observed progress, not a second decision registry.

## 6. Open technical questions

Snapshot implementation/TTL/budget; complete source inventory for unique readers, historical ratings, unread counts, queue warnings and errors, Layer terms, financial history, mail preview and group unread, invitations; exact current TEAM-REDESIGN branch; retrieval of authoritative V14 artifact; mapping early 1–110 where precise numbering lost. These are engineering/evidence tasks R01/R02, not permission to change accepted product semantics. No estimates or release dates asserted.

## 7. Implementation log — 02.01.2027

Independent work started while R01 measured baseline and data-source audit remain open. No stage gate is closed.

| SHA | Work / traceability | Evidence / limitations |
| --- | --- | --- |
| [1b5e0f7](https://github.com/calex794/tor/commit/1b5e0f7065b23c3d6e4801ffd5cb1153c5e9dfb4) | R02.1, R05.2, R06.1 (235, 382–383): shared SSR section tabs, personal/group mail under one sidebar link «Почта», routes preserved, child route active parent, notification tab renderer reused | Rust tests for escaping/active state and browser assertions added; no permission/data mutations |
| [0222067](https://github.com/calex794/tor/commit/0222067b2701b7a8ed5ee76402f10bb7b027e36a) | R02.1/R06.3: daily digest uses the same notification tab links and marks its own section current | Existing notification categories and read/delivery policy unchanged; approved grouping and unread filters not yet implemented |
| [ec48e91](https://github.com/calex794/tor/commit/ec48e916a7a7703410f4471dc0d574ddb4486088) | R03.1 (1–7, partial 16–25): shared basic_credits() and original title renderer, no technical target language rows, no empty author/title/genre groups, genres use existing catalog taxonomy links, unknown original language code not printed | New unit regression tests; preserve private projection and noindex/ACL, public known original-language labels. Create form/default language, full page layout and compact moderation status pending |
| [d970d9b](https://github.com/calex794/tor/commit/d970d9b70020ff3690dcd2f7bc541f32f3456aff) | R02.1/R06.1: existing top-level page header stays before tabs, thread tabs outside existing two-pane workspace, shared theme styles | Header ordering regression test; real browser geometry pending |

Static readback and JavaScript syntax parsing of account_line_browser.cjs succeeded. Rust unit/PG/browser runs not performed in local environment (rustc/cargo unavailable). No claim of passing new CI until verified on current SHA. Existing file-level intersections: #2174 notifications.rs/pages.rs and #2183 pages.rs (and shared styles to recheck); changes restricted to renderer/navigation; reconcile at integration, no cherry-picking. No migration, financial change, new storage/cache, snapshot or bulk command implementation yet. Next independent R02 work: bounded stable-order/read snapshot contract, then ID-based selection; measure before setting TTL/limits and use live ACL.


### Frozen owner-list pilot — R02.2–3 / R04.3

- Commits d45a01a, ef5fd1a, 452d81f: stable ordered book IDs, session/actor-scoped opaque snapshot token, current-page hydration with whole-set live owner ACL in a short repeatable-read transaction. Explicit refresh changes order; title changes update displayed metadata without reordering; new books enter on refresh; owner access loss invalidates the entire old view. Original cursor links remain supported.
- Numbered 25/50/100 pages; registration/title/chapter-count/last-release sorting; search across current/original/alternative titles or exact ID. Only existing owner-status filters. No financial or queue-derived sorts yet.
- Provisional in-process budget: 15-minute TTL, 8 entries per actor, 128 retained entries, 131072 retained IDs, 16384 IDs per order. Overflow is explicit with legacy cursor fallback; not a book-count limit. Restart/eviction expires tokens. These are engineering pilot limits, not measured production guarantees. In-flight allocations and concurrency need measurement. An unversioned first-page URL resolves the latest matching order; cross-tab restoration, remembered size and scroll still need work. Other lists and ID bulk selection remain pending.
- Added cache unit cases and PG scenario with 105 books, title change, insertion, explicit refresh, cross-owner hydration and ACL revocation on a different page. Tests not yet confirmed passing. Prior CI 452d81f: architecture/roadmap passed; rustfmt and route guard failed because the shared owner predicate replaced literal SQL. Follow-up applies the six exact rustfmt hunks and extends the guard to check both cursor and snapshot paths, live hydration and actor/session cache binding, without removing the owner boundary. Exact-head CI still required; no stage gate closed.


### R02.4 / R04.4 — selection foundation

- 4c11454: replace runtime SQL strings rejected by SQLx 0.9 with static compile-time literals and closed sort alternatives; separate transaction setup from BEGIN. RIL verification updated for the actual shared WHERE macro, not a bypass. Latest CI must confirm.
- Browser selection in frozen /me/books only: checkboxes, page selection, all results minus exclusions, same-snapshot sessionStorage across pages, same-page Shift range, sticky selected count and clear. No new mutation command or fake preview. Without JS the existing list/links still work; selection controls are hidden. Storage blocked means no cross-page persistence. A changed snapshot clears selection. Only exact decimal string IDs, bounded 16384; no Number coercion. Server pure resolver checks frozen membership, duplicates and preserves order; not yet wired to preview/execute, which must recheck live ACL/revisions.
- Added four Node model cases to existing UI shell preflight and Rust resolver tests. Browser interaction/geometry, real mutation preview/report, other lists and performance acceptance remain open. R02/R04 still in progress; 0/9 gates accepted.


### R04.4 — first real bulk command: schedule enable/disable

- Translation-status update remains dependent on #2173: current database still has planned and lacks the agreed abandoned status. Do not fork the model.
- First bounded action: enable/disable existing configured book schedules. Snapshot selection → actor-bound batch preview → single-use in-memory plan (5-minute expiry, at most 128, one per session) → explicit confirmation. No default slot creation, max 100 books per operation in this pilot. Already-correct, unconfigured, inaccessible, held, blocked or deletion-pending items excluded. Apply rechecks live session, owner role and revision inside each locked Book transaction, calls existing S058 replace rules, preserves cadence inputs and never directly releases chapters. Independent outcomes, no automatic retries; no mass deletion.
- Fixed scoped owner list CSP to actually permit its reviewed self-hosted script. New POST route registered in RIL/inventory/generated Nginx allowlist; no edge deployment. Exact route-count regression updated. Test additions are not runtime acceptance. Need PG/browser execution, stale/replay/CSRF checks, handling of larger operations and remaining commands. No gate closed.


### R04.4 — batch cadence editing (requirements 133–135)

- Extend the existing reviewed plan/route, no second endpoint or scheduler: explicitly choose enable, disable, or change cadence. Cadence changes interval and Moscow slots only; each book retains its enabled state. Toggle retains interval/slots. Same S058 validator and replacement transaction, duplicate slots allowed, sorted 1–100 slots, interval 1–3650. Do not initialize unconfigured books implicitly. Preview shows before/after real cadence values and no-op count; confirmation stores typed change plus reviewed revisions, checks owner/session/state/revision at write, never directly releases chapters.
- Added domain target validation/preservation tests, PG invalid order, duplicate slots, disabled-state preservation, no-op preview, browser cadence input visibility/disabled behavior. Applied CI formatting hunks for previous PG test. Exact-head tests not yet confirmed, no gate closed. Existing 100-book pilot bound remains, no team or translation-status command in this slice.


### R04.4 — batch Team assignment (requirement 131)

- User confirmed continue implementation in Draft and perform full tests before merge; known formatting failure from b380241 fixed. Do not waive acceptance or count untested work as complete.
- Selected frozen Book IDs → choose eligible Team or no Team → reviewed before/after list with transfer count → explicit single-use confirmation. Reuse S028 TeamAssignmentService::assign_owned and its existing live-session, target membership, Book owner lock, expected active Team compare-and-set, historical link and explicit-transfer semantics. No changes to owner, Book ACL, money, published chapters or Team architecture. Existing single-assignment policy preserved. One batched preview; independent per-book results. Generic bounded plan store reused for both actions with separate types, no cross-command plan execution. Pilot max 100 books and explicit 200 destination choices (larger choice sets need a search/pager); no limit on registered books. New POST registered in RIL/UI/edge; browser selection payload assertions extended. Full PG/browser acceptance and detailed per-item reports remain open. No stage gate closed.

- Follow-up: add an isolated existing S028 PostgreSQL scenario for eligible destination choices, missing CSRF, foreign plan, review without mutation, stale Team CAS and partial results, replay, assignment/removal and unchanged Book roles. Test execution is pending. Keep test-only import below the route so the existing RIL production scanner still sees it.


### R04.4 — batch paid-opening configuration (136)

- Corrected 10 CI rustfmt hunks in the preceding Team implementation. Continue functional development in Draft; no acceptance waiver.
- Selected frozen Book IDs → choose Off, explicit author inheritance or own settings → actual before/after review → typed one-use confirmation. Reuse existing ENOT validation and settings writer; batch preview scoped to current owner/membership, old ownership epoch never revives prior owner's configuration. Apply binds live actor/session, owner role, exact ownership/settings revisions and author-template revision for inheritance, all in the existing writer transaction. Missing author template requires configuration before mass inheritance. No implicit worker activation, opening, slot/cap reset, purchase or ledger mutation. Skip equal configurations. 100-book pilot bound remains. Registered new POST and matching RIL/UI/edge; browser selection payload assertions extended. Full PG/browser acceptance pending.
- Requirement 132 (existing paid-chapter repricing) remains open, not substituted with price defaults for future chapters. Existing paid text editor rejects price changes; DROP-U tariff kernel currently admits only paid/free boundary switches, not positive-to-positive repricing, and manual orchestration is inactive. Need dedicated reviewed price-only contract, correct checkout/offer fencing, revision/receipt semantics, historical entitlement tests and bounded execution. Do not bypass these by raw SQL updates of chapter prices. Translation state still dependent on #2173. No gate closed.

- Added existing isolated PG HTTP fixture coverage: missing template, invalid time, missing CSRF, review read-only, own settings, replay, stale inherited-template revision, successful inheritance, no-op and off. Tests authored, execution pending.


### R04.1 / R04.5 — compact owner cards and queue reserve (first slice)

- One horizontal card (desktop cover 94x141; mobile 64x96), no description or More menu. Canonical title, cover shortcut retained, original title and category/role badges, stored genres/tags, independent translation/admin statuses, registration and release dates. Add/import hidden for known blocked/deletion/unknown states; settings gear and statistics link retained; queue link opens existing schedule. Planned legacy status not exposed as new option. Full action availability and final relative-date presentation still require STATE integration. Existing Layer section temporarily retained until separate R07 navigation is wired; no removed package access.
- S058 shared queue-frontier aggregate extracted from the individual preview; owner page obtains current metadata/queue facts in one bounded batch plus at most one date-format batch, no per-card SQL requests. Real cursor, duplicate slots, gap slots, Moscow calendar, recovery of unstarted missed slots; inactive/blocked/disabled or unavailable forecast never reports invented reserve. >=7 green, 3–6 yellow, <3 red, empty enabled active warns unless completed. Tooltip next/last. Legacy individual timers remain blockers. Existing individual preview semantics retained. Current waiting definition follows S058 (draft candidates, excluding registration-release/archived/deleted); rebase must reconcile independent delay flag from parallel changes. Added pure forecast/recovery and new browser geometry checks. No runtime acceptance yet.
- Remaining R04.1: actual character volume, ratings/votes/thanks, daily opens and author income from their owning aggregates; do not pretend these facts are available yet. R04.5 schedule/reserve filters/sort, comparison against existing detail preview in PG, resource measurements remain. No stage gate closed.

- Follow-up: add S058 PostgreSQL parity assertions for active slots, gap movement, blocked frontier, disabled cadence, and foreign-owner omission. Add card status/threshold unit tests (7/6/3/2/0, disabled, blocked, completed-empty, unavailable). Tests authored; execution pending.


### R04.1 — approved card: actual reading, earnings and update row

- Preserve the user-provided final compact card, not the interim mockup. Chapter/paid counts have small icons; follow with queue, actual work-rating/votes, chapter thanks, exact-volume slot, translation-rating/votes. Circular native checkbox; update by real first release (UTC, exact date on hover) in the working row; financial/date row separated by a border. First stored nonblank distinct alternative title, fallback to original. No new card mode or More menu.
- C repository reads existing daily opens, thanks and independent ratings for at most 100 current owner Book IDs in one bounded transaction. D repository reads the actor's own immutable chapter-sale earnings for today/month UTC, subtracting linked refund/swap reversals but not wallet settlement, using finance_chapter_postings.book_id. Not gross turnover, payout availability or Layer proceeds. Both require current owner and active owner member; failures/omissions remain unavailable, not zero. Reuse RatingStat and PC formatting. One batch per domain, run alongside the B facts batch. Verify finance query plan and indexes before release.
- Exact characters remain unavailable: S349 bodyless versions and encrypted PACK/S3 objects cannot be counted from byte sizes or by downloading text on a list request. Need authoritative version-level character-count metadata and a bounded backfill; do not fake a count. No acceptance or deployment. Added rendering and reading PG cases; finance/visual/PG acceptance and exact-volume persistence remain open.

- Follow-up: match the reference's cover placeholder, one-decimal rating/vote presentation, compact desktop actions and footer. Add browser metric order and finance/footer placement assertions; add D08 actual posted-income vs buyer gross, owner/foreign actor and duplicate-ID tests, with the original reader-erasure fixture retaining a separate owner. No test execution claimed.


### R04.1 / R04.3 — revised card scope and independent list filters

- User explicitly removed the character-count requirement from the owner card. This supersedes the earlier approved screenshot's volume metric and all proposed volume-specific work for this card. Remove the icon and placeholder; no chapter count metadata migration, S3/PACK reads or backfill for this task. Other screens' requirements unchanged. Browser and rendering contracts updated.
- Frozen query identity now includes independent administrative state, translation state, category and schedule enabled/disabled in addition to search/sort/direction/page size. Existing cursor URLs retain their original contract; snapshot URLs cannot be combined with metadata filters. Bound, validated SQL predicates apply before order and limit, not after paging. A changed filter creates a different order; explicit refresh and ID tie-break retained. Unconfigured schedules count as disabled, not as enabled. Current configured categories only; no new state model or legacy planned option. Conditional reset keeps sort and page size. PG HTTP combined-filter, no-match and invalid-value scenarios and domain validation tests added. Still open: named Team/role filters, reserve and financial/reading metric sorting, saved preferences, debounce/scroll, full acceptance. No gate closed.


### R04.3 — Team filter (116)

- Filter active association by exact Team ID or absence of an active association, before order/limit. Team choices derived from the actor's current owned books, bounded by the existing snapshot budget; no unrelated team roster. If the previous selection disappears, retain a neutral label. If choice query fails, explicitly show unavailable, not an empty factual list. Add S028 HTTP scenarios for assigned/unassigned/foreign ID and invalid filters. Role filter (118) remains open: current list is owner-scoped; broadening it to participant books requires a separate read/access contract, not a bypass of owner commands. Tests not yet executed.


### R04.3 / R04.5 — metric ranking and reserve filters (120–121, 152)

- Before storing a new frozen order, project the complete bounded candidate set from the existing B/C/D domains. Day opens use the same scalar expression as the reading card; net month income reuses the same recipient-scoped earnings query; queue ranking reuses the S058 frontier/forecast and skips card metadata/date formatting. Filter below 3/7 days before pagination; include unfinished empty active queues as zero, exclude disabled, paused/blocked, completed-empty and unknown forecasts from these thresholds. Unknown reserve sorts last in both directions. Exact integer metrics, ID tie-break, no reranking a cached order. Existing snapshot bound 16,384, provisional 2s statement/2.5s transaction budget for a full ranking, reject unavailable/missing ACL rows instead of pretending zero or partially ranking. No SQL in HTTP or new tables, no cross-domain crate dependency. Tests for pure ranking and reserve semantics written; PG parity, load/plan measurements and browser acceptance remain. Filter role remains unresolved because owner-only list does not yet include collaborator books.

- Follow-up PG scenarios: metric-vs-card parity for opens/net income/S058 forecast, foreign owner omission; HTTP ranking of a 100+ book fixture with real daily counter changes, old snapshot preservation versus explicit refresh, unavailable reserve excluded from both thresholds, income/reserve route checks and invalid filter rejection. Tests authored, execution pending.

### R02.2 / R04.3 — session-local list return and debounced search
- Successful snapshot page renders remember the last validated query, token and page for the current actor/session. Bare /me/books restores that page without another ranking; explicit query parameters and explicit snapshot URLs take precedence. A missing/expired order returns 409, not an implicit re-sort. Explicit bare refresh reuses the most recent saved filters/sort/page size and starts page 1. The separate preference cache retains at most 128 session entries for 24 hours, in process; eviction/restart/logout/new session do not promise persistence. No DB/schema/API changes.
- Existing scoped script now loads on empty snapshot lists as well. It canonicalizes the URL with replaceState, debounces search 600ms (IME-safe, retains manual GET submit), and stores only matching snapshot/page scroll coordinates per tab for direct list return. Native back/forward remains active. Direct returns use last server-rendered page in that session; cross-tab interleaving and back-forward cache behavior still need browser acceptance. No claim of AJAX or durable account preferences. Added scope/expiry unit, page-2 PG and JS history validation tests; exact-head CI and real browser scroll/search tests pending.

### R04.3 — live owner count and RIL compatibility
- Corrected the RIL regression on 15884d1: the frozen order is passed directly to the reviewed hydration helper, while a separate clone is retained for successful-render preferences. No checker relaxation or authorization change.
- The My Books header shows the live total under the same owner/non-deleted/non-held scope as the list. Separate from frozen filtered result count, using one scalar count in the existing parallel projection. Count failure is explicit; no fake zero.
- Added PostgreSQL owner/foreign count and filtered count checks, and browser header assertion. Authored, execution pending. Layer extraction and role scope remain open.

### R05.1–2 / R07.1 — separate conditional Layer navigation
- Removed the embedded Layer list and its up-to-100 summary query from My Books. The existing /me/layers is the sole list; independent sidebar entry with correct current/location state. A single actor-scoped EXISTS projection, shared management flag and current verified session determine visibility on account document routes, including former book owners with an existing package. Guests/readers without either capability get no link. Binary requests skip the projection. Existing management routes and D terms/ACL untouched. Full conditional account navigation, package cards, pagination and real metrics remain R05/R07 work; no gate closed.
- Added PostgreSQL owner/foreign capability checks, route-scoping and navigation unit checks, browser no-duplicate assertion. Authored, execution pending. Extra scalar/EXISTS cost and route coverage need acceptance measurements.

### CI correction — exact-head df60a96
- Four previously registered route pairs (owner selection asset, bulk schedule, team and opening POST) account for the reviewed EDGE report 524 pairs / 527 bindings / 518 admitted, replacing 520 / 523 / 514. Family count unchanged; no checks removed.
- Applied all 94 distinct rustfmt diff hunks from failing Integration CI preflight (95 reported, one duplicate), across 22 files. Repository rules reached architecture mutations; four other workflows passed. Neither correction constitutes acceptance until new exact-head runs pass.

### R04.3 — workspace role read foundation (118 / 215)
- Added typed All/Owner/Translator/Moderator filter and live role on each workspace row. Same common metadata/search/team/schedule filters and static sort expressions as owner list, role applied in SQL before LIMIT. Actual owner_id or active translator/moderator Book membership; no Team-derived role, stale owner membership, held/deleted book. Workspace count and whole-order repeatable-read revalidation include role filter; revoked roles invalidate an entire old order. Legacy owner-only order and hydration remain owner-only, no writer or entitlement changes.
- Authored real PG assertions in existing S058 fixture for translator ordering, exclusion from owner path, foreign actor, live role and revocation. Not connected to HTTP/filter UI yet: closed canonical page, covers/metadata/queue/reading/finance and per-action ACL need participant-aware projections and checks; don't expose incomplete role cards or mark filter accepted. Need exact-head CI.

### R04.3 — integrated workspace roles and owner-only selection
- Resolved seven duplicate CSS declarations in the previously failing Repository rules without changing computed final values. Role is part of normalized snapshot query identity, filter/reset and validation; GET /me/books now creates/hydrates workspace orders, not owner-only orders. Legacy cursor path remains owner-only. Existing team/search/metric filters and paging remain shared; all-workspace count at heading, current-filter count below.
- Active Book roles determine card label and live metadata/read/queue projections; public cover only for nonowners, no private cover/editor grant. Finance projects only the verified recipient's own posted earnings with share or current-period earnings, and missing income sorts last, not zero. Participant link to existing member statistics; owner-only quick actions/cover controls withheld. Closed canonical preview remains owner-only; participant closed title currently non-clickable pending shared canonical access and per-action policy. No changes to writer ACL or paid text access.
- Frozen selection uses a separately bounded ordered subset of current active owners, shared allocation if identical. Revalidate entire order and owner subset before rendering; any changed subset or lost filtered role expires the old list. Three existing bulk POST handlers resolve only against bulk_ids, then retain their live domain ACL/CSRF/revision checks. Mixed page selection cannot include participant-only books; no buttons if no eligible books, and owner selection persists across pages containing only participants. RIL proof updated to demand live role predicates and exact bulk subset resolution, not bypass rules.
- Authored PG and HTTP cases for mixed list, role changes/revocation, foreign forged selection, reading/queue projection and recipient isolation, plus role browser select assertion and unit tests. Execution pending. Current limitations: no owner actions newly granted to participants, no closed participant canonical page or private cover yet; role-aware query plans/budget and all tests need verification. No gate accepted.

### R03 / R04.3 — canonical private workspace page for active participants
- Reused the canonical Book V14 page and existing bounded, revision-aware TOC for active translator/moderator membership. B metadata and TOC separately check actor, current A session, live Book membership, closed state and holds. Owner-only API remains owner-only; private participant route excludes public-active books (no age gate fallback), administrative holds, blocks and pending/ordinary deletion. Chapter body/version storage and buyer grants are not loaded. Recheck metadata and role before returning private no-store/noindex response; reader mode does not enter the private projection.
- Same page, read-only chapter list, status and permitted statistics link. No owner mutation forms, purchase/reader links, edit/import/release/selection actions or owner-private cover/rejection reason. My Books closed participant titles link to the canonical route when preview is available. Participant cover remains unavailable, not falsely reported missing. Public owner rendering and owner redirect contract remain unchanged.
- Added rendering tests and mixed-workspace HTTP cases for both roles, private title/no body/no held chapter, guest/reader-view denial, direct owner-edit route denial, hold/revocation and no-store/noindex. Authored, execution pending. Exact-head full CI and actual browser checks required. Participant write permissions and public participant-specific toolbar remain open; no role granted by presentation.

### R03 / R04.3 — reuse existing member text-issue action and refresh stale UI contract
- UI-08 Repository rules on 2ba1fad passed 23/24 tests, failing the obsolete embedded Layer marker. Updated the assertion to require the total and separate conditional Layer page, the actual navigation/card-metrics modules, canonical deletion status link, role controls and owner-only bulk/cover guard. The revised 28 direct source assertions were exercised against exact GitHub blobs; full Node suite and exact-head CI remain pending.
- Linked the existing E-12 issue queue from the closed participant page for both active collaborator roles. No repository write/authorization change: E-12 already checks live Book membership, excludes paid quotes from nonowners and independently validates status mutation. Return links now use the canonical Book URL, not the owner-only alias. Added HTTP assertions for both roles and revocation; no editor/private cover or paid-body rights granted.
- Deployment VM failed before application start on the hosted runner's outbound-proxy listener 127.0.0.2:443. Production clean-install refusal is intentionally unchanged. Need a clean runner/retry, not a bypass. Mass status dependency remains: #2173 merged reference contract, but branch SQL constraint/runtime writer still admit legacy blank/planned and reject abandoned. Do not invent a mapping or write a parallel status model. Full migration/consumer cutover is separate. Price bulk writer and all acceptance remain open.

### R05.1–2 — conditional author navigation and flat groups
- Integration 53308969447 failed to resolve two nested test modules. Explicit paths in parent modules point to their existing files, preserving cases. Repository rules on e4e0336 passed.
- R05.1: indexed actor-scoped EXISTS in B (owned or active translator/moderator book, before chapter creation/moderation) and D (immutable real creator chapter-purchase earnings). Two independent best-effort projections only on account documents, 250 ms budget each; missing capability is hidden, not granted. My Books and Personal Books remain visible, author Stats depends on a book, Finance depends on actual positive historical posting, independent of wallet funding/current shares/holdings. Layer flag preserved. Existing direct routes and writer/finance policies unchanged; the old continuation report remains owner-scoped pending its R07 integration; current financial ledger covers chapter postings, no speculative Layer earnings. Teams first creation and invitation route remain visible until Team capability contract is completed. Added Rust/PG/browser assertions, not yet executed.
- R05.2: replace nested details with two labelled flat groups, keep existing mobile checkbox disclosure and exact SSR active link. Team precedes Stats per 177–191. Desktop menu scrolls within viewport with stable gutter; no alternate nav or new JS. Legacy settings and appeal links retained until their target tabs are implemented (R05.4/R06.2); icons, counters, conditional Team integration and visual acceptance remain open. Browser geometry and static UI assertions updated to the actual flat menu, not removed. No acceptance gate closed.

### R05.1–2: account menu icons, actual unread counters and Team discovery

- Local currentColor icons for all 23 supported link destinations, including existing swap/refund controls; no external assets, no change in routing or active-state logic. Counts are server-derived and capped at 99+, absent for zero/unknown. Notifications use the same live visibility and valid transfer predicates as their list; discussions use the same recipient/age/moderation/read-state scope as the inbox. No mail counter yet: direct/group mail persistence has no reliable unread state, so no fabricated count. Optional projections remain actor-scoped and independently time-bounded; query plans and load budget require acceptance.
- Conditional Team menu: Book author/participant or creation grant, current owned/joined Team, valid incoming invitation or own application history. An active Team page retains its parent link. Public Team directory links to the existing personal Team workspace so first creation remains discoverable even without author rights. No Team creation/Book ACL changes. Existing conditional Layer and financial history logic preserved.
- Unit, static and PG/browser test changes are authored, not yet accepted. Next: verify current HEAD, implement remaining mail unread semantics separately, then overview metrics and settings tabs.

### R05.3 — reader and author overview facts (192–201, 207–219)
- The compact overview shows the actual spendable reader wallet in PC (not combined author payout capacity), unique visible all-library count from existing C projection, and a separately computed exact unfinished-publication count for saved eligible books with live session and age/hold/deletion checks. This backlog is not unread follow events. Missing/timed-out facts display unavailable, never invented zero. SQL aggregates run independently with bounded budgets, not per book.
- Up to three unique recent canonical continuation cards (existing progress recency order), with up to two existing purchased-only archive links filling unused slots; those links are not claimed to be timestamped reading positions. No new reader access or paid grants.
- Live workspace openings for current UTC day and actor-only net historical chapter-sale income today/month, preserving the existing sale-cohort/reversal accounting. Independent conditional sections: financial history survives lost membership and no remaining Book; reader without earnings gets no finance graph. Native GET graph range 7/14/30/90 with UTC dates, exact minor-unit arithmetic, optional accessible day table; no new JS, financial writer or external resource. The graph does not claim Layer/other earnings. Queue reserve, moderation/issues and mail unread remain open, as do Rust/PG/browser and load acceptance.

### R05.3 — actionable author work facts (202–206)
- S058 workspace aggregate reuses the same queue frontier and slot forecast as My Books. It counts waiting draft candidates with enabled schedules, reserve keys below 3 days and books in pending registration moderation. This is the existing S058 semantics, not an independent persistent per-chapter delayed flag. Paused/disabled queues are excluded from the waiting metric and non-comparable forecasts are not counted as low reserve. Exact actor-wide result or unavailable (no truncated totals); bounded read-only transaction and existing member checks.
- E-12 unresolved issue aggregate reuses the per-book issue visibility predicate, including owner-only paid issues. Count new + in_review; book links are paged in batches of 5 with the exact total independent of cursor, quotes not loaded. New read-only status=open filter, existing mutation states unchanged.
- Overview renders positive facts only, links to existing My Books filters with refresh=1 and specific book issue queues with status=open; zero/unknown work does not generate empty blocks. No new RIL routes, no financial mutations. Added unit/PG/HTTP and browser contract checks; execution beyond static assertions remains to be confirmed.

### R05.4 — shared account settings (220–234), first implementation
- Single settings sidebar entry and SSR shell with five canonical query tabs; security combines existing password rotation, device revocation and security history. Profile retains public name/handle/adult consent and reuses live email confirmation status; publication defaults are shown for confirmed creation grant/admin or current ownership. Existing author POST ACLs and all password/session/notification POST routes unchanged.
- Recommendation and exclusion tabs share the existing revisioned topic preference command. Inactive topic controls preserve the full CAS form and owner exclusions are retained server-side; stale revisions fail as before. Exclusions reuse hidden-book restoration. Only supported themes/authors/books rendered; teams, warnings and original language exclusions are not implemented by current F model. Legacy recommendation GET still renders combined preferences/feed in the same shell; legacy password/session/notification GET render their corresponding common tab without redirect. Canonical migration of old links/GET redirects and POST-success URLs remains open.
- Marked ordinary preference forms use in-memory dirty snapshots, native beforeunload and a warning before a different form submission. Credential/revocation/email action forms are not snapshotted. No JS is necessary for POST. Avatar upload, external binding UI, full notification channel/type controls and final browser/DB acceptance remain open. No new route or migration.

### R05.4 — canonical settings routes and notification types (222, 228)
- The three legacy security/notification GETs and legacy recommendation GET authenticate and redirect to the appropriate canonical settings tab. Legacy hidden-list cursor is validated and preserved; existing POST paths and credential/CSRF/origin checks are unchanged. Session revocation and preference saves return directly to the applicable tab. Recommendation preview stays on Recommendations; hidden books and restoration stay in Exclusions.
- E-08's existing actor-scoped notification kind controls are rendered once, in Settings → Notifications; feed links to the tab and no longer queries or duplicates the preference form. Separate sections for on-site types, external cadence and email channel; failed type lookup shows unavailable without an empty full-replacement form. The existing per-kind store, admin restriction and POST contract remain. Further author-only kind visibility requires a coordinated store/command change; do not filter a full-replacement form client-side. No new delivery claims, migrations or routes.
- Existing screen registry IDs remain; exact canonical tab aliases are checked before shell receipts, with the shared settings sidebar parent. HTTP/browser tests adapted, including negative redirects and preserved settings. Full Rust/PG/browser/CI acceptance remains pending.

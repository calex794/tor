# Линия A — принятая реализация учётных записей и доступа

## Приёмка 31.10.2026

Основная линия принята в `main` через [№291](https://github.com/calex794/tor/pull/291), коммит `6979c8bf9008733df8ec703c88c97fdc59528b24`. Конечная ревизия ветки `d80f67db133d9ba1b00505e48f75789f3162d4c0` прошла [общую проверку](https://github.com/calex794/tor/actions/runs/41107177298) и [правила репозитория](https://github.com/calex794/tor/actions/runs/41107177309).

Список действующих устройств и отзыв другого/своего сеанса приняты через [№296](https://github.com/calex794/tor/pull/296), коммит `b9f0a4196ef57dd73259d0474020adb525ea3be8`. Конечная ревизия `beb0b708c09fed85f3e0b477738ed79ecbedda8c` прошла [PostgreSQL/HTTP/Chromium и остальные проверки](https://github.com/calex794/tor/actions/runs/41110636044), а также [правила репозитория](https://github.com/calex794/tor/actions/runs/41110635939).

**Граница решения владельца:** забытый пароль и реальная отправка восстановительного письма отложены. Код уже существует, но выключен по умолчанию. Описанные ниже испытания одноразового кода относятся к технической основе и тестовой почте; это не готовность реальной доставки и не поручение включать её. Яндекс остаётся заморожен. Сервер не обновлялся.

Source: NEwBOO `17125ef758a791e9630505c14d24f7fe65aed228`, `backend/app/web/routes/account_settings.py`; TOR `lanes/A.md`, `api-v1.md`, `access-authorization-contract.md`. Integration: [PR #291](https://github.com/calex794/tor/pull/291). This file maps implementation and acceptance commands; it does not substitute for exact-head CI evidence.

| Slice | Implementation / acceptance |
| --- | --- |
| A-01 / A-04 / A-10 | `contracts::auth` re-exports the established `paid_delivery::Actor` and positive ID, with server-derived `SessionActor`. Every existing web feature still resolves through one PG session port. No browser role/actor claim is deserialized. |
| A-02 / A-03 | Existing atomic registration and unique normalized email; Argon2id, bounded password jobs, hashed sessions (historically seven days; superseded by AUTH below), Origin/CSRF, explicit account state. Suspension revokes sessions permanently; reactivation does not resurrect cookies. Successful registration/login writes its bounded audit fact in the same transaction. |
| A-05 | `PgAccounts::change_account_role` requires a live administrator session, serializes grant/revoke and audits the change. The last active administrator cannot be revoked. Book/team roles and paid grants remain with their existing owners; global author/admin roles never populate reader entitlement facts. Initial administrator provisioning is an H/operator integration responsibility; there is no public self-grant endpoint. |
| A-06 | Private GET/POST `/me/settings`, GET/PATCH `/api/v1/me`: display name, normalized unique handle, existing adult opt-in and revision CAS. Unknown JSON fields are rejected. Delivery cadence reuses the C-17 table/port from #283 and its separate `/me/notification-settings` form; PATCH does not silently accept `delivery_settings`. Existing RIL privacy consent remains separately explicit and defaults off. No public profile is introduced. |
| A-07 | HTML and JSON password changes share one rotation command. Credential writes lock the account before sessions; login rechecks the verified hash under that same lock. Successful changes atomically create a replacement-session audit event with trusted peer IP, retained under the existing 30-day IP / 90-day event policy. A changed IP alone never blocks password rotation. `/forgot-password` and `/reset-password`: 256-bit secret, digest only in PG, 30-minute DB expiry, credential fingerprint, one-time atomic consumption, all previous sessions revoked, then explicit login. Email lookup/delivery is outside the identical bounded request-response path. |
| A-08 | Frozen by product decision. No Yandex/OAuth implementation or required acceptance. |
| A-09 | Existing PG identity and verified-peer attempt limits, bounded Argon2 workers; reset uses the same independent limits. Nginx real IP is trusted only when explicitly configured and the peer is loopback; forwarded claims are ignored. No email/token/IP metric labels. |
| A-11 | Активная часть принята по PostgreSQL/HTTP/Chromium в №291 и №296; BR-021 закрыта. S002 — поведение сверено; S004 остаётся частичным из-за отдельно отложенного восстановления забытого пароля. Точные ревизии и проверки приведены выше. |


## Приёмка AUTH 27.11.2026 — действующий контракт

Объединённый [PR #1326](https://github.com/calex794/tor/pull/1326) принят в
`main` коммитом `ea10b710aec187d863324456772ce9589d933361`.
Серия AUTH-02–08 заменяет прежний семидневный контракт A-03; историческая
приёмка №291/296 остаётся действительной для своего исходного объёма.
Промежуточные PR #1295, #1298, #1299 и #1303 закрыты как включённые в
объединённую реализацию, а не приняты независимо.

| Область | Действующий контракт |
| --- | --- |
| Срок сессии | 30 суток при входе, регистрации и ротации пароля; продление при успешной разрешённой активности не чаще одного раза в сутки. Фактический срок бездействия составляет 29–30 суток. |
| Активность | Успешная пользовательская навигация верхнего уровня same-origin и предусмотренные успешные операции сохранения позиции/завершения чтения; не фоновые запросы, polling, выдача S3-grant, отчёты или отклонённые команды. |
| Авторитет и хранение | PostgreSQL, непрозрачный 256-битный токен и SHA-256 digest; отзыв, истечение и неактивный аккаунт исключают продление. Прежние живые семидневные сессии могут перейти на новый срок без повторного входа. |
| Владелец | До 50 действующих сеансов, текущий первым, время окончания UTC, отзыв отдельного сеанса или всех остальных с подтверждением пароля; массовый отзыв не ограничен 50 строками интерфейса. |
| Администратор | Отзыв конкретного или всех сеансов другого аккаунта по живому полномочию и свежей проверке пароля; атомарный аудит. Без передачи браузером доверенного actor ID. |
| История | До 50 событий за 90 дней, включая собственный отзыв и проекцию административного аудита; без раскрытия токенов, IP или идентификатора администратора владельцу. |
| Критические операции | Обычное продление сессии не создаёт и не продлевает отдельный одноразовый proof для возвратов, внутренних выплат, передачи книги, долей и изменения S3-подключения. |
| Обычный выпуск | Сохранение действующих сессий при неизменной PostgreSQL, включая откат на предыдущую версию. |
| Восстановление | При потенциальной потере событий безопасности — изоляция, сверка состояния и, если непрерывность отзыва не доказана, явная инвалидизация восстановленных живых сеансов до публикации. |

Доказательства приёмки (точные ревизии и журналы):
- [Финальный Integration CI #1326](https://github.com/calex794/tor/actions/runs/45907661025) — 23/23; [FND-06](https://github.com/calex794/tor/actions/runs/45907660914) — пять этапов на двух разных бинарниках.
- [Post-merge Integration CI](https://github.com/calex794/tor/actions/runs/45910686836) — 23/23; [FND-06](https://github.com/calex794/tor/actions/runs/45910686661) — SUCCESS. Проверка правил старого SHA была отклонена после продвижения main; на следующем SHA правила и Integration CI прошли.
- [Integration CI актуального на момент записи main](https://github.com/calex794/tor/actions/runs/45914571294) (`9b3e108a81701e5175b121c48a80ed20d087bae5`) — 23/23; [Repository rules](https://github.com/calex794/tor/actions/runs/45914571268) — SUCCESS.
- AUTH-07: в PostgreSQL Foundation на последней ревизии 100 000 записей, пул 3, 6 работников, 432/432 операций, 0 ошибок; P95 2.730 / 19.180 / 15.865 мс (авторизация / первое продление / свежая сессия). Это измерение изолированной PG-фикстуры, не доказательство производственной пропускной способности.
- AUTH-08: в PostgreSQL Foundation получены `AUTH08B_STALE_BACKUP_REVOCATION_GAP_REPRODUCED`, `AUTH08C_WRONG_TARGET_REFUSED`, `AUTH08C_INVALIDATION_ROLLBACK_OK`, `AUTH08B_STALE_RESTORE_SESSION_INVALIDATION_OK`, `AUTH08_PG18_RESTORED_SESSIONS_OK`. Это CI логического восстановления, а не независимая эксплуатационная DR-приёмка.
- [AUTH-UI-01 #1315](https://github.com/calex794/tor/pull/1315) принят: единое окно входа/регистрации с резервным переходом без JavaScript. В reader-browser последнего CI подтверждён `TOR_AUTH_DIALOG_BROWSER_OK`. Строгий CSP платного контента не ослабляется. На момент этой исторической приёмки поддержка окна на строгом paywall и уникальный логин оставались отдельными задачами; их дальнейший статус приведён в следующем разделе.

**Границы:** максимальный абсолютный срок сессии и отдельный TTL
администратора не утверждены. Инвалидизация при Recovery не заменяет сверку
потерянных изменений пароля, ролей, закрытия аккаунта и reset-proof.
Независимый восстановленный сервер, рабочая нагрузка с реальными читателями,
внешняя доставка почты и производственное развёртывание этими испытаниями не
подтверждены. Не изменять настройки восстановления пароля или внешней
доставки на основании этой записи; их актуальное состояние определяется
отдельной линией MAIL и операторской конфигурацией.

См. [AUTH-02](auth-02a-rolling-sessions.md), [AUTH-05c](auth-05c-integration.md),
[AUTH-06](auth-06b-s3-step-up.md), [AUTH-07](auth-07a-session-load.md),
[AUTH-08](auth-08a-session-continuity.md) и
[порядок независимого восстановления](../infra/i11-independent-dr-acceptance.md).

## Приёмка AUTH-UI-02/03 и AUTH-PROFILE — 29.11.2026

Этот раздел уточняет исторические записи A-02, A-03, A-06 и A-09 выше,
не изменяя принятый контракт AUTH-02–08 о 30-дневных сеансах.

| Область | Принятый контракт и реализация |
| --- | --- |
| AUTH-UI-02 | [#1339](https://github.com/calex794/tor/pull/1339), `f2a10bcf8eb87f7f93971f78e581a79b8930959f`: стабильный валидный CSRF cookie для запросов окна входа в нескольких вкладках; отмена устаревших запросов при закрытии. Обычная серверная форма и проверки POST сохранены. [Post-merge CI](https://github.com/calex794/tor/actions/runs/46011870783) — SUCCESS. |
| AUTH-PROFILE-02 | [#1355](https://github.com/calex794/tor/pull/1355), `dc06e4f6418e51692fb595030f4d347935e273de`: два обязательных поля регистрации — почта и пароль; сервер генерирует нейтральное публичное имя. Уникальный логин назначается отдельно в настройках. |
| AUTH-PROFILE-03/04 | [#1365](https://github.com/calex794/tor/pull/1365), `9d46b9717a469e308798fbed94e7fe2cb343783c`: приватность почты в публичных именах и системных уведомлениях, однократное назначение постоянного нормализованного handle через обычные настройки, стабильный адрес профиля и переходы из уведомлений о дружбе. Очистка физических исторических снимков, архивов и журналов — отдельная задача. |
| AUTH-UI-03 | [#1371](https://github.com/calex794/tor/pull/1371), `8d6ea589b6ca67c178ad956f1563a1adeaed47ab`: вход по почте или назначенному handle с единой формой, без учёта регистра handle. Отображаемое имя не является логином. Поддержка старых аккаунтов без handle, окна входа на защищённой странице и сохранения исходного URL. |
| A-09 — защита входа | Отдельный внутренний лимит 8 попыток / 600 секунд на аккаунт независимо от предъявленного логина или почты; действующие публичные ограничения предъявленного идентификатора и проверенного IP сохраняются. Исчерпанный внутренний лимит даёт общий отказ в учётных данных, не отдельный публичный 429. Успешная выдача сессии проверяет привязку и пароль под блокировкой аккаунта и атомарно сбрасывает соответствующие счётчики. |

Доказательства объединённой приёмки AUTH-UI-03:
[Integration CI](https://github.com/calex794/tor/actions/runs/46198885671) и
[Repository rules](https://github.com/calex794/tor/actions/runs/46198885686)
на точном head `fd189ee1900d7bb1e2485ef0f42d6b4df1cbd76e`;
[Post-merge Integration CI](https://github.com/calex794/tor/actions/runs/46210648990)
23/23 с первой попытки и
[Post-merge Repository rules](https://github.com/calex794/tor/actions/runs/46210648966)
SUCCESS на `8d6ea589b6ca67c178ad956f1563a1adeaed47ab`.
#1345 включён в main, #1378 закрыт как заменённый с сохранённой историей.
Подробности и границы доказательства — в
[архитектурном контракте входа](../architecture/auth-ui-03b-login-admission.md).

**Оставшиеся границы:** отдельные линии MAIL, AUTH-PROFILE и AUTH-READ
определяют готовность внешнего восстановления пароля, подтверждения
владения почтой, исправления исторических данных и режима чтения для гостей.
Историческая запись об отложенном восстановлении пароля не является
новым продуктовым запретом на уже согласованную работу MAIL; она описывает
состояние на дату первоначальной приёмки. Не включать устаревший локальный
почтовый адаптер как обход общей почтовой политики. Никакая из перечисленных
проверок не подтверждает реальную отправку писем или выпуск на VPS.

## Acceptance

The existing automatic `TOR integration CI` and manual PostgreSQL/browser workflows run the same new commands; no existing checks are removed:

- `cargo test -p tor-accounts --test credentials_pg -- --ignored --test-threads=1`: parallel rotations and stale verified login.
- `cargo test -p tor-accounts --test slices_pg -- --ignored --test-threads=1`: revision races, handle conflicts with rollback, adult flag versus grants, reset expiry/replay/parallel consumption/credential binding, role grant/revoke/audit/session denial.
- `cargo test -p tor-web --test password_change_http_pg a_07_ -- --ignored --test-threads=1`.
- `cargo test -p tor-web --test account_settings_http_pg -- --ignored --test-threads=1`: two actors, guest, unknown actor fields, Origin/CSRF, stale settings and shared JSON password rotation.
- `cargo test -p tor-accounts --test access_audit_pg -- --ignored --test-threads=1` and `cargo test -p tor-web --test account_access_audit_pg -- --ignored --test-threads=1`.
- `cargo test -p tor-reading --test notification_preferences_pg -- --ignored --test-threads=1`.
- `node tools/account_line_browser.cjs`: real server + PG + Chromium, two accounts, mobile/desktop settings, preference persistence, identical known/unknown reset response, private test-MTA capture, fragment removal, one-time reset and other-session rejection. Test mailbox accepts only `@example.invalid`; mail contents are not uploaded as artifacts.
- Existing Rust fmt/test/Clippy, schema/upgrade, ACL/paid-reader, browser and disaster-recovery suites remain required.

## Delivery and operating boundary

The historical A-07 loopback MTA acceptance above is not a production
delivery procedure. The canonical recovery integration
[MAIL-RESET-04 / #1391](https://github.com/calex794/tor/pull/1391)
is now in main at `477347cfdc32e85aa657df78dcd506d296440de1`.
Its exact branch head `40fa7c12b7d7964589c7178c58de33ae3308e60d`
passed [Integration CI](https://github.com/calex794/tor/actions/runs/46252218000)
23/23, [Repository rules](https://github.com/calex794/tor/actions/runs/46252217918)
and [dependency security](https://github.com/calex794/tor/actions/runs/46252217921).
The [post-merge integration](https://github.com/calex794/tor/actions/runs/46254265310)
was pending at the time of this record; merge is not a claim of operational rollout.

Recovery and live dispatch remain off by default. The current production
design uses the shared durable mail queue and managed Postbox worker, not
the historical local sendmail adapter. Follow the
[mail contract](../contracts/mail-v1.md) and
[dispatch contract](../contracts/mail-dispatch-v1.md) for all activation
requirements. Queue ingress requires both reset flags and a valid quota
key; the managed worker additionally requires its own opt-in, authenticated
PostgreSQL, a valid profile key, configured HTTPS origin and system DNS.
The worker always starts stopped, including on restored enabled state.
Live dispatch requires separate current administrator review and password-bound
activation; the one-shot operator test does not authorize ordinary dispatch.
Do not enable the loopback test adapter or bypass the shared admission
and cost controls.

Account-owned source references and idempotent handoff protect the bounded
pre-charge recovery path. The exact source, credential fingerprint, recipient,
quota, suppression, lease and activation are revalidated before the common
single-use send. No automatic replay or refund after charge; ambiguous
SMTP results are not proof of delivery. The 256-bit reset proof is stored
as a digest, expires after 30 minutes and is atomically consumed with
credential rotation and session revocation. Links carry the secret in a
fragment, cleared before form submission. Password changes remain available
without mail configuration. External notification cadence is a saved
preference, not sender consent. Mailbox ownership verification, other
product mail sources, live provider delivery, independent operational
acceptance and deployment retain their own gates.

Account-owned cleanup runs bounded batches every five minutes: IP cleared after 30 days, login events after 90 days, expired reset proofs after two days, attempt counters after one day. Outage backlogs drain on restart. Production retention/privacy policy and initial administrator provisioning still require operator review. No VPS deployment is authorized or performed by this PR.

## A-03 — владельцу видны и подконтрольны собственные сеансы (дополнительный пользовательский сценарий)

[Принятый PR №296](https://github.com/calex794/tor/pull/296): `GET /me/security/sessions` выводит максимум 50 действующих сеансов с временем входа UTC, семейством браузера и отметкой текущего устройства. В интерфейсе **нет** IP, хешей токенов, полного User-Agent или ложной «последней активности». Только владелец видит свои сеансы.

`POST /me/security/sessions` принимает проверенный формат UUID, действующий серверный сеанс и Origin/CSRF; PostgreSQL отзывает только принадлежащий владельцу сеанс, если действующий инициирующий сеанс всё ещё активен. Чужие/несуществующие ID дают одинаковый 404. Самоотзыв очищает cookie и требует новый вход. Нельзя менять другого пользователя и нельзя обойти защиту чужим UUID.

Проверка: `cargo test -p tor-web --test account_sessions_http_pg a_03_ -- --ignored --test-threads=1` на отдельной PG18; `node tools/account_line_browser.cjs` теперь проверяет завершение второй сессии реальным Chromium. Новые маршруты включены в RIL/ACL. Никакой GeoIP или автоматической блокировки по стране: на это нужны отдельные измерения и политика ложных срабатываний.

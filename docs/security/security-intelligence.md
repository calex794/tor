# TOR SECURITY INTELLIGENCE · I-07 / S062

Локальный инструмент для оператора. Приложение, PostgreSQL, политики Nginx и
режимы ADMISSION остаются прежними. Библиотека отделена от CLI. Исходные форматы
описаны в [инструкции антибота](reputation-admission-log.md).

## Сборка и совместимость

```sh
cargo build -p tor-security --release --locked
cargo test -p tor-security --locked
python3 tools/compare_security_reports.py target/release/tor-security --rows 1000000 --stress
target/release/tor-security legacy --minutes 15
target/release/tor-security legacy --edge --minutes 60 --previous /var/log/nginx/tor-edge.log.1.gz
target/release/tor-security verify-db --db /var/lib/tor-security-geo/ipinfo_lite.mmdb
target/release/tor-security lookup 192.0.2.1
```

Команда без подкоманды также поддерживает аргументы Python. В режиме legacy
действуют границы 1–1440 минут. Допускаются до 32 разных файлов в порядке от
старого к новому. Передавайте только непересекающиеся ротации. Время Nginx
должно соответствовать RFC 3339 со смещением. Для воспроизведения укажите
`--at 2026-12-21T12:00:00Z`. Обе границы входят в окно. Пустая минута не
доказывает отсутствие запросов. Лимит записи вместе с переводом строки составляет
1024 байта. Оборванная, слишком длинная и некорректная запись учитывается как
одна ошибка. Повреждение gzip прерывает весь отчёт. Код 1 означает ошибочные
записи или наличие запрета EDGE со следами upstream. Код 2 означает ошибку
команды, чтения либо записи.

Форматы `tor.nginx_security_window.v1` и `tor.edge_window.v1` сохраняют старые
счётчики, границы, разбиение UTC и пределы 4096 подсетей и 4096 различных
задержек на распределение. При превышении показывается потеря полноты рейтинга
или недоступность p95. SECURITY legacy показывает подсети, полные адреса только
с явным `--show-full-ip`. Оба варианта с адресами предназначены только для
оператора. EDGE исключает адреса. В Git и CI допустимы только синтетические
входы. Python остаётся независимым эталоном. Сравнение проверяет все поля
распарсенного JSON и код выхода. Для измерения Linux VmHWM опрашивается каждые
2 мс, короткий процесс может завершиться между замерами.

## География и оценка активности

Источник — [IPinfo Lite](https://ipinfo.io/developers/ipinfo-lite-database),
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). Версия —
build_epoch MMDB. Поля country_code, country, continent_code, continent, asn,
as_name берутся из локальной базы, для оператора as_name выводится как
organization. Отсутствие результата не является ошибкой поведения. База должна
покрывать IPv4 и IPv6. При установке обязательна полная проверка дерева
`verify-db`, при чтении проверяются формат и две контрольные записи.
Верхняя граница размера базы — 96 МиБ. Объём на диске зависит от выпуска базы.

Справочник [ASN](../../ops/security/asn-classification.json) содержит оценки
для сетей, а не для отдельных абонентов. Целочисленные ключи записываются без
AS. Неизвестный ASN даёт UNKNOWN. Можно передать локальный файл `--asn-map`.
Политика поведения v2 снижает порог SCANNER до 3
попаданий в ловушки при доле от 25%. Сохранено условие: не менее 40 разных путей, пик от
30 запросов в минуту и 90% ответов 404. Дополнительное условие: минимум
10 запросов, 3 попадания в ловушки и не менее 80% ответов 404.
Любое попадание в ловушку, не удовлетворяющее условиям SCANNER, относится
к SCANNER_CANDIDATE. Не менее 20 запросов и 80% ответов 404 без ловушек
и без подтвержденной роли либо автоматизации — ERROR_HEAVY, не SCANNER.
Для AUTOMATION нужны минимум 10 внешних сигналов и доля от 50%.
Проверенный читатель или робот требует независимого подтверждения.
Категории описывают наблюдаемое поведение источника, не отдельную атаку.
Они не меняют правила Nginx и не используются для блокировки.
Ни один из этих журналов не удостоверяет личность. Общий IP может обслуживать
разных людей. Библиотека не выдаёт разрешений и не изменяет лимиты.


## SECURITY REPORT — локальные агрегаты

```sh
tor-security report --minutes 15
tor-security report --hours 1
tor-security report --hours 24 --json
tor-security report --days 7 --previous /var/log/nginx/tor-security.log.1.gz
tor-security edge --hours 24 --json
tor-security lookup 192.0.2.1 --file /var/log/nginx/tor-security.log --hours 24
tor-security history --file summary.txt --section https
tor-security history --file summary.txt --section general --ip 192.0.2.1
```

Команды `report` и `edge` поддерживают окна от минуты до семи суток.
В терминале выводится краткая сводка. Перенаправление вывода и флаг
`--json` дают полный JSON. Остальные команды сохраняют машинный формат.
По умолчанию report и edge автоматически читают текущий журнал и до 31
номерной ротации (обычной или gzip) от старых к новым. При наличии обеих
версий одной ротации команда завершается ошибкой. Явные --file/--previous
сохраняют режим воспроизведения только указанных файлов; для поиска ротаций
рядом с пользовательским --file используйте --auto-rotate без --previous.
Фильтрация по времени выполняется по содержимому записей, а не имени файла.
Краткий вывод показывает окно UTC, число файлов и предупреждение при
отсутствии наблюдения до начала окна. Это не гарантия полноты.
Смотрите число входных файлов, пропуски и границы в `coverage`.
SECURITY и EDGE могут пересекаться. Их суммы складывать нельзя.

В `tor.security_intelligence.v1` входят поминутная нагрузка, задержки,
страны, континенты, ASN, типы сетей и активность. `top_asns` перечисляет
ключи десяти наиболее активных известных ASN из `by_asn`. Доли запросов
считаются от всего окна, включая UNKNOWN. При пустом окне доля равна
null. Счётчик `scanner_source_requests` включает все запросы от источников
с признаками сканирования. Один такой IP может обслуживать разных посетителей.
Принадлежность к сети и география не влияют на классификацию поведения.

Адреса IPv4-mapped IPv6 нормализуются. Лимит учёта составляет 4096 источников
и 4096 реальных ASN. При переполнении число уникальных источников становится
null. Поле `untracked_source_requests` показывает объём запросов без профиля.
Их география по-прежнему учитывается, поведение маркируется UNKNOWN.
Избыточные ASN объединяются в OTHER. Поле `asn_overflow_requests` показывает
потерю детализации. В публичной сводке отсутствуют IP, сессии и сырые строки.

Команда `lookup` без входных данных даёт только справочные сведения.
С аргументом `--file` она считает обращения выбранного адреса независимо
от лимита профилей. Если задано окно (--hours/--days/--minutes/--at), но
файл не указан, используются стандартные SECURITY журналы с ротациями. В `window_all_sources` указаны итоги всего окна.
Журнал SECURITY сохраняет группу маршрута. Число уникальных путей, подтвержденные роли и признаки автоматизации
в этом формате не заполняются. Пик отдельного источника вычисляется
по точным UTC-минутам внутри окна, независимо от порядка строк.
Мониторинг и local_peer исключены из агрегатных профилей.
В lookup сохраняется прежний охват (исключается monitoring).
SCANNER и SCANNER_CANDIDATE используют trap и статусы HTTP.
Дополнительные категории в by_activity и счетчики
scanner_candidate_source_requests / error_heavy_source_requests в группах
добавляются к схеме v1. scanner_source_requests и
scanner_source_request_percent учитывают только SCANNER, без кандидатов.
Строка ASN текстового отчета показывает также число источников, 404 и trap.
Журнал не подтверждает личность читателя или поискового робота.

### Частота источников

BURST — не менее 120 запросов одного источника в одной календарной
UTC-минуте, при отсутствии более сильной категории или подтвержденной
роли. Это не доказательство автоматизации: один IP может обслуживать
нескольких читателей, а браузер — загружать много ресурсов. Показатели
burst_sources и burst_source_requests в группах независимы от категории.
max_observed_source_rpm — максимум только среди источников с доступным
полным поминутным профилем, не глобальный пик всех запросов.
Лимит — 262144 пар (источник, минута) на отчет. При нехватке нового
слота профиль теряет peak_rpm (null), но сохраняет все остальные счетчики.
source_rate показывает лимит, использованные слоты, число полных и неполных
профилей, максимум среди полных и число источников со всплесками.
Непрофилированные источники по-прежнему учитываются отдельно.
lookup использует те же правила подсчета минут для выбранного адреса.
Сырые IP, минуты отдельных источников и идентификаторы сессий в агрегат
не добавляются. Никаких изменений правил доступа или лимитера.

### Исторические сводки

Команда `history` читает раздел GENERAL либо TOR HTTPS готовой сводки VPS
и проверяет суммы, дубли адресов и формат строк IP BEHAVIOR. Пропущенные
исходным анализатором строки отражаются в `unparsed` и дают код 1.
Ошибочная структура даёт код 2. В `tor.security_history.v1` доля охвата
показывает, сколько запросов описано индивидуальными профилями.
Остальные запросы отнесены к UNKNOWN. Счётчики 404 и признаков проб
охватывают только профили. Здесь доступны число уникальных путей,
пиковая частота и сохранённые признаки автоматизации. `--ip` выводит
профиль или null в `observed`, если адрес отсутствует в выборке.
География относится к версии локальной базы на момент анализа.
Восстановить поминутный ряд и прохождение EDGE из этой сводки нельзя.

### Эффективность EDGE

В разделе `effectiveness` формата `tor.edge_report.v2` каждый запрос
попадает в одну из трёх групп.

- `with_upstream_evidence` означает наличие upstream_status или времени upstream.
  Этого недостаточно для подтверждения выполнения обработчика Rust.
- `perimeter_denied_without_upstream` учитывает allowed=0 и фактический
  REJECTED без upstream. Доля рассчитывается от всего окна.
- `other_without_upstream` охватывает прочие ответы, в том числе локальную
  статику и перенаправления.

Внутри первой группы отдельно показаны попытки прохода при запрете,
заявленные поисковые роботы, кандидаты в сканеры и срабатывания сухого
режима лимитера. Сигнал для проверки — запрет, REJECTED_DRY_RUN либо статус
403, 404, 429 или 444. Совпадение нескольких условий даёт один сигнал.
Есть разбивка по статусам и группам маршрутов. Доля сигналов не измеряет
долю атак. IP в EDGE отсутствуют, связи с отдельными профилями нет.
Команда `legacy --edge` сохраняет старую схему v1.

## SECURITY OPERATIONS — установка отдельно от сайта

Два таймера запускают одноразовые службы. Служба отчётов работает
с отключённой сетью. Служба GeoIP раз в сутки проверяет обновление при
наличии токена. Используется официальный HTTPS endpoint IPinfo Lite.
Секрет передаётся curl через stdin и не включается в argv или сообщения.
Перед заменой выполняется `verify-db`. Отклоняются более ранний выпуск,
другая база с тем же build_epoch и дата сборки более чем на сутки в будущем.
Сравнение учитывает и исправную резервную копию. Последняя проверенная
рабочая база сохраняется перед атомарной заменой активного файла.
При ошибке загрузки или проверки текущий файл остаётся на месте.
Если `ipinfo_lite.mmdb` не открывается, анализатор пробует соседнюю
`ipinfo_lite.previous.mmdb` и отмечает `geo_state=previous`.
Проверка кандидата всегда читает только указанный файл.
Без рабочей базы география помечается `unavailable`. Остальные
счётчики доступны. Проверка структуры не удостоверяет происхождение файла.

Файлы из ops/security предназначены для отдельной установки после приёмки.
Не устанавливать их из ветки PR или автоматически при слиянии.
Нужны непривилегированный пользователь tor-security, чтение двух журналов
и их ротаций, системные curl, flock и coreutils. В примере есть группа
adm. По возможности замените её выделенной группой для двух журналов.
Установите принятый release-бинарник в /usr/local/bin/tor-security,
два скрипта в /usr/local/libexec/tor-security/ с правами 0755, четыре файла
.service и .timer в /etc/systemd/system/. Каталоги состояния создаёт systemd.
Не выдавайте права записи к Nginx, приложению и журналам. Токен IPinfo
хранится только в локальном /etc/tor-security/ipinfo.token с правами 0600
владельца root. systemd передаёт его через LoadCredential.

Перед включением проверьте права, systemd-analyze verify и пробный запуск
на стенде с синтетическими журналами, без токена и с повреждённой MMDB.
Затем подтвердите рабочие ротации. Включение tor-security-report.timer
и при необходимости tor-security-geo.timer выполняется отдельно.

Снимки хранятся в /var/lib/tor-security-reports с правами 0600.
У каждого периода два файла с окончаниями -report.json и -edge.json.

| Префикс | Окно | Обновление по таймеру | Числовые ротации |
| --- | --- | --- | --- |
| 15min | 15 минут | Каждые 15 минут | .1 |
| hourly | 1 час | Каждые 15 минут | .1 |
| daily | 24 часа | Раз в час | .1 |
| weekly | 7 суток | Каждые 6 часов | .1–.7 |

Расписание рассчитано на суточную ротацию обоих журналов. Служба
`--scheduled` проверяет общие окна пары SECURITY/EDGE для суток и недели по UTC.
Пропущенные файлы формируются при ближайшем запуске. Ручной вызов
`report.sh BIN LOG_DIR OUTPUT_DIR DB` обновляет все восемь файлов
и проверяет ротации .1–.31. Одновременное наличие обычного файла и .gz
одного номера считается ошибкой. Ротация во время чтения может привести
к неполному окну. Границы снимков проверяйте в `coverage`.

Каждый файл заменяется отдельным атомарным переименованием. Код 1
публикует непустой диагностический отчёт и отмечает предупреждение.
При коде 2 или пустом выводе предыдущий файл сохраняется. Проверяйте
статус службы и свежесть снимков. Заданы ограничения в 256 МиБ на службу,
10 минут для обновления и 15 минут для отчётов. Перед эксплуатацией нужны
измерения на VPS, проверенный полный IPinfo Lite и сравнение с Python на
рабочих журналах. Лимиты EDGE и ADMISSION остаются прежними.

## Привязка к обычному выпуску TOR

В GitHub Actions добавьте необязательный repository secret `IPINFO_TOKEN`.
Только ручное обновление сайта из main передаёт этот секрет. Подготовка,
экспорт и обслуживание исторического выпуска его не получают.

Для уже настроенного V2 отдельный bootstrap SECURITY больше не нужен.
При обычной активации нового подписанного выпуска V2 фиксированный
приёмник `/usr/local/sbin/tor-security-install` и его узкое правило sudoers
устанавливаются из уже проверенного `go-live-postgres-vps.sh`. Сборщик
включает обе части в существующий подписанный файл без изменения формата V2.
Правило разрешает только запуск этого приёмника без аргументов, с отключённой
записью stdin/stdout sudo. Приёмник и правило проверяются на владельца, режим,
тип, ссылки и точное содержимое. Неизвестные/отличающиеся файлы не перезаписываются.
Повторная установка с теми же файлами не изменяет их. Ни загрузки кода на VPS
из сети, ни исполнения файлов из доступного tor-deploy каталога нет.
Подготовка, экспорт, v1 и восстановление не устанавливают приёмник.
При конфликте или ошибке сайт остаётся активным, выводится
`TOR_SECURITY_RECEIVER_SETUP_INCOMPLETE`; оператор проверяет причину.
Старый `ops/security/bootstrap-release.sh APPROVED_SHA` остаётся только
ручным способом для исторических выпусков/v1 или явного обслуживания
доверенного приёмника. Не запускать его из PR.

После проверки здоровья уже обновлённого сайта workflow отдельно собирает
`tor-security` и подписывает комплект тем же доверенным ключом, в отдельном
namespace `tor-security-release-v1`. Приёмник проверяет подпись до чтения
архива, точный набор и размеры файлов и SHA текущего активного сайта под
существующей блокировкой выпуска. Токен идёт по проверенному SSH только
через stdin и не входит в архив, артефакты, аргументы команд или окружение
VPS. Пустой токен сохраняет существующую локальную настройку. Активная база
и резервная копия не удаляются при выпуске. Установка файлов аналитики
атомарна пофайлово, не является общей транзакцией с сайтом; при сбое
проверить таймеры и повторить обычное обновление после устранения причины.

После установки проверяются unit-файлы, включаются таймеры, запускается
первое обновление базы при наличии токена и ставится в очередь отчёт.
Неудачная загрузка базы оставляет существующие файлы и ежедневный retry.
Ошибки установки аналитики не откатывают и не блокируют сайт.
Маркеры TOR_SECURITY_* отделены от TOR_DEPLOYED_OK. Если приёмник
не подготовился или используется исторический выпуск, workflow предупреждает
TOR_SECURITY_BOOTSTRAP_REQUIRED, не передавая токен. Для V2 с новым подписанным
сценарием нормальный путь — одно обновление, без отдельной команды root.
После первого выпуска root проверяет:

```sh
systemctl list-timers tor-security-*
journalctl -u tor-security-geo.service -n 20 --no-pager
journalctl -u tor-security-report.service -n 20 --no-pager
tor-security verify-db --db /var/lib/tor-security-geo/ipinfo_lite.mmdb
ls -l /var/lib/tor-security-reports
```

Успешная постановка отчёта в очередь не подтверждает, что журналы доступны
службе: проверить действительные права и ротации на VPS. Не расширять права
на журналы автоматически; имеющийся пример использует supplementary adm.


## SECURITY OPERATIONS-02 — managed v2 production logs

The signed managed Nginx proxy include writes both `tor-edge.log` (address-free)
and `tor-security.log` (private direct peer, bounded method/route/status/latency,
no raw path, query, user agent, cookie or authorization). Scanner signatures
are recorded as `trap`. Both logs describe the public proxy location, including
EDGE rejections; local diagnostics, redirects and local fallback locations may
be outside this scope. Never add their request totals together.

The confirmed server-side uptime monitor at 45.144.30.90 is labelled
`monitoring` only for GET/HEAD to the exact original URI / or /catalog,
without query strings. The direct socket peer is used, not forwarded headers.
Other requests from that address are classified normally. This is not a
rate-limit exemption, admission bypass or authentication policy. The address
is an operator-reviewed deployment setting in the generated EDGE map; review
it if the monitor changes. No change to reader or book popularity event
collection is implied. Aggregate SECURITY reports count monitoring separately
(`monitoring_requests` and `non_monitoring_requests`); source, geography,
network and behavior profiles and their percentage denominators exclude those
monitoring records only. EDGE retains a separate `monitoring` class. Failed
monitor checks still count in global HTTP/latency/limiter totals. Old rotations
without this label retain their original classification.

After a successful signed v2 activation the existing signed go-live script
sets only the two fixed log files and their numeric rotations to group adm
and mode 0640, preserving the root/www-data owner. It refuses unsafe types,
links, ownership or writable directories; it never broadens the directory
or grants write access to the report service. The distribution's ordinary
Nginx wildcard logrotate policy should cover both logs; a read-only debug
check reports TOR_SECURITY_LOG_ROTATION_COVERED or
TOR_SECURITY_LOG_ROTATION_REVIEW. Do not install a duplicate logrotate rule.
The disposable VM exercises actual rotation, read-only service access and
both live-format reports. A log-operations failure is reported separately
and must not roll back a healthy website. No new root helper or archive format
is needed for already provisioned v2 and security companion receivers.

Before accepting the production rollout check the two files, actual rotation
policy, timer/service status and both report snapshots. IPinfo still requires
a valid bare IPINFO_TOKEN and successful local MMDB verification.

### Классификация локального мониторинга

Новые EDGE и SECURITY записи отмечают TOR-AvailabilityBot/1.0 только при
совпадении прямого адреса клиента с локальным адресом соединения, точном UA,
GET/HEAD и исходном URI без параметров: `/`, `/catalog`, `/reader/<id>`,
`/books/<id>`. Это не разрешение и не исключение из лимитов. При NAT или
внешнем прокси адреса могут не совпасть; такой трафик остаётся обычным.
Исторические записи не переклассифицируются: исходный UA и URI в них отсутствуют.

## SEC-OBS-03B — единая текстовая сводка

В терминале `tor-security report --hours 24` читает оба стандартных журнала
с одинаковой границей окна. `--text` принудительно включает текст при pipe;
`--json` сохраняет независимую схему SECURITY для планового сборщика.
`--file SECURITY --edge-file EDGE --text` задаёт два входа для воспроизведения;
`--auto-rotate` включает их ротации. При расхождении наблюдаемых агрегатов
код выхода 1, при невозможности прочитать EDGE — 2 с отдельным SECURITY-отчётом.
Суммы двух журналов не складываются, совпадение не доказывает полноту.

EDGE отдельно помечает заявленные ИИ-агенты (`ai_crawler_claimed`),
общие/поисковые краулеры (`crawler_claimed`) и разрешённые обычные запросы
с прямого локального адреса (`local_peer`). Заявления UA не подтверждают
личность, не дают допуск или исключение из лимита. SECURITY помечает
`local_peer` отдельно; группа маршрута сохраняется в EDGE. Поле
`non_monitoring_requests` по-прежнему включает всё кроме мониторинга;
`profile_requests` исключает также `local_peer` и задаёт знаменатель долей
географии и поведения. IP — адреса, а не число людей; NAT, прокси и старые
записи не позволяют считать остальные источники точно внешними.

Обновлять анализатор и EDGE согласованно: старый бинарник не распознаёт
новые категории, поэтому до установки нового companion отчёты могут
отмечать строки как некорректные. После обновления можно пересчитать их
из сохранённых журналов; при откате сохранять совместимый анализатор.

### Reviewed ASN estimates

The [local ASN reference](asn-classification.md) documents additional network
estimates. ORGANIZATION is a separate category for dedicated business,
research and public institution networks; it does not identify a user or
prove scanning. The lookup is still offline and independent of behavior.

### Distributed probe correlation (SEC-CLASS-04)

The SECURITY report adds `distributed_probes` without changing the existing
schema name or EDGE behavior. A signal is at least 3 trap events from at
least 3 distinct observed IP addresses in one fixed five-minute UTC bucket.
Counts describe co-occurrence, not a confirmed botnet, common operator,
unique people, or individual attack. Ordinary 404 responses and marked
monitoring/local_peer events do not contribute. A single address cannot
produce a distributed signal by volume alone. IPv4-mapped IPv6 is canonicalized.

The detector is independent of the source profile budget: at most 65536
distinct address/bucket pairs per report, retaining all trap event totals.
If the limit is reached, the distinct count is a lower bound and the report
explicitly shows untracked events and incomplete windows. The number of
signal windows can then be an underestimate. The top 20 signal windows are
ranked by trap count, distinct observed addresses, then UTC start. For each,
up to 10 known ASN groups are ranked by trap count; unknown ASN events and
omitted groups are explicit. Counts for ASN groups cover admitted addresses
only. The text summary shows at most five windows; JSON carries the top 20.
Neither addresses nor per-address activity are emitted. Fixed bucket boundaries
can split activity; historical aggregate summaries cannot reconstruct it.
Thresholds are provisional reporting heuristics, not access policy.

# MIGRATION-ALLOCATOR-01 — окончательное назначение SQLx версий

## Инварианты I-05/I-08 / FND-01 / I-15

- Опубликованные SQLx filenames, descriptions, versions и bytes immutable.
  SQLx runner, checksum semantics, DDL, роли и production не меняются.
- PR может использовать временные числа. После объединения с текущим main
  новые файлы получают последовательные версии max(main)+1, +2... в порядке
  их прежних чисел. Последовательность определяется в интеграции, не в build.rs.
- Числа других открытых PR не являются бронью. При новом main повторить
  интеграцию и план. Диагностический сканер из #251 проверяет все открытые PR
  и точные Git blob SHA, но не заменяет проверку установленной истории.
- В merged checkout обязательны frozen, unique version/payload и append-only
  gates. Пропуски между новыми номерами допустимы для совместимости; не
  перенумеровывать безопасные миграции только ради плотности.
- Порядок зависимых SQL операций сохраняется; опциональные явные зависимости
  проверяются `--depends DEPENDENT=PREREQUISITE` (оба пути от корня).
  Не утверждать, что инструмент понимает семантику SQL или сам решает DDL conflicts.

## Рабочий процесс (интегратор I, доверенный локальный checkout)

```sh
git fetch origin main
# В процессе разработки: получить provisional имя для нового SQL (без записи):
python3 tools/allocate_migrations.py next --slug example_feature
# Перед интеграцией: объединить актуальный origin/main с рабочей веткой.
python3 tools/audit_sqlx_history.py scan-open-prs --repo calex794/tor
python3 tools/allocate_migrations.py plan
# Просмотреть mapping old/new, SQL blobs, reference paths и plan_sha256.
# Не публиковать частные CSV, их checksum ledger или connection strings.
python3 tools/allocate_migrations.py commit \
  --accept-plan "$REVIEWED_PLAN_SHA256" \
  --history-csv "$PRIVATE_HISTORY_CSV" --confirm-all-retained-histories
# Команда печатает commit SHA. Проверить git show/diff, parent и текущий main.
# Никогда не выполнять fast-forward прямо в main.
git merge --ff-only "$ALLOCATION_COMMIT"
python3 tools/allocate_migrations.py check
```

Команда plan не пишет Git objects/refs, файлы или БД. Команда commit требует
тот же точный plan digest и сверяет remote main до/после; создаёт Git commit
через временный index. Не двигает ветку, не делает push, force или merge.
Интегратор делает обычный fast-forward только в свою рабочую ветку.
Перед PR merge необходимы актуальный main и exact-head CI. Если main успел
измениться после проверки, новая проверка append-only и повторная интеграция
обязательны. Никакой privileged workflow, выполняющий код из недоверенного PR.

## Условия и остановки

- Сначала объединить точный base в candidate; одинаковое имя с разным SQL
  в base и candidate требует отдельного разрешения обычного Git-конфликта.
  Разные новые имена с одним опубликованным числом можно распределить.
  Два новых файла с одним provisional числом не задают надёжный порядок:
  уточнить его до запуска. Повтор одного SQL blob под разными версиями — отказ.
- Ранее принятые paths и blobs обязаны сохраниться. Payload каждого нового
  SQL файла также сохраняется byte-for-byte; ни один SQL не редактируется.
- Автоматически обновляются exact filenames и уникальные bare 12-digit
  версии в изменённых текстовых файлах. Одна замена на основе исходного
  текста, без cascading. Если bare version совпадает с опубликованной,
  нужна ручная сверка или однозначная ссылка через полное имя. Не менять
  исторические ссылки base. Неподдерживаемые файлы, SQL references, числа
  в именах иных новых файлов и неоднозначные ссылки блокируют план.
  Git grep не интерпретирует динамически вычисленные номера или binary
  payload; проверить generated fixtures, составные числа и все зависимости
  при review/CI. План показывает paths и digest; это не автоматическое
  утверждение смысловой корректности замены любого числа в тексте.
- При любом renumber требуются свежие private CSV из **всех** retained,
  standby и restore-capable сред и подтверждение полноты оператором.
  Читаются только локальные private файлы (вне checkout), каждый сверяется
  с опубликованными версиями/description/SHA-384. Unknown, failed, drift,
  older pending, duplicate checksums блокируют commit. Это не доказательство
  свежести/полноты внешних CSV: оператор отвечает за список сред.
  Не подключать БД из CI. Для аудита использовать отдельную read-only
  команду из `tools/audit_sqlx_history.py inventory --help`.
- Сначала проверить fresh PG18, upgrade retained fixture и повторный run.
  Для изменения финансов/ACL — обязательные точные PG/HTTP регрессии.
  Никаких исключений по результатам одного зелёного clean install.

## Статус внедрения

Код I-15 из #251 используется только как read-only источник аудита. Это
не слияние старого HOLD, не согласование #235/#236 и не принятие их SQL.
Новый allocator не запускает deployment и не меняет ни одну существующую
миграцию. Финальная автоматизация выполняется локальным интегратором
одной командой после review; автономная очередь с write-доступом
в GitHub отдельно не включена.

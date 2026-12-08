# AUTH-READ-05 — подготовка эксплуатационного допуска

Статус: подготовка; документ не является разрешением на активацию.
Не менять VPS, production-политику, существующие SEO книг и источники
контента в рамках этого пакета.

## Два разных допуска

1. **SEO глав**: проверенный полный анонимный SSR и sitemap для уже
   разрешённого чтения; не меняет право получить текст.
2. **Ограничение гостевого чтения**: отдельный переход open → login_preview.
   В исходном состоянии его блокируют не только CHECK
   books_guest_read_rollout_closed, но также команда B и интерфейс H.
   Снятие только CHECK не включает безопасное управление авторами.
   Нужна отдельно проверенная активация всех трёх уровней.

## Предварительная приёмка

- Точная версия main и CI: все HTTP/PG/MinIO и реальный Chromium, включая
  открытый текст, фрагмент, вход/выход, no-JS, paid и сохранённые версии.
  Матрица 300 FREE / 200 PAID в изолированной базе уже прошла.
- Каталог 100k: проверить реальные маркеры AUTH_READ_SEO_LOAD_PASS и
  DROP04D_LOAD_PASS на main. На PR #1617 с 25k глав индекс 935 мс,
  p95 карты 407 мс, совместная операция 939 мс, устаревшие/разреженные
  записи 934/913 мс, девять реальных доставок. Это не production SLO.
  При приближении к четырёхсекундному бюджету индекса оптимизировать
  запрос до допуска; не повышать лимит ради зелёного CI.
- Измерить реальные поставщика, egress, конкуренцию с пулом чтения и
  время полного обхода. При одном обновлении в секунду обход 100k
  записей с истёкшими доказательствами занимает минимум ~27,8 ч
  без учёта I/O. Трёхдневный цикл обновления требует измеренного запаса.
- Согласовать поколение рендерера с exact SHA, не менять его на каждом
  рестарте. При несовместимом изменении алгоритма назначить новое
  поколение и прогреть отдельно; не переиспользовать старые доказательства.
- Проверить private origin/CDN и отсутствие публичного полнотекстового
  кеша; старые bearer URL должны перестать выдавать доступ после
  максимального срока их жизни (до 90 с). Ранее скачанные копии не отозвать.
- Проверить реальные Nginx/HTTPS robots, canonical, no-store, отсутствие
  конфликтующего X-Robots-Tag. Проверить восстановление PG/S3/ключей
  и запрет запуска несовместимого бинарника.

## Этапы после отдельного решения

| Этап | Изменение | Условие перехода |
| --- | --- | --- |
| 0 | Развернуть проверенный main с существующими флагами | Все книги open, CHECK на месте, все читатели и фоновые процессы совместимы |
| 1 | Подготовка: public mode, reviewed generation, worker=1, chapter HTTP=0 | Живой worker, подтверждённые receipts, измеренный запас по ресурсам |
| 2 | HTTP-ready=1 для глав; существующий book SEO ready=1 | Открытый SSR и XML совпадают, закрытый текст/ошибки noindex, no-store |
| 3 | Отдельный release guard для login_preview и обратного перехода | Только совместимые бинарники, private origin, отработанные восстановление и аварийная остановка |
| 4 | Проверенная миграция и включение owner CAS/интерфейса на согласованной книге | Аудит изменений, N=0/10/30/10, нет утечек; только затем расширять |

Имена параметров: TOR_SEO_MODE, TOR_SEO_HTTP_READY,
TOR_CHAPTER_SEO_WORKER_ENABLED, TOR_CHAPTER_SEO_HTTP_READY,
TOR_CHAPTER_SEO_RENDER_GENERATION. На единственном VPS публикация глав
требует работающий управляемый worker и TOR_FREE_PACK_READER_ENABLED=1.
Файл окружения остаётся операторским, origin фиксирован unit.

## Остановка и откат

При ошибке SEO сначала убрать chapter HTTP-ready; затем, если нужно,
отключить worker. Не менять book SEO без отдельного основания. Не
переключать PACK в режим, неспособный прочитать уже опубликованные
издания. Не удалять доказательства, исходный контент или права покупки.

После будущего снятия CHECK нельзя автоматически возвращать
неосведомлённый бинарник даже при здоровом /readyz: restricted rows
могут стать публичными. До первого login_preview требуется отдельная
доказуемая проверка совместимости кандидата и rollback-версии либо
fail-closed остановка сервиса. Текущий release guard параметров этого
ещё не обеспечивает. Откат читательской политики — только явным
аудированным действием, не массовым UPDATE и не удалением событий.
При восстановлении проверять реальные ограничения, а не только health.

### Prepared single-book editor profile

TOR_GUEST_READING_PILOT_BOOK_ID=0 (or absent) is the default.
A positive canonical book ID is operator-owned and is admitted only after
the required authenticated verified runtime, both managed workers,
explicit prefix worker, PACK reader and SEO HTTP gates are prepared.
An ineligible book or still-present global rollout CHECK refuses startup.
The exact validated/enforced single-book CHECK matching the configured ID
is also required; a missing or altered scoped fence refuses startup.
Do not set the flag in production yet. It does not lift the CHECK or
certify edge, private origin, legacy URL expiry or installed root
rollback code. The pilot capability only mounts the existing owner CAS
for the selected book; new-book creation still rejects login_preview.
The next activation step must constrain the database itself to the
approved book and serialize changes with the release lock. To return to
open, use the authorized owner CAS while the compatible pilot editor is
available; turning off the flag never silently widens reader access.

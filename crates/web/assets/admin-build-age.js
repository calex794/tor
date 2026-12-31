// Display-only age of the server-rendered build; never fetches release metadata.
document.addEventListener("DOMContentLoaded", function () {
  const age = document.querySelector("[data-testid='admin-build-age'][data-build-age-seconds]");
  const raw = age?.dataset?.buildAgeSeconds;
  if (typeof raw !== "string" || !/^-?\d+$/.test(raw)) return;
  const initial = Number(raw);
  if (!Number.isSafeInteger(initial)) return;
  const started = performance.now();
  const units = [
    [10080, ["неделя", "недели", "недель"]],
    [1440, ["день", "дня", "дней"]],
    [60, ["час", "часа", "часов"]],
    [1, ["минута", "минуты", "минут"]]
  ];
  const render = () => {
    const seconds = initial + Math.max(0, Math.floor((performance.now() - started) / 1000));
    const minutes = Math.floor(seconds / 60);
    let text = "Дата сборки в будущем";
    if (seconds >= 0) {
      let remaining = minutes;
      const parts = [];
      const first = units.findIndex(([size]) => minutes >= size);
      if (first !== -1) {
        for (const [size, forms] of units.slice(first, first + 2)) {
          const count = Math.floor(remaining / size);
          remaining %= size;
          if (!count) continue;
          const form = count % 100 >= 11 && count % 100 <= 14 ? 2 :
            count % 10 === 1 ? 0 : count % 10 >= 2 && count % 10 <= 4 ? 1 : 2;
          parts.push(count + " " + forms[form]);
        }
      }
      text = "С момента сборки: " + (parts.join(" ") || "только что");
    }
    if (age.textContent !== text) age.textContent = text;
  };
  window.setInterval(render, 60000);
  document.addEventListener("visibilitychange", render);
  window.addEventListener("pageshow", render);
  render();
});

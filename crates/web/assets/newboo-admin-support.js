(() => {
  const badges = document.querySelectorAll("[data-support-count]");
  let refreshing = false;
  const refreshAttention = async () => {
    if (document.hidden || refreshing || !badges.length) return;
    refreshing = true;
    try {
      const response = await fetch("/odmen/support?attention=true", {
        headers: { Accept: "application/json" }, credentials: "same-origin", cache: "no-store"
      });
      if (!response.ok) throw new Error("attention unavailable");
      const count = (await response.json()).awaiting_reply;
      if (!Number.isSafeInteger(count) || count < 0) throw new Error("invalid attention");
      badges.forEach(badge => {
        badge.textContent = count > 0 ? String(count) : "";
        badge.hidden = count === 0;
      });
    } catch (_) {
      badges.forEach(badge => { badge.hidden = true; badge.textContent = ""; });
    } finally { refreshing = false; }
  };
  if (badges.length) {
    window.setInterval(refreshAttention, 15000);
    document.addEventListener("visibilitychange", refreshAttention);
  }
  const thread = document.querySelector("[data-admin-support-thread]");
  if (!thread) return;
  const form = document.querySelector("[data-admin-support-form]");
  const input = document.querySelector("[data-admin-support-input]");
  const submit = document.querySelector("[data-admin-support-submit]");
  const clientIdInput = document.querySelector("[data-admin-support-client-id]");
  const error = document.querySelector("[data-admin-support-error]");
  let pendingId = "", pendingBody = "";
  let newestId = thread.lastElementChild?.dataset.messageId || "";

  const uuid = () => window.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(16).slice(2)}`;
  const append = (message) => {
    if (!message?.message_id || thread.querySelector(`[data-message-id="${CSS.escape(message.message_id)}"]`)) return;
    const article = document.createElement("article");
    article.className = "mail-message mail-message--" + (message.is_own ? "outgoing" : "incoming");
    article.dataset.messageId = message.message_id;
    article.dataset.supportMessage = message.message_id;
    const sender = document.createElement("strong");
    sender.textContent = message.sender_kind === "admin" ? "Поддержка" : "Обращение";
    const body = document.createElement("p");
    body.className = "support-message-body";
    body.textContent = message.body || "";
    const time = document.createElement("time");
    const timestamp = message.created_at || "";
    time.dateTime = timestamp;
    time.textContent = timestamp.length >= 16
      ? timestamp.slice(0, 16).replace("T", " ") + " UTC"
      : timestamp;
    article.append(sender, body, time);
    thread.appendChild(article);
    newestId = message.message_id;
    thread.scrollTop = thread.scrollHeight;
  };
  thread.scrollTop = thread.scrollHeight;

  const poll = async () => {
    if (document.hidden) return;
    const suffix = newestId ? `?after_id=${encodeURIComponent(newestId)}` : "";
    try {
      const response = await fetch(`${thread.dataset.pollUrl}${suffix}`, { headers: { Accept: "application/json" }, credentials: "same-origin" });
      if (response.ok) (await response.json()).messages.forEach(append);
    } catch (_) { /* следующий poll повторит read */ }
  };
  window.setInterval(poll, 5000);

  form?.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!pendingId || pendingBody !== input.value) { pendingId = uuid(); pendingBody = input.value; }
    const id = pendingId;
    clientIdInput.value = id;
    submit.disabled = true;
    error.hidden = true;
    try {
      const data = new FormData(form);
      const response = await fetch(form.action, { method: "POST", body: new URLSearchParams(data), credentials: "same-origin", headers: { Accept: "application/json", "Idempotency-Key": id } });
      const payload = await response.json();
      if (!response.ok) throw new Error(payload.message || "Не удалось отправить сообщение.");
      append(payload.message);
      void refreshAttention();
      input.value = "";
      pendingId = ""; pendingBody = "";
    } catch (failure) {
      error.textContent = "Не удалось отправить сообщение. Проверьте соединение и повторите. Текст сохранён.";
      error.hidden = false;
    } finally {
      submit.disabled = false;
      input.focus();
    }
  });
})();

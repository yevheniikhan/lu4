// STRILA hub: панель керування перекладачами. Без фреймворків; увесь текст із сервера вставляється
// лише як textContent (жодного innerHTML із даними).
const $ = (s, r = document) => r.querySelector(s);
const view = $("#view");
let state = null;
let live = { nodes: [], lines: [] };
let ws = null;

// ------------------------------------------------------------------ утиліти
function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "value") el.value = v;
    else if (k === "checked") el.checked = !!v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of kids.flat()) if (c !== null && c !== undefined && c !== false) el.append(c instanceof Node ? c : String(c));
  return el;
}
function toast(msg, kind = "") {
  const t = $("#toast");
  t.textContent = msg;
  t.className = `on ${kind}`;
  clearTimeout(toast._t);
  toast._t = setTimeout(() => (t.className = ""), kind === "err" ? 7000 : 3500);
}
async function api(method, path, body) {
  const r = await fetch(`/api${path}`, {
    method,
    headers: { "content-type": "application/json", "x-strila": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}
async function act(fn, ok) {
  try {
    const r = await fn();
    if (ok) toast(ok, "ok");
    return r;
  } catch (e) {
    toast(e.message, "err");
    throw e;
  }
}
const can = (min) => ({ viewer: 1, operator: 2, owner: 3 })[state?.me?.role] >= ({ viewer: 1, operator: 2, owner: 3 })[min];
const fmtT = (ms) => new Date(ms).toLocaleTimeString("uk-UA", { hour12: false });
const hms = (s) => {
  s = Math.max(0, Math.floor(s || 0));
  return `${Math.floor(s / 3600)}:${String(Math.floor(s / 60) % 60).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
};
const interp = (id) => state?.interpreters.find((i) => i.id === id);
const nodeLive = (id) => live.nodes.find((n) => n.id === id) || {};
function meter(db) {
  const n = 20, lit = Math.round(Math.max(0, Math.min(1, ((db ?? -90) + 60) / 60)) * n);
  return h("div", { class: "meter" }, Array.from({ length: n }, (_, i) => h("i", { class: i < lit ? (i >= n - 2 ? "r" : i >= n - 5 ? "y" : "g") : "" })));
}

// ------------------------------------------------------------------ стан і живий канал
async function load() {
  state = await api("GET", "/state");
  live.nodes = state.nodes;
  $("#me").textContent = `${state.me.email} · ${state.me.role}`;
  renderNav();
}
function connect() {
  const proto = location.protocol === "https:" ? "wss" : "ws";
  ws = new WebSocket(`${proto}://${location.host}/api/live`);
  ws.onopen = () => $("#conn").className = "led ok";
  ws.onclose = () => { $("#conn").className = "led err"; setTimeout(connect, 3000); };
  ws.onmessage = (e) => {
    if (e.data === "pong") return;
    const m = JSON.parse(e.data);
    if (m.t === "hello") { live.nodes = m.nodes; live.lines = m.lines || []; }
    else if (m.t === "nodes") live.nodes = m.nodes;
    else if (m.t === "line") { live.lines.push(m.line); if (live.lines.length > 400) live.lines.shift(); }
    else if (m.t === "meeting") return load().then(route);
    if (location.hash === "" || location.hash === "#/") updateDashboard();
  };
  setInterval(() => ws?.readyState === 1 && ws.send("ping"), 25000);
}

// ------------------------------------------------------------------ навігація
const PAGES = [
  ["#/", "Пульт", "viewer"],
  ["#/interpreters", "Перекладачі", "viewer"],
  ["#/secrets", "Секрети", "owner"],
  ["#/access", "Доступ", "owner"],
  ["#/settings", "Налаштування", "owner"],
];
function renderNav() {
  const nav = $("#nav");
  nav.replaceChildren(...PAGES.filter(([, , r]) => can(r)).map(([href, label]) =>
    h("a", { href, class: (location.hash || "#/").split("/").slice(0, 2).join("/") === href.split("/").slice(0, 2).join("/") ? "on" : "" }, label)));
}
async function route() {
  renderNav();
  const [, page, arg] = (location.hash || "#/").split("/");
  view.replaceChildren();
  if (!page) return renderDashboard();
  if (page === "interpreters") return renderInterpreters(arg);
  if (page === "screen") return renderScreen(arg);
  if (page === "secrets") return renderSecrets();
  if (page === "access") return renderAccess();
  if (page === "settings") return renderSettings();
}
window.addEventListener("hashchange", route);

// ------------------------------------------------------------------ пульт
function renderDashboard() {
  const list = state.interpreters;
  const meeting = state.meeting;
  const chosen = new Set(list.map((i) => i.id));
  const url = h("input", { placeholder: "https://zoom.us/j/1234567890?pwd=…", autocomplete: "off", inputmode: "url" });
  view.append(
    h("div", { class: "card" },
      h("h1", {}, meeting ? "Нарада триває" : "Нова нарада"),
      meeting
        ? h("div", {},
            h("div", { class: "muted mono" }, meeting.url), h("div", { class: "muted" }, `з ${new Date(meeting.startedAt).toLocaleString("uk-UA")}`),
            can("operator") && h("div", { class: "row", style: "margin-top:10px" },
              h("button", { class: "danger", onclick: () => act(() => api("DELETE", "/meeting"), "Перекладачі виходять із наради") }, "Завершити для всіх")))
        : can("operator") && h("div", {},
            h("div", { class: "row" }, h("div", { class: "grow" }, url),
              h("button", { class: "primary", onclick: () => {
                if (!url.value.trim()) return toast("Вставте посилання на зустріч", "err");
                act(() => api("POST", "/meeting", { url: url.value.trim(), ids: [...chosen] }), "Команду надіслано перекладачам").then(load).then(route);
              } }, "Підключити перекладачів")),
            h("div", { class: "row", style: "margin-top:8px" }, list.map((i) =>
              h("label", { class: "chk" }, h("input", { type: "checkbox", checked: true, onchange: (e) => e.target.checked ? chosen.add(i.id) : chosen.delete(i.id) }), i.name))),
            h("div", { class: "hint" }, "Ведучий має заздалегідь призначити пошти перекладачів у «Мовному перекладі» Zoom. Посилання з паролем (pwd=…) у журнал не записується."))),
    h("h2", {}, "Перекладачі"),
    h("div", { class: "grid", id: "tiles" }),
    h("h2", {}, "Транскрипт"),
    h("div", { class: "transcript", id: "transcript" }),
  );
  if (!list.length) $("#tiles").append(h("div", { class: "card muted" }, "Перекладачів ще немає. Додайте їх на сторінці «Перекладачі»."));
  updateDashboard();
}

function tile(i) {
  const n = nodeLive(i.id);
  const m = n.metrics || {};
  const running = n.strilaRunning, paused = n.paused;
  const led = !n.connected ? "led" : running ? (paused ? "led warn" : "led ok") : "led warn";
  const dirColor = i.to === "uk" ? "var(--accent)" : "var(--reverse)";
  const cmd = (c, extra = {}) => act(() => api("POST", `/interpreters/${i.id}/cmd`, { cmd: c, ...extra }));
  return h("div", { class: "tile" },
    h("div", { class: "hd" }, h("span", { class: led }), h("b", {}, i.name),
      h("span", { class: "tag", style: `color:${dirColor}` }, `${i.from.toUpperCase()}→${i.to.toUpperCase()}`),
      h("span", { class: "tag", style: "color:var(--text3)" }, i.mode === "auto" ? "АВТО" : "ВРУЧНУ")),
    h("div", { class: "bd" },
      h("div", { class: "kv" },
        h("span", {}, "Вузол"), h("span", {}, n.connected ? "на зв'язку" : "не на зв'язку"),
        h("span", {}, "Zoom"), h("span", {}, n.zoomRunning ? "у нараді / запущено" : "не запущено"),
        h("span", {}, "Переклад"), h("span", {}, running ? (paused ? "пауза" : "працює") : "зупинено"),
        h("span", {}, "Сесія"), h("span", { class: "mono" }, running ? `${hms(m.elapsed)} · ${m.conn || ""} · USD ${(m.cost ?? 0).toFixed(3)}` : "—")),
      h("div", { class: "muted", style: "margin-top:6px" }, "ВХІД"), meter(n.levels?.in),
      h("div", { class: "muted" }, "ВИХІД"), meter(n.levels?.out),
      n.status && h("div", { class: "hint", style: `color:${n.status.level === "error" ? "var(--err)" : n.status.level === "warn" ? "var(--warn)" : "var(--text3)"}` }, n.status.text)),
    can("operator") && h("div", { class: "ft" },
      !n.connected && i.runtime === "docker" && h("button", { class: "primary", onclick: () => act(() => api("POST", `/interpreters/${i.id}/launch`), "Вузол запускається…") }, "Запустити вузол"),
      n.connected && !running && h("button", { class: "primary", onclick: () => cmd("start") }, "Старт перекладу"),
      n.connected && running && h("button", { onclick: () => cmd("pause", { on: !paused }) }, paused ? "Продовжити" : "Пауза"),
      n.connected && running && h("button", { onclick: () => cmd("stop") }, "Стоп"),
      n.connected && h("a", { href: `#/screen/${i.id}` }, h("button", { class: "ghost" }, "Екран"))));
}

function updateDashboard() {
  const tiles = $("#tiles");
  if (!tiles || !state) return;
  if (state.interpreters.length) tiles.replaceChildren(...state.interpreters.map(tile));
  const tr = $("#transcript");
  if (!tr) return;
  const atBottom = tr.scrollTop + tr.clientHeight >= tr.scrollHeight - 30;
  const rows = live.lines.slice(-250).map((l) => {
    const i = interp(l.node);
    const col = l.ch === "tgt" ? (i?.to === "uk" ? "var(--accent)" : "var(--reverse)") : "var(--text3)";
    return h("div", { class: "ln" }, h("span", { class: "t" }, fmtT(l.t)),
      h("span", { class: "who", style: `color:${col}` }, `${(l.lang || "").toUpperCase()} ${l.ch === "tgt" ? "▸" : "·"} ${i?.name ?? l.node}`),
      h("span", { class: "txt" }, l.text));
  });
  for (const n of live.nodes) {
    if (n.partial?.tgt) rows.push(h("div", { class: "ln partial" }, h("span", { class: "t" }, ""), h("span", { class: "who" }, interp(n.id)?.name ?? ""), h("span", { class: "txt" }, `${n.partial.tgt} ▍`)));
  }
  tr.replaceChildren(...(rows.length ? rows : [h("div", { class: "muted", style: "padding:8px 12px" }, "Текст з'явиться після старту перекладу.")]));
  if (atBottom) tr.scrollTop = tr.scrollHeight;
}

// ------------------------------------------------------------------ перекладачі
function langSelect(value, onchange) {
  return h("select", { onchange }, state.langs.map((l) => h("option", { value: l, selected: l === value }, l.toUpperCase())));
}
function secretField(label, name, meta, placeholder, hint) {
  const inp = h("input", { type: "password", autocomplete: "new-password", placeholder: meta ? `збережено ${new Date(meta.updatedAt).toLocaleDateString("uk-UA")} · ввести нове` : placeholder });
  return h("div", {},
    h("label", { class: "f" }, h("span", {}, label), h("div", { class: "row" }, h("div", { class: "grow" }, inp),
      h("button", { onclick: () => act(() => api("PUT", `/secrets/${encodeURIComponent(name)}`, { value: inp.value }), "Збережено").then(() => { inp.value = ""; return load(); }).then(route) }, "Зберегти"),
      meta && h("button", { class: "ghost", onclick: () => confirm("Видалити цей секрет?") && act(() => api("PUT", `/secrets/${encodeURIComponent(name)}`, { value: "" }), "Видалено").then(load).then(route) }, "Видалити"))),
    hint && h("div", { class: "hint" }, hint));
}

function renderInterpreters(openId) {
  view.append(h("div", { class: "row" }, h("h1", { class: "grow" }, "Перекладачі"),
    can("owner") && h("button", { class: "primary", onclick: () => act(() => api("POST", "/interpreters", { from: "en", to: "uk" }), "Додано").then((it) => load().then(() => (location.hash = `#/interpreters/${it.id}`))) }, "Додати перекладача")));
  for (const i of state.interpreters) view.append(interpreterCard(i, openId === i.id));
  if (!state.interpreters.length) view.append(h("div", { class: "card muted" }, "Додайте по одному перекладачу на кожен напрямок: наприклад EN→UK і UK→EN."));
}

function interpreterCard(i, open) {
  const sec = state.interpSecrets?.[i.id] || {};
  const draft = { ...i };
  let codesBox;
  const codesBoxHolder = () => (codesBox = h("div", { style: "margin-top:8px" }));
  const field = (label, key, attrs = {}) => h("label", { class: "f" }, h("span", {}, label),
    h("input", { value: i[key] ?? "", disabled: !can("owner"), oninput: (e) => (draft[key] = e.target.value), ...attrs }));
  const body = h("div", { class: "bd", style: open ? "" : "display:none" },
    field("Назва в панелі", "name"),
    field("Ім'я в Zoom", "zoomName"),
    h("label", { class: "f" }, h("span", {}, "Мова мовця → перекладу"), h("div", { class: "row" },
      langSelect(i.from, (e) => (draft.from = e.target.value)), "→", langSelect(i.to, (e) => (draft.to = e.target.value)))),
    field("Пошта облікового запису Zoom", "zoomEmail", { type: "email", autocomplete: "off" }),
    h("label", { class: "f" }, h("span", {}, "Режим"), h("select", { disabled: !can("owner"), onchange: (e) => (draft.mode = e.target.value) },
      h("option", { value: "auto", selected: i.mode === "auto" }, "Авто: перекладає весь час"),
      h("option", { value: "manual", selected: i.mode === "manual" }, "Вручну: стартує на паузі"))),
    h("label", { class: "f" }, h("span", {}, "Де працює вузол"), h("select", { disabled: !can("owner"), onchange: (e) => (draft.runtime = e.target.value) },
      h("option", { value: "docker", selected: i.runtime === "docker" }, "Docker Cloud Sandboxes"),
      h("option", { value: "manual", selected: i.runtime === "manual" }, "Мій Docker-хост (вручну)"))),
    can("owner") && h("div", { class: "row" }, h("button", { class: "primary", onclick: () => act(() => api("PUT", `/interpreters/${i.id}`, draft), "Збережено").then(load).then(route) }, "Зберегти")),

    h("h2", {}, "Вхід у Zoom"),
    can("operator") && secretField("Пароль Zoom", `zoom_password:${i.id}`, sec.zoom_password, "пароль облікового запису"),
    can("operator") && secretField("Секрет TOTP (2FA)", `zoom_totp:${i.id}`, sec.zoom_totp, "base32, напр. JBSWY3DPEHPK3PXP",
      "Під час увімкнення двофакторного входу в Zoom оберіть «застосунок-автентифікатор» і скопіюйте текстовий секрет під QR-кодом."),
    h("div", { class: "row" }, h("button", { onclick: () => showCodes(i, codesBox) }, "Показати коди входу")),
    (codesBoxHolder()),

    h("h2", {}, "Пошта перекладача"),
    i.mailInbox ? h("div", { class: "mono" }, i.mailInbox.address)
      : can("owner") && h("div", {}, h("button", { onclick: () => act(() => api("POST", `/interpreters/${i.id}/mailbox`), "Скриньку створено").then(load).then(route) }, "Створити скриньку OpenMail"),
          h("div", { class: "hint" }, "Ця адреса — пошта облікового запису Zoom перекладача. Коди підтвердження від Zoom з'являться в «Коди входу».")),

    h("h2", {}, "Вузол"),
    h("div", { class: "kv" }, h("span", {}, "Токен"), h("span", {}, i.hasToken ? `є (з ${new Date(i.tokenSetAt).toLocaleString("uk-UA")})` : "ще немає"),
      h("span", {}, "Пісочниця"), h("span", { class: "mono" }, i.sandbox ? `${i.sandbox.name} · ${i.sandbox.status}` : "—")),
    h("div", { class: "row", style: "margin-top:8px" },
      i.runtime === "docker" && can("operator") && h("button", { class: "primary", onclick: () => act(() => api("POST", `/interpreters/${i.id}/launch`), "Вузол запущено").then(load).then(route) }, "Запустити в Docker"),
      can("owner") && h("button", { onclick: () => confirm("Створити новий токен? Поточне з'єднання вузла розірветься.") && act(() => api("POST", `/interpreters/${i.id}/token`)).then(showToken) }, "Новий токен вузла"),
      i.sandbox && can("owner") && h("button", { class: "ghost", onclick: () => confirm("Видалити пісочницю? Вхід у Zoom у ній буде втрачено.") && act(() => api("POST", `/interpreters/${i.id}/remove-sandbox`), "Пісочницю видалено").then(load).then(route) }, "Видалити пісочницю"),
      can("owner") && h("button", { class: "danger", onclick: () => confirm(`Видалити перекладача «${i.name}» разом з його секретами?`) && act(() => api("DELETE", `/interpreters/${i.id}`), "Видалено").then(load).then(route) }, "Видалити перекладача")),
    h("div", { id: `tok-${i.id}` }),
  );
  function showToken(r) {
    const box = $(`#tok-${i.id}`);
    box.replaceChildren(h("div", { class: "hint" }, "Токен показується один раз. Для власного Docker-хоста виконайте:"), h("pre", { class: "cmd" }, r.run));
  }
  return h("div", { class: "tile", style: "margin-bottom:12px" },
    h("div", { class: "hd", style: "cursor:pointer", onclick: () => (body.style.display = body.style.display ? "" : "none") },
      h("span", { class: nodeLive(i.id).connected ? "led ok" : "led" }), h("b", {}, i.name),
      h("span", { class: "tag", style: `color:${i.to === "uk" ? "var(--accent)" : "var(--reverse)"}` }, `${i.from.toUpperCase()}→${i.to.toUpperCase()}`)),
    body);
}

async function showCodes(i, box) {
  const r = await act(() => api("GET", `/interpreters/${i.id}/codes`));
  box.replaceChildren(
    r.totp ? h("div", { class: "row" }, h("span", { class: "code" }, r.totp.code), h("span", { class: "muted" }, `ще ${r.totp.remaining} с`))
      : h("div", { class: "muted" }, "Секрет TOTP не задано."),
    ...(r.mail || []).filter((m) => m.code).slice(0, 3).map((m) => h("div", { class: "row" }, h("span", { class: "code" }, m.code), h("span", { class: "muted" }, `${m.subject} · ${m.at}`))),
  );
}

// ------------------------------------------------------------------ екран вузла (noVNC)
async function renderScreen(id) {
  const i = interp(id);
  if (!i) return view.append(h("div", { class: "card" }, "Перекладача не знайдено."));
  const screen = h("div", { class: "screen" });
  const codes = h("div", {});
  const status = h("span", { class: "muted" }, "Підключення…");
  view.append(
    h("div", { class: "row" }, h("h1", { class: "grow" }, `Екран: ${i.name}`), status,
      h("button", { onclick: () => showCodes(i, codes) }, "Коди входу"),
      h("button", { onclick: () => act(() => api("POST", `/interpreters/${i.id}/cmd`, { cmd: "restart-zoom" }), "Zoom перезапускається") }, "Перезапустити Zoom"),
      h("a", { href: "#/" }, h("button", { class: "ghost" }, "Закрити"))),
    codes,
    h("div", { class: "hint" }, "Тут один раз входите в обліковий запис Zoom перекладача і за потреби вибираєте мовний канал. Введене з клавіатури йде прямо у вузол."),
    screen,
  );
  const { default: RFB } = await import("/vendor/novnc/core/rfb.js");
  const proto = location.protocol === "https:" ? "wss" : "ws";
  const rfb = new RFB(screen, `${proto}://${location.host}/api/vnc/${encodeURIComponent(id)}`, { wsProtocols: ["binary"] });
  rfb.scaleViewport = true;
  rfb.resizeSession = false;
  rfb.addEventListener("connect", () => (status.textContent = "Підключено"));
  rfb.addEventListener("disconnect", () => (status.textContent = "Від'єднано"));
  const stop = () => { try { rfb.disconnect(); } catch { /* */ } window.removeEventListener("hashchange", stop); };
  window.addEventListener("hashchange", stop);
}

// ------------------------------------------------------------------ секрети
function renderSecrets() {
  const s = state.secrets || {};
  view.append(h("h1", {}, "Секрети"),
    h("div", { class: "card" },
      h("div", { class: "hint" }, "Значення шифруються (AES-256-GCM) ключем, що є лише у воркері, і більше ніколи не показуються. Щоб змінити, введіть нове."),
      secretField("Ключ Gemini API", "gemini", s.gemini, "AIza…", "Передається вузлу лише на час сесії перекладу, у пам'яті."),
      secretField("Ключ OpenMail", "openmail", s.openmail, "om_…", "Для створення скриньок перекладачів і читання кодів від Zoom."),
      secretField("Docker Personal Access Token", "docker_pat", s.docker_pat, "dckr_pat_…", "Docker Hub → Account settings → Personal access tokens. Docker ID вкажіть у «Налаштуваннях».")));
}

// ------------------------------------------------------------------ доступ і журнал
async function renderAccess() {
  const users = await act(() => api("GET", "/users"));
  const audit = await act(() => api("GET", "/audit"));
  const email = h("input", { type: "email", placeholder: "пошта користувача" });
  const role = h("select", {}, h("option", { value: "operator" }, "оператор"), h("option", { value: "viewer" }, "глядач"), h("option", { value: "owner" }, "власник"));
  view.append(h("h1", {}, "Доступ"),
    h("div", { class: "card" },
      h("div", { class: "hint" }, "Вхід контролює Cloudflare Access: людину треба додати і туди (політика застосунку), і сюди (роль). Власник: усе; оператор: наради, вузли, коди входу; глядач: лише перегляд."),
      h("table", {}, h("tr", {}, h("th", {}, "Пошта"), h("th", {}, "Роль"), h("th", {})),
        users.map((u) => h("tr", {}, h("td", {}, u.email), h("td", {}, u.role),
          h("td", {}, h("button", { class: "ghost", onclick: () => confirm(`Забрати доступ у ${u.email}?`) && act(() => api("PUT", "/users", { email: u.email, role: "none" }), "Доступ забрано").then(route) }, "Забрати"))))),
      h("div", { class: "row", style: "margin-top:10px" }, h("div", { class: "grow" }, email), role,
        h("button", { class: "primary", onclick: () => act(() => api("PUT", "/users", { email: email.value, role: role.value }), "Додано").then(route) }, "Додати"))),
    h("h2", {}, "Журнал дій"),
    h("div", { class: "card", style: "overflow-x:auto" }, h("table", {}, h("tr", {}, h("th", {}, "Час"), h("th", {}, "Хто"), h("th", {}, "Дія"), h("th", {}, "Деталі")),
      audit.map((a) => h("tr", {}, h("td", { class: "mono" }, new Date(a.t).toLocaleString("uk-UA")), h("td", {}, a.who), h("td", { class: "mono" }, a.action), h("td", { class: "muted" }, a.detail ?? ""))))));
}

// ------------------------------------------------------------------ налаштування
function renderSettings() {
  const s = { ...state.settings };
  const num = (label, key, step = "0.1") => h("label", { class: "f" }, h("span", {}, label), h("input", { type: "number", step, value: s[key], oninput: (e) => (s[key] = Number(e.target.value)) }));
  const txt = (label, key, attrs = {}) => h("label", { class: "f" }, h("span", {}, label), h("input", { value: s[key] ?? "", oninput: (e) => (s[key] = e.target.value), ...attrs }));
  view.append(h("h1", {}, "Налаштування"),
    h("div", { class: "card" },
      h("h2", {}, "Переклад"),
      txt("Модель", "model"),
      h("label", { class: "f" }, h("span", {}, "Стратегія ротації"), h("select", { onchange: (e) => (s.strategy = e.target.value) },
        h("option", { value: "overlap", selected: s.strategy === "overlap" }, "Overlap (без пауз)"), h("option", { value: "resume", selected: s.strategy === "resume" }, "Resume"))),
      num("М'яка ротація, хв", "rotateSoftMin"), num("Жорстка ротація, хв", "rotateHardMin"),
      h("label", { class: "f" }, h("span", {}, "Стиснення контексту"), h("label", { class: "chk" }, h("input", { type: "checkbox", checked: s.compression, onchange: (e) => (s.compression = e.target.checked) }), "увімкнено")),
      h("h2", {}, "Ціни (USD за 1 млн токенів)"),
      num("Вхідний звук", "priceInPerM"), num("Вихідний звук", "priceOutPerM"), num("Токенів за секунду", "tokensPerSec", "1"),
      h("h2", {}, "Вузли"),
      txt("Образ вузла", "nodeImage", { class: "mono" }),
      h("label", { class: "f" }, h("span", {}, "Розмір пісочниці"), h("select", { onchange: (e) => (s.sandboxSize = e.target.value) },
        ["micro", "small", "medium"].map((z) => h("option", { value: z, selected: s.sandboxSize === z }, z)))),
      txt("Docker ID", "dockerId", { autocomplete: "off" }),
      h("div", { class: "row", style: "margin-top:10px" }, h("button", { class: "primary", onclick: () => act(() => api("PUT", "/settings", s), "Збережено").then(load) }, "Зберегти"))),
    h("div", { class: "card muted" }, `Шлюз вузлів: ${state.gateway ?? "не задано (GATEWAY_URL)"}`));
}

// ------------------------------------------------------------------ старт
load().then(() => { route(); connect(); }).catch((e) => {
  view.replaceChildren(h("div", { class: "card" }, h("h1", {}, "Немає доступу"), h("div", {}, e.message)));
});

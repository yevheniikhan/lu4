// Durable Object «Hub»: увесь стан strila-hub в одному місці.
// Налаштування, перекладачі, зашифровані секрети, журнал дій, живі з'єднання вузлів і браузерів.
// Сюди не можна звернутися напряму з інтернету: лише через воркери strila-hub (UI, за Cloudflare Access)
// і strila-gw (вузли, за токеном вузла).
import { DurableObject } from "cloudflare:workers";
import { openSecret, randomToken, safeEqual, sealSecret, sha256hex, totp } from "./crypto";
import { DockerSandboxes, extractCode, OpenMail, ServiceError, SIZES } from "./integrations";

export interface Env {
  HUB: DurableObjectNamespace<Hub>;
  ASSETS?: Fetcher;
  MASTER_KEY: string;
  OWNER_EMAILS?: string;
  ACCESS_TEAM?: string;
  ACCESS_AUD?: string;
  GATEWAY_URL?: string;
  DEV_ALLOW_LOCAL?: string;
}

type Role = "owner" | "operator" | "viewer";
const RANK: Record<Role, number> = { viewer: 1, operator: 2, owner: 3 };

interface User { email: string; role: Role }

interface Interpreter {
  id: string;
  name: string;            // підпис у панелі
  zoomName: string;        // ім'я в зустрічі
  from: string;            // мова мовця
  to: string;              // мова перекладу
  zoomEmail: string;
  mailInbox: { id: string; address: string } | null;
  runtime: "docker" | "manual";
  sandbox: { name: string; status: string } | null;
  mode: "auto" | "manual";
  tokenHash: string | null;
  tokenSetAt: string | null;
}

interface Settings {
  model: string;
  priceInPerM: number;
  priceOutPerM: number;
  tokensPerSec: number;
  strategy: "overlap" | "resume";
  rotateSoftMin: number;
  rotateHardMin: number;
  compression: boolean;
  nodeImage: string;
  sandboxSize: "micro" | "small" | "medium";
  dockerId: string;
}

const DEFAULT_SETTINGS: Settings = {
  model: "gemini-3.5-live-translate-preview",
  priceInPerM: 3.5,
  priceOutPerM: 21,
  tokensPerSec: 25,
  strategy: "overlap",
  rotateSoftMin: 8,
  rotateHardMin: 9.3,
  compression: true,
  nodeImage: "ghcr.io/yevheniikhan/strila-node:latest",
  sandboxSize: "small",
  dockerId: "",
};

const SECRET_NAMES = ["gemini", "openmail", "docker_pat"] as const;
const LANGS = ["uk", "en", "pl", "de", "fr", "es", "it", "pt", "cs", "sk", "ro", "lt", "lv", "et", "hu", "bg", "nl", "sv", "fi", "da", "no", "tr", "ja", "zh", "ko", "ar", "hi", "ka"];

interface AuditEntry { t: string; who: string; action: string; detail?: string }
interface Line { t: number; node: string; ch: string; lang: string; text: string }

interface NodeLive {
  connected: boolean;
  lastSeen: number;
  hello?: Record<string, unknown>;
  zoomRunning?: boolean;
  strilaRunning?: boolean;
  paused?: boolean;
  voice?: boolean;
  status?: { level: string; text: string };
  metrics?: Record<string, unknown>;
  levels?: { in: number; out: number };
  partial?: { src: string; tgt: string };
}

type Attachment = { kind: "browser"; email: string } | { kind: "node"; id: string } | { kind: "vnc"; id: string; email: string };

class HttpError extends Error {
  constructor(public status: number, message: string) { super(message); }
}

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
}

function clean(s: unknown, max = 200): string {
  return String(s ?? "").replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, max);
}

export class Hub extends DurableObject<Env> {
  private live = new Map<string, NodeLive>();
  private lines: Line[] = [];
  private lastBroadcast = 0;
  private pendingBroadcast = false;

  // ---------------------------------------------------------------- сховище
  private async get<T>(key: string, fallback: T): Promise<T> {
    return ((await this.ctx.storage.get<T>(key)) ?? fallback) as T;
  }
  private async settings(): Promise<Settings> {
    return { ...DEFAULT_SETTINGS, ...(await this.get<Partial<Settings>>("settings", {})) };
  }
  private async interpreters(): Promise<Interpreter[]> {
    return this.get<Interpreter[]>("interpreters", []);
  }
  private async saveInterpreters(list: Interpreter[]) {
    await this.ctx.storage.put("interpreters", list);
  }
  private async users(): Promise<User[]> {
    const stored = await this.get<User[]>("users", []);
    const owners = (this.env.OWNER_EMAILS ?? "").split(",").map((e) => e.trim().toLowerCase()).filter(Boolean);
    const out = new Map<string, User>();
    for (const u of stored) out.set(u.email, u);
    for (const e of owners) out.set(e, { email: e, role: "owner" });
    return [...out.values()];
  }
  private async roleOf(email: string): Promise<Role | null> {
    return (await this.users()).find((u) => u.email === email)?.role ?? null;
  }
  private async audit(who: string, action: string, detail?: string) {
    const list = await this.get<AuditEntry[]>("audit", []);
    list.push({ t: new Date().toISOString(), who, action, detail: detail ? clean(detail, 300) : undefined });
    await this.ctx.storage.put("audit", list.slice(-500));
  }
  private async secret(name: string): Promise<string | null> {
    const sealed = await this.ctx.storage.get<string>(`secret:${name}`);
    if (!sealed) return null;
    return openSecret(this.env.MASTER_KEY, name, sealed);
  }
  private async setSecret(name: string, value: string | null) {
    if (value === null || value === "") {
      await this.ctx.storage.delete(`secret:${name}`);
      await this.ctx.storage.delete(`secretmeta:${name}`);
      return;
    }
    await this.ctx.storage.put(`secret:${name}`, await sealSecret(this.env.MASTER_KEY, name, value));
    await this.ctx.storage.put(`secretmeta:${name}`, { updatedAt: new Date().toISOString() });
  }
  private async secretMeta(name: string): Promise<{ updatedAt: string } | null> {
    return (await this.ctx.storage.get<{ updatedAt: string }>(`secretmeta:${name}`)) ?? null;
  }

  // ---------------------------------------------------------------- з'єднання
  private sockets(kind: Attachment["kind"], id?: string): WebSocket[] {
    return this.ctx.getWebSockets().filter((ws) => {
      const a = ws.deserializeAttachment() as Attachment | null;
      return a && a.kind === kind && (id === undefined || ("id" in a && a.id === id));
    });
  }
  private nodeSocket(id: string): WebSocket | null {
    return this.sockets("node", id)[0] ?? null;
  }
  private sendNode(id: string, msg: unknown): boolean {
    const ws = this.nodeSocket(id);
    if (!ws) return false;
    try { ws.send(JSON.stringify(msg)); return true; } catch { return false; }
  }
  private liveOf(id: string): NodeLive {
    let l = this.live.get(id);
    if (!l) {
      l = { connected: !!this.nodeSocket(id), lastSeen: 0 };
      this.live.set(id, l);
    }
    l.connected = !!this.nodeSocket(id);
    return l;
  }
  private broadcast(msg: unknown) {
    const s = JSON.stringify(msg);
    for (const ws of this.sockets("browser")) {
      try { ws.send(s); } catch { /* закрито */ }
    }
  }
  /** Стан вузлів надсилається браузерам не частіше ніж раз на 400 мс. */
  private scheduleState() {
    if (this.pendingBroadcast) return;
    const wait = Math.max(0, 400 - (Date.now() - this.lastBroadcast));
    this.pendingBroadcast = true;
    setTimeout(async () => {
      this.pendingBroadcast = false;
      this.lastBroadcast = Date.now();
      this.broadcast({ t: "nodes", nodes: await this.nodesView() });
    }, wait);
  }

  private async nodesView() {
    const list = await this.interpreters();
    return list.map((i) => ({ id: i.id, ...this.liveOf(i.id) }));
  }

  // ---------------------------------------------------------------- вхідні запити від воркерів
  async fetch(req: Request): Promise<Response> {
    const url = new URL(req.url);
    try {
      if (url.pathname === "/node") return await this.nodeConnect(req);
      const email = req.headers.get("x-strila-email") ?? "";
      const role = await this.roleOf(email);
      if (!role) throw new HttpError(403, `Немає доступу для ${email || "невідомого користувача"}. Попросіть власника додати вас у «Доступ».`);
      return await this.api(req, url, email, role);
    } catch (e) {
      if (e instanceof HttpError) return json({ error: e.message }, e.status);
      if (e instanceof ServiceError) return json({ error: e.message }, 502);
      return json({ error: e instanceof Error ? e.message : String(e) }, 500);
    }
  }

  private need(role: Role, min: Role) {
    if (RANK[role] < RANK[min]) throw new HttpError(403, "Недостатньо прав для цієї дії");
  }

  private async body<T>(req: Request): Promise<T> {
    const t = await req.text();
    if (t.length > 64 * 1024) throw new HttpError(413, "Завеликий запит");
    try { return JSON.parse(t || "{}") as T; } catch { throw new HttpError(400, "Некоректний JSON"); }
  }

  private async api(req: Request, url: URL, email: string, role: Role): Promise<Response> {
    const p = url.pathname.replace(/^\/api/, "");
    const m = req.method;
    const seg = p.split("/").filter(Boolean);

    // живі оновлення й VNC (WebSocket)
    if (p === "/live") {
      const pair = new WebSocketPair();
      this.ctx.acceptWebSocket(pair[1]);
      pair[1].serializeAttachment({ kind: "browser", email } satisfies Attachment);
      pair[1].send(JSON.stringify({ t: "hello", email, role, nodes: await this.nodesView(), lines: this.lines.slice(-200) }));
      return new Response(null, { status: 101, webSocket: pair[0] });
    }
    if (seg[0] === "vnc" && seg[1]) {
      this.need(role, "operator");
      const id = seg[1];
      if (!this.nodeSocket(id)) throw new HttpError(409, "Вузол не на зв'язку");
      for (const old of this.sockets("vnc", id)) old.close(4000, "replaced");
      const pair = new WebSocketPair();
      this.ctx.acceptWebSocket(pair[1]);
      pair[1].serializeAttachment({ kind: "vnc", id, email } satisfies Attachment);
      this.sendNode(id, { t: "vnc_open" });
      await this.audit(email, "vnc.open", id);
      return new Response(null, { status: 101, webSocket: pair[0], headers: req.headers.get("sec-websocket-protocol")?.includes("binary") ? { "sec-websocket-protocol": "binary" } : {} });
    }

    if (p === "/me" && m === "GET") return json({ email, role });

    if (p === "/state" && m === "GET") {
      const s = await this.settings();
      const list = await this.interpreters();
      const secrets: Record<string, unknown> = {};
      for (const n of SECRET_NAMES) secrets[n] = await this.secretMeta(n);
      const perInterp: Record<string, unknown> = {};
      for (const i of list) {
        perInterp[i.id] = { zoom_password: await this.secretMeta(`zoom_password:${i.id}`), zoom_totp: await this.secretMeta(`zoom_totp:${i.id}`) };
      }
      return json({
        me: { email, role },
        settings: s,
        langs: LANGS,
        interpreters: list.map(({ tokenHash, ...rest }) => ({ ...rest, hasToken: !!tokenHash })),
        secrets: RANK[role] >= RANK.owner ? secrets : undefined,
        interpSecrets: RANK[role] >= RANK.operator ? perInterp : undefined,
        meeting: await this.get("meeting", null),
        nodes: await this.nodesView(),
        gateway: this.env.GATEWAY_URL ?? null,
      });
    }

    // ---------- налаштування
    if (p === "/settings" && m === "PUT") {
      this.need(role, "owner");
      const b = await this.body<Partial<Settings>>(req);
      const cur = await this.settings();
      const next: Settings = {
        model: clean(b.model ?? cur.model, 100) || cur.model,
        priceInPerM: Number(b.priceInPerM ?? cur.priceInPerM),
        priceOutPerM: Number(b.priceOutPerM ?? cur.priceOutPerM),
        tokensPerSec: Number(b.tokensPerSec ?? cur.tokensPerSec),
        strategy: b.strategy === "resume" ? "resume" : "overlap",
        rotateSoftMin: Math.min(14, Math.max(1, Number(b.rotateSoftMin ?? cur.rotateSoftMin))),
        rotateHardMin: Math.min(14.5, Math.max(1, Number(b.rotateHardMin ?? cur.rotateHardMin))),
        compression: b.compression ?? cur.compression,
        nodeImage: clean(b.nodeImage ?? cur.nodeImage, 300) || cur.nodeImage,
        sandboxSize: (["micro", "small", "medium"].includes(String(b.sandboxSize)) ? b.sandboxSize : cur.sandboxSize) as Settings["sandboxSize"],
        dockerId: clean(b.dockerId ?? cur.dockerId, 100),
      };
      await this.ctx.storage.put("settings", next);
      await this.audit(email, "settings.update");
      return json(next);
    }

    // ---------- секрети (лише запис; значення назад ніколи не віддаються)
    if (seg[0] === "secrets" && seg[1] && m === "PUT") {
      const name = seg[1];
      const perInterp = /^(zoom_password|zoom_totp):[a-z0-9-]{4,40}$/.test(name);
      if (perInterp) this.need(role, "operator"); else this.need(role, "owner");
      if (!perInterp && !(SECRET_NAMES as readonly string[]).includes(name)) throw new HttpError(400, "Невідомий секрет");
      const b = await this.body<{ value?: string }>(req);
      const value = String(b.value ?? "").trim();
      if (value.length > 4096) throw new HttpError(400, "Задовге значення");
      if (name.startsWith("zoom_totp:") && value && !/^[A-Z2-7 =]{16,}$/i.test(value)) throw new HttpError(400, "Секрет TOTP має бути в base32 (літери A–Z і цифри 2–7)");
      await this.setSecret(name, value || null);
      await this.audit(email, value ? "secret.set" : "secret.delete", name);
      return json({ ok: true, meta: await this.secretMeta(name) });
    }

    // ---------- користувачі
    if (p === "/users" && m === "GET") { this.need(role, "owner"); return json(await this.users()); }
    if (p === "/users" && m === "PUT") {
      this.need(role, "owner");
      const b = await this.body<{ email?: string; role?: string }>(req);
      const em = clean(b.email, 200).toLowerCase();
      if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(em)) throw new HttpError(400, "Некоректна пошта");
      const owners = (this.env.OWNER_EMAILS ?? "").toLowerCase().split(",").map((e) => e.trim());
      if (owners.includes(em)) throw new HttpError(400, "Власників із налаштувань воркера змінювати тут не можна");
      const stored = (await this.get<User[]>("users", [])).filter((u) => u.email !== em);
      if (b.role && b.role !== "none") {
        if (!["owner", "operator", "viewer"].includes(b.role)) throw new HttpError(400, "Невідома роль");
        stored.push({ email: em, role: b.role as Role });
      }
      await this.ctx.storage.put("users", stored);
      await this.audit(email, "user.set", `${em} → ${b.role ?? "none"}`);
      return json(await this.users());
    }
    if (p === "/audit" && m === "GET") { this.need(role, "owner"); return json((await this.get<AuditEntry[]>("audit", [])).slice(-300).reverse()); }

    // ---------- перекладачі
    if (p === "/interpreters" && m === "POST") {
      this.need(role, "owner");
      const b = await this.body<Partial<Interpreter>>(req);
      const list = await this.interpreters();
      if (list.length >= 12) throw new HttpError(400, "Забагато перекладачів");
      const from = LANGS.includes(String(b.from)) ? String(b.from) : "en";
      const to = LANGS.includes(String(b.to)) ? String(b.to) : "uk";
      const it: Interpreter = {
        id: crypto.randomUUID().slice(0, 8),
        name: clean(b.name, 60) || `${from.toUpperCase()} → ${to.toUpperCase()}`,
        zoomName: clean(b.zoomName, 60) || `STRILA · ${from.toUpperCase()}→${to.toUpperCase()}`,
        from, to,
        zoomEmail: clean(b.zoomEmail, 200),
        mailInbox: null,
        runtime: b.runtime === "manual" ? "manual" : "docker",
        sandbox: null,
        mode: b.mode === "manual" ? "manual" : "auto",
        tokenHash: null, tokenSetAt: null,
      };
      list.push(it);
      await this.saveInterpreters(list);
      await this.audit(email, "interpreter.create", `${it.id} ${it.name}`);
      return json(it);
    }
    if (seg[0] === "interpreters" && seg[1]) {
      const id = seg[1];
      const list = await this.interpreters();
      const it = list.find((x) => x.id === id);
      if (!it) throw new HttpError(404, "Перекладача не знайдено");
      const action = seg[2] ?? "";

      if (action === "" && m === "PUT") {
        this.need(role, "owner");
        const b = await this.body<Partial<Interpreter>>(req);
        if (b.name !== undefined) it.name = clean(b.name, 60) || it.name;
        if (b.zoomName !== undefined) it.zoomName = clean(b.zoomName, 60) || it.zoomName;
        if (b.from && LANGS.includes(b.from)) it.from = b.from;
        if (b.to && LANGS.includes(b.to)) it.to = b.to;
        if (b.zoomEmail !== undefined) it.zoomEmail = clean(b.zoomEmail, 200);
        if (b.runtime) it.runtime = b.runtime === "manual" ? "manual" : "docker";
        if (b.mode) it.mode = b.mode === "manual" ? "manual" : "auto";
        await this.saveInterpreters(list);
        await this.audit(email, "interpreter.update", id);
        return json(it);
      }
      if (action === "" && m === "DELETE") {
        this.need(role, "owner");
        this.sendNode(id, { t: "shutdown" });
        await this.saveInterpreters(list.filter((x) => x.id !== id));
        await this.setSecret(`zoom_password:${id}`, null);
        await this.setSecret(`zoom_totp:${id}`, null);
        await this.audit(email, "interpreter.delete", id);
        return json({ ok: true });
      }
      if (action === "token" && m === "POST") {
        this.need(role, "owner");
        const token = randomToken(32);
        it.tokenHash = await sha256hex(token);
        it.tokenSetAt = new Date().toISOString();
        await this.saveInterpreters(list);
        for (const ws of this.sockets("node", id)) ws.close(4001, "token rotated");
        await this.audit(email, "node.token.rotate", id);
        const s = await this.settings();
        return json({ token, run: this.dockerRun(it, token, s) });
      }
      if (action === "mailbox" && m === "POST") {
        this.need(role, "owner");
        const key = await this.secret("openmail");
        if (!key) throw new HttpError(400, "Спершу внесіть ключ OpenMail у «Секрети»");
        const om = new OpenMail(key);
        const box = await om.createInbox(`strila-${it.from}-${it.to}-${it.id}`, it.zoomName);
        it.mailInbox = box;
        await this.saveInterpreters(list);
        await this.audit(email, "mailbox.create", `${id} ${box.address}`);
        return json(box);
      }
      if (action === "codes" && m === "GET") {
        this.need(role, "operator");
        const out: Record<string, unknown> = { totp: null, mail: [] };
        const seed = await this.secret(`zoom_totp:${id}`);
        if (seed) out.totp = await totp(seed);
        const key = await this.secret("openmail");
        if (key && it.mailInbox) {
          const msgs = await new OpenMail(key).recent(it.mailInbox.id, 8);
          out.mail = msgs.map((x) => ({ from: x.from, subject: x.subject, at: x.at, code: extractCode(x) }));
        }
        await this.audit(email, "codes.view", id);
        return json(out);
      }
      if (action === "launch" && m === "POST") {
        this.need(role, "operator");
        return json(await this.launch(it, list, email));
      }
      if (action === "remove-sandbox" && m === "POST") {
        this.need(role, "owner");
        if (it.sandbox) {
          const d = await this.docker();
          await d.remove(it.sandbox.name);
          it.sandbox = null;
          await this.saveInterpreters(list);
        }
        await this.audit(email, "sandbox.remove", id);
        return json({ ok: true });
      }
      if (action === "cmd" && m === "POST") {
        this.need(role, "operator");
        const b = await this.body<{ cmd?: string; on?: boolean; url?: string }>(req);
        const ok = await this.nodeCommand(it, String(b.cmd ?? ""), b, email);
        return json({ ok });
      }
    }

    // ---------- нарада
    if (p === "/meeting" && m === "POST") {
      this.need(role, "operator");
      const b = await this.body<{ url?: string; ids?: string[] }>(req);
      const url = clean(b.url, 500);
      if (!/^https:\/\/([a-z0-9-]+\.)*zoom\.(us|com)\/(j|w|wc|my|s)\//i.test(url)) throw new HttpError(400, "Потрібне посилання на зустріч Zoom (https://…zoom.us/j/…)");
      const list = await this.interpreters();
      const chosen = list.filter((i) => (b.ids ?? list.map((x) => x.id)).includes(i.id));
      const results: Record<string, string> = {};
      for (const it of chosen) {
        results[it.id] = (await this.nodeCommand(it, "join", { url }, email)) ? "ok" : "offline";
        await this.nodeCommand(it, "start", {}, email);
      }
      await this.ctx.storage.put("meeting", { url: url.replace(/pwd=[^&]+/, "pwd=***"), startedAt: new Date().toISOString(), ids: chosen.map((i) => i.id) });
      this.lines = [];
      this.broadcast({ t: "meeting" });
      return json({ results });
    }
    if (p === "/meeting" && m === "DELETE") {
      this.need(role, "operator");
      for (const it of await this.interpreters()) {
        await this.nodeCommand(it, "stop", {}, email);
        await this.nodeCommand(it, "leave", {}, email);
      }
      await this.ctx.storage.put("meeting", null);
      this.broadcast({ t: "meeting" });
      return json({ ok: true });
    }

    throw new HttpError(404, "Невідомий запит");
  }

  private dockerRun(it: Interpreter, token: string, s: Settings): string {
    const gw = this.env.GATEWAY_URL ?? "wss://strila-gw.<ваш-акаунт>.workers.dev";
    return [
      `docker run -d --name strila-${it.id} --restart unless-stopped --shm-size=1g`,
      `  -e HUB_GW=${gw}/node -e NODE_ID=${it.id} -e NODE_TOKEN=${token}`,
      `  -v strila-${it.id}:/home/strila ${s.nodeImage}`,
    ].join(" \\\n");
  }

  private async docker(): Promise<DockerSandboxes> {
    const s = await this.settings();
    const pat = await this.secret("docker_pat");
    if (!s.dockerId || !pat) throw new HttpError(400, "Вкажіть Docker ID у «Налаштуваннях» і Docker PAT у «Секретах»");
    return new DockerSandboxes(s.dockerId, pat);
  }

  /** Створює (за потреби) пісочницю Docker і запускає в ній вузол з новим токеном. */
  private async launch(it: Interpreter, list: Interpreter[], email: string) {
    if (it.runtime !== "docker") throw new HttpError(400, "Цей перекладач запускається вручну: скористайтеся «Токен вузла»");
    const s = await this.settings();
    const d = await this.docker();
    if (!it.sandbox) {
      const sbx = await d.create(s.nodeImage, SIZES[s.sandboxSize]);
      it.sandbox = { name: sbx.name, status: sbx.status ?? "creating" };
      await this.saveInterpreters(list);
    }
    // чекаємо, поки пісочниця отримає адресу виконання (до ~60 с)
    let status = it.sandbox.status;
    for (let i = 0; i < 20; i++) {
      const cur = await d.get(it.sandbox.name);
      status = cur.status ?? status;
      if (cur.failure?.message) throw new HttpError(502, `Docker: ${cur.failure.message}`);
      if (cur.core?.endpoint?.uri) break;
      await new Promise((r) => setTimeout(r, 3000));
    }
    const token = randomToken(32);
    it.tokenHash = await sha256hex(token);
    it.tokenSetAt = new Date().toISOString();
    it.sandbox.status = status;
    await this.saveInterpreters(list);
    const gw = this.env.GATEWAY_URL;
    if (!gw) throw new HttpError(400, "У воркері не задано GATEWAY_URL");
    await d.exec(it.sandbox.name, ["/opt/strila/start-node.sh"], { HUB_GW: `${gw}/node`, NODE_ID: it.id, NODE_TOKEN: token });
    await this.audit(email, "node.launch", `${it.id} ${it.sandbox.name}`);
    return { sandbox: it.sandbox };
  }

  /** Перетворює дію з панелі на команду вузлу. */
  private async nodeCommand(it: Interpreter, cmd: string, b: { on?: boolean; url?: string }, email: string): Promise<boolean> {
    const s = await this.settings();
    let msg: unknown;
    switch (cmd) {
      case "join":
        msg = { t: "join", url: b.url, name: it.zoomName };
        break;
      case "leave":
        msg = { t: "leave" };
        break;
      case "start": {
        const gemini = await this.secret("gemini");
        if (!gemini) throw new HttpError(400, "Спершу внесіть ключ Gemini у «Секрети»");
        msg = {
          t: "strila",
          cmd: {
            cmd: "start",
            settings: {
              backend: "gemini_key", model: s.model, source_lang: it.from, target_lang: it.to, direction: "forward",
              echo_target: false, session_strategy: s.strategy, use_compression: s.compression,
              rotate_soft_min: s.rotateSoftMin, rotate_hard_min: s.rotateHardMin,
              price_in_per_m: s.priceInPerM, price_out_per_m: s.priceOutPerM, audio_tokens_per_sec: s.tokensPerSec,
              input_kind: "device", input_device: "pulse:zoom_out.monitor", output_device: "pulse:strila_voice", monitor_device: "-",
              voice_enabled: true, overlay_enabled: false, floating_enabled: false, vmic_enabled: false,
              output_dir: "/home/strila/dialogues", export_formats: "html,md,srt",
            },
            secrets: { gemini_api_key: gemini },
          },
        };
        const ok = this.sendNode(it.id, msg);
        if (ok && it.mode === "manual") this.sendNode(it.id, { t: "strila", cmd: { cmd: "pause", on: true } });
        await this.audit(email, "node.start", it.id);
        return ok;
      }
      case "stop":
        msg = { t: "strila", cmd: { cmd: "stop" } };
        break;
      case "pause":
        msg = { t: "strila", cmd: { cmd: "pause", on: b.on !== false } };
        break;
      case "voice":
        msg = { t: "strila", cmd: { cmd: "voice", on: b.on !== false } };
        break;
      case "restart-zoom":
        msg = { t: "restart_zoom" };
        break;
      default:
        throw new HttpError(400, "Невідома команда");
    }
    const ok = this.sendNode(it.id, msg);
    if (cmd !== "pause" && cmd !== "voice") await this.audit(email, `node.${cmd}`, it.id);
    return ok;
  }

  // ---------------------------------------------------------------- вузли
  private async nodeConnect(req: Request): Promise<Response> {
    if (req.headers.get("upgrade")?.toLowerCase() !== "websocket") return json({ error: "websocket expected" }, 426);
    const id = req.headers.get("x-node-id") ?? "";
    const token = req.headers.get("x-node-token") ?? "";
    const it = (await this.interpreters()).find((x) => x.id === id);
    if (!it || !it.tokenHash || !token || !safeEqual(await sha256hex(token), it.tokenHash)) {
      await this.audit("node", "node.auth.fail", id.slice(0, 40));
      return json({ error: "unauthorized" }, 401);
    }
    for (const old of this.sockets("node", id)) old.close(4002, "replaced by a new connection");
    const pair = new WebSocketPair();
    this.ctx.acceptWebSocket(pair[1]);
    pair[1].serializeAttachment({ kind: "node", id } satisfies Attachment);
    const l = this.liveOf(id);
    l.connected = true;
    l.lastSeen = Date.now();
    this.scheduleState();
    return new Response(null, { status: 101, webSocket: pair[0] });
  }

  async webSocketMessage(ws: WebSocket, data: string | ArrayBuffer) {
    const a = ws.deserializeAttachment() as Attachment | null;
    if (!a) return;
    if (a.kind === "vnc") {
      // браузер → вузол: сирі байти RFB
      if (typeof data !== "string") this.nodeSocket(a.id)?.send(data);
      return;
    }
    if (a.kind === "node") {
      if (typeof data !== "string") {
        for (const v of this.sockets("vnc", a.id)) { try { v.send(data); } catch { /* */ } }
        return;
      }
      let msg: Record<string, unknown>;
      try { msg = JSON.parse(data); } catch { return; }
      const l = this.liveOf(a.id);
      l.lastSeen = Date.now();
      switch (msg.t) {
        case "hello":
          l.hello = msg;
          break;
        case "zoom":
          l.zoomRunning = !!msg.running;
          break;
        case "vnc_closed":
          for (const v of this.sockets("vnc", a.id)) v.close(1000, "node closed VNC");
          break;
        case "strila": {
          const ev = (msg.ev ?? {}) as Record<string, unknown>;
          switch (ev.ev) {
            case "state": l.strilaRunning = !!ev.running; if (!ev.running) l.partial = { src: "", tgt: "" }; break;
            case "status": l.status = { level: String(ev.level), text: clean(ev.text, 300) }; break;
            case "metrics": l.metrics = ev; break;
            case "levels": l.levels = { in: Number(ev.in), out: Number(ev.out) }; break;
            case "partial": {
              l.partial = l.partial ?? { src: "", tgt: "" };
              l.partial[ev.ch === "tgt" ? "tgt" : "src"] = clean(ev.text, 400);
              break;
            }
            case "line": {
              const line: Line = { t: Date.now(), node: a.id, ch: String(ev.ch), lang: String(ev.lang), text: clean(ev.text, 2000) };
              this.lines.push(line);
              if (this.lines.length > 400) this.lines.splice(0, this.lines.length - 400);
              this.broadcast({ t: "line", line });
              break;
            }
          }
          break;
        }
        case "flags":
          l.paused = !!msg.paused;
          l.voice = !!msg.voice;
          break;
      }
      this.scheduleState();
      return;
    }
    if (a.kind === "browser" && typeof data === "string" && data === "ping") ws.send("pong");
  }

  async webSocketClose(ws: WebSocket) {
    const a = ws.deserializeAttachment() as Attachment | null;
    if (!a) return;
    if (a.kind === "node") {
      const l = this.liveOf(a.id);
      l.connected = false;
      for (const v of this.sockets("vnc", a.id)) v.close(1001, "node disconnected");
      this.scheduleState();
    } else if (a.kind === "vnc") {
      if (this.sockets("vnc", a.id).filter((v) => v !== ws).length === 0) this.sendNode(a.id, { t: "vnc_close" });
    }
  }

  async webSocketError(ws: WebSocket) {
    await this.webSocketClose(ws);
  }
}

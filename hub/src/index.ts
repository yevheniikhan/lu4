// Воркер strila-hub: панель керування й API. Стоїть за Cloudflare Access; додатково сам перевіряє JWT Access,
// тож без правильно налаштованого Access API не відповідає (закрито за замовчуванням).
import { verifyAccessJwt } from "./crypto";
import type { Env } from "./hub";
export { Hub } from "./hub";

const SECURITY_HEADERS: Record<string, string> = {
  "content-security-policy":
    "default-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
  "x-content-type-options": "nosniff",
  "x-frame-options": "DENY",
  "referrer-policy": "no-referrer",
  "permissions-policy": "camera=(), microphone=(), geolocation=()",
  "strict-transport-security": "max-age=31536000",
};

function withHeaders(r: Response, extra: Record<string, string> = SECURITY_HEADERS): Response {
  if (r.status === 101) return r;
  const out = new Response(r.body, r);
  for (const [k, v] of Object.entries(extra)) out.headers.set(k, v);
  return out;
}

function err(status: number, error: string): Response {
  return withHeaders(new Response(JSON.stringify({ error }), { status, headers: { "content-type": "application/json; charset=utf-8" } }));
}

function cookie(req: Request, name: string): string | null {
  const c = req.headers.get("cookie") ?? "";
  for (const part of c.split(";")) {
    const [k, ...v] = part.trim().split("=");
    if (k === name) return v.join("=");
  }
  return null;
}

async function identify(req: Request, env: Env, url: URL): Promise<string> {
  const team = env.ACCESS_TEAM?.trim();
  const aud = env.ACCESS_AUD?.trim();
  if (!team || !aud) {
    // лише для локальної розробки (wrangler dev на localhost)
    if (env.DEV_ALLOW_LOCAL === "1" && (url.hostname === "localhost" || url.hostname === "127.0.0.1")) return "dev@localhost";
    throw new Error("Cloudflare Access не налаштовано: задайте ACCESS_TEAM і ACCESS_AUD у змінних воркера");
  }
  const token = req.headers.get("cf-access-jwt-assertion") ?? cookie(req, "CF_Authorization");
  if (!token) throw new Error("Немає токена Cloudflare Access");
  const id = await verifyAccessJwt(token, team, aud);
  return id.email;
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url);
    if (!url.pathname.startsWith("/api/")) {
      if (!env.ASSETS) return err(404, "not found");
      return withHeaders(await env.ASSETS.fetch(req));
    }
    if (!env.MASTER_KEY) return err(503, "У воркері не задано секрет MASTER_KEY");
    let email: string;
    try {
      email = await identify(req, env, url);
    } catch (e) {
      return err(401, e instanceof Error ? e.message : "unauthorized");
    }
    const isWs = req.headers.get("upgrade")?.toLowerCase() === "websocket";
    if (req.method !== "GET" && !isWs) {
      // захист від CSRF: лише власні запити панелі
      const origin = req.headers.get("origin");
      if (req.headers.get("x-strila") !== "1" || (origin && origin !== url.origin)) return err(403, "Запит відхилено (CSRF)");
    }
    if (isWs) {
      const origin = req.headers.get("origin");
      if (origin && origin !== url.origin) return err(403, "Чуже джерело WebSocket");
    }
    const headers = new Headers(req.headers);
    headers.delete("x-node-id");
    headers.delete("x-node-token");
    headers.set("x-strila-email", email);
    const stub = env.HUB.get(env.HUB.idFromName("main"));
    const res = await stub.fetch(new Request(req.url, { method: req.method, headers, body: req.body }));
    return withHeaders(res);
  },
} satisfies ExportedHandler<Env>;

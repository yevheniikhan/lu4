// Воркер strila-gw: єдина публічна точка для вузлів-перекладачів. Приймає лише WebSocket /node
// з токеном вузла; усе інше — 404. Токен перевіряє Durable Object (зберігається лише його хеш).
import type { Env } from "./hub";

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url);
    if (url.pathname !== "/node" || req.headers.get("upgrade")?.toLowerCase() !== "websocket") {
      return new Response("not found", { status: 404 });
    }
    const auth = req.headers.get("authorization") ?? "";
    const token = auth.startsWith("Bearer ") ? auth.slice(7).trim() : "";
    const id = (req.headers.get("x-node-id") ?? "").trim();
    if (!token || !/^[a-z0-9-]{4,40}$/.test(id)) return new Response("unauthorized", { status: 401 });
    const headers = new Headers();
    headers.set("upgrade", "websocket");
    headers.set("x-node-id", id);
    headers.set("x-node-token", token);
    const stub = env.HUB.get(env.HUB.idFromName("main"));
    return stub.fetch(new Request("https://hub.internal/node", { method: "GET", headers }));
  },
} satisfies ExportedHandler<Env>;

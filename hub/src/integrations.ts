// Зовнішні служби: Docker Cloud Sandboxes (запуск вузлів) і OpenMail (поштові скриньки перекладачів).
// Обидві викликаються лише з хаба; ключі передаються сюди розшифрованими й ніде не зберігаються.

export class ServiceError extends Error {
  constructor(public service: string, message: string, public status = 0) {
    super(`${service}: ${message}`);
  }
}

async function readError(r: Response): Promise<string> {
  const t = await r.text().catch(() => "");
  try {
    const j = JSON.parse(t);
    return String(j.message ?? j.error ?? j.detail ?? t).slice(0, 300);
  } catch {
    return t.slice(0, 300) || r.statusText;
  }
}

// ------------------------------------------------------------------ Docker Cloud Sandboxes
const HUB_TOKEN_URL = "https://hub.docker.com/v2/auth/token";
const SBX_API = "https://connect.docker.com/sandboxes";

export interface SandboxSize {
  cpus: number;
  memoryMib: number;
}

export const SIZES: Record<string, SandboxSize> = {
  micro: { cpus: 1, memoryMib: 2048 },
  small: { cpus: 2, memoryMib: 4096 },
  medium: { cpus: 4, memoryMib: 8192 },
};

export class DockerSandboxes {
  private token: string | null = null;
  constructor(private dockerId: string, private pat: string) {}

  private async auth(): Promise<string> {
    if (this.token) return this.token;
    const r = await fetch(HUB_TOKEN_URL, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ identifier: this.dockerId, secret: this.pat }),
    });
    if (!r.ok) throw new ServiceError("Docker Hub", await readError(r), r.status);
    const j = (await r.json()) as { access_token?: string };
    if (!j.access_token) throw new ServiceError("Docker Hub", "no access_token in response");
    this.token = j.access_token;
    return this.token;
  }

  private async call<T>(method: string, path: string, body?: unknown, base = SBX_API, token?: string): Promise<T> {
    const r = await fetch(base + path, {
      method,
      headers: { authorization: `Bearer ${token ?? (await this.auth())}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!r.ok) throw new ServiceError("Docker Sandboxes", await readError(r), r.status);
    if (r.status === 204) return undefined as T;
    return (await r.json()) as T;
  }

  /** Створює пісочницю з образу вузла; повертає її ім'я ("sandboxes/<uid>") і стан. */
  async create(imageRef: string, size: SandboxSize): Promise<{ name: string; status?: string }> {
    return this.call("POST", "/v1/sandboxes", { imageRef, resources: size });
  }

  async get(name: string): Promise<{ name: string; status?: string; failure?: { message?: string }; core?: { endpoint?: { uri?: string } } }> {
    return this.call("GET", `/v1/${name}`);
  }

  async remove(name: string): Promise<void> {
    await this.call("DELETE", `/v1/${name}`);
  }

  /** Запускає команду всередині пісочниці (тут: старт вузла зі змінними середовища). */
  async exec(name: string, cmd: string[], env: Record<string, string>): Promise<{ exitCode?: number }> {
    const sbx = await this.get(name);
    const uri = sbx.core?.endpoint?.uri;
    if (!uri) throw new ServiceError("Docker Sandboxes", `sandbox ${name} has no endpoint yet (status ${sbx.status ?? "?"})`);
    const cred = await this.call<{ token: string }>("POST", `/v1/${name}/endpoint-credentials`, { permissions: ["sandboxesExec"] });
    return this.call("POST", "/v1/processes/exec", { cmd, env }, uri, cred.token);
  }
}

// ------------------------------------------------------------------ OpenMail
const OPENMAIL_API = "https://api.openmail.sh";

export interface MailMessage {
  id: string;
  from: string;
  subject: string;
  text: string;
  at: string;
}

export class OpenMail {
  constructor(private key: string) {}

  private async call<T>(method: string, path: string, body?: unknown): Promise<T> {
    const r = await fetch(OPENMAIL_API + path, {
      method,
      headers: {
        authorization: `Bearer ${this.key}`,
        "content-type": "application/json",
        "x-openmail-client": "strila-hub",
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!r.ok) throw new ServiceError("OpenMail", await readError(r), r.status);
    return (await r.json()) as T;
  }

  async listInboxes(): Promise<{ id: string; address: string }[]> {
    const j = await this.call<unknown>("GET", "/v1/inboxes");
    const arr = (Array.isArray(j) ? j : ((j as Record<string, unknown>).inboxes ?? (j as Record<string, unknown>).data ?? [])) as Record<string, unknown>[];
    return arr.map((x) => ({ id: String(x.id ?? x.inboxId ?? ""), address: String(x.address ?? x.email ?? "") }));
  }

  async createInbox(mailboxName: string, displayName: string): Promise<{ id: string; address: string }> {
    const x = await this.call<Record<string, unknown>>("POST", "/v1/inboxes", { mailboxName, displayName });
    const inbox = (x.inbox ?? x) as Record<string, unknown>;
    return { id: String(inbox.id ?? ""), address: String(inbox.address ?? inbox.email ?? "") };
  }

  async recent(inboxId: string, limit = 10): Promise<MailMessage[]> {
    const j = await this.call<unknown>("GET", `/v1/inboxes/${encodeURIComponent(inboxId)}/messages?direction=inbound&limit=${limit}`);
    const arr = (Array.isArray(j) ? j : ((j as Record<string, unknown>).messages ?? (j as Record<string, unknown>).data ?? [])) as Record<string, unknown>[];
    return arr.map((m) => {
      const from = m.from as unknown;
      return {
        id: String(m.id ?? ""),
        from: typeof from === "string" ? from : String((from as Record<string, unknown> | undefined)?.address ?? ""),
        subject: String(m.subject ?? ""),
        text: String(m.text ?? m.textBody ?? m.preview ?? m.snippet ?? "").slice(0, 2000),
        at: String(m.receivedAt ?? m.createdAt ?? m.date ?? ""),
      };
    });
  }
}

/** Шукає в листі від Zoom одноразовий код (6 цифр). */
export function extractCode(m: MailMessage): string | null {
  if (!/zoom/i.test(m.from + " " + m.subject)) return null;
  const hit = (m.subject + "\n" + m.text).match(/\b(\d{6})\b/);
  return hit ? hit[1] : null;
}

// Криптографія хаба: шифрування секретів (AES-256-GCM), хеші токенів, TOTP (RFC 6238),
// перевірка JWT Cloudflare Access (RS256). Лише WebCrypto, без сторонніх бібліотек.

const enc = new TextEncoder();
const dec = new TextDecoder();

export function b64(bytes: ArrayBuffer | Uint8Array): string {
  const u = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let s = "";
  for (const c of u) s += String.fromCharCode(c);
  return btoa(s);
}

export function unb64(s: string): Uint8Array {
  const bin = atob(s);
  const u = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
  return u;
}

function b64urlToBytes(s: string): Uint8Array {
  s = s.replace(/-/g, "+").replace(/_/g, "/");
  while (s.length % 4) s += "=";
  return unb64(s);
}

export function randomToken(bytes = 32): string {
  const u = crypto.getRandomValues(new Uint8Array(bytes));
  return b64(u).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export async function sha256hex(s: string): Promise<string> {
  const h = await crypto.subtle.digest("SHA-256", enc.encode(s));
  return [...new Uint8Array(h)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Порівняння без витоку часу. */
export function safeEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let r = 0;
  for (let i = 0; i < a.length; i++) r |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return r === 0;
}

// ------------------------------------------------------------------ секрети
let masterKeyCache: { raw: string; key: CryptoKey } | null = null;

async function masterKey(raw: string): Promise<CryptoKey> {
  if (masterKeyCache && masterKeyCache.raw === raw) return masterKeyCache.key;
  const bytes = unb64(raw.trim());
  if (bytes.length !== 32) throw new Error("MASTER_KEY must be 32 random bytes in base64");
  const key = await crypto.subtle.importKey("raw", bytes, "AES-GCM", false, ["encrypt", "decrypt"]);
  masterKeyCache = { raw, key };
  return key;
}

/** Шифрує значення; ім'я секрету входить у AAD, тож шифротекст не можна підставити під інше ім'я. */
export async function sealSecret(master: string, name: string, value: string): Promise<string> {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const ct = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: enc.encode(name) }, await masterKey(master), enc.encode(value));
  return `v1.${b64(iv)}.${b64(ct)}`;
}

export async function openSecret(master: string, name: string, sealed: string): Promise<string> {
  const [v, iv, ct] = sealed.split(".");
  if (v !== "v1" || !iv || !ct) throw new Error("bad sealed secret");
  const pt = await crypto.subtle.decrypt({ name: "AES-GCM", iv: unb64(iv), additionalData: enc.encode(name) }, await masterKey(master), unb64(ct));
  return dec.decode(pt);
}

// ------------------------------------------------------------------ TOTP
function base32Decode(s: string): Uint8Array {
  const alpha = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  const clean = s.toUpperCase().replace(/[^A-Z2-7]/g, "");
  let bits = 0, value = 0;
  const out: number[] = [];
  for (const ch of clean) {
    value = (value << 5) | alpha.indexOf(ch);
    bits += 5;
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return new Uint8Array(out);
}

/** Поточний шестизначний код TOTP (SHA-1, 30 с) і скільки секунд він ще дійсний. */
export async function totp(secretBase32: string, now = Date.now()): Promise<{ code: string; remaining: number }> {
  const step = 30;
  const counter = Math.floor(now / 1000 / step);
  const msg = new Uint8Array(8);
  new DataView(msg.buffer).setUint32(4, counter);
  new DataView(msg.buffer).setUint32(0, Math.floor(counter / 2 ** 32));
  const key = await crypto.subtle.importKey("raw", base32Decode(secretBase32), { name: "HMAC", hash: "SHA-1" }, false, ["sign"]);
  const h = new Uint8Array(await crypto.subtle.sign("HMAC", key, msg));
  const off = h[h.length - 1] & 0x0f;
  const bin = ((h[off] & 0x7f) << 24) | (h[off + 1] << 16) | (h[off + 2] << 8) | h[off + 3];
  return { code: String(bin % 1_000_000).padStart(6, "0"), remaining: step - (Math.floor(now / 1000) % step) };
}

// ------------------------------------------------------------------ Cloudflare Access
type Jwk = JsonWebKey & { kid?: string };
let jwksCache: { team: string; at: number; keys: Jwk[] } | null = null;

async function accessKeys(team: string): Promise<Jwk[]> {
  if (jwksCache && jwksCache.team === team && Date.now() - jwksCache.at < 3600_000) return jwksCache.keys;
  const r = await fetch(`https://${team}/cdn-cgi/access/certs`);
  if (!r.ok) throw new Error(`Access certs: HTTP ${r.status}`);
  const j = (await r.json()) as { keys: Jwk[] };
  jwksCache = { team, at: Date.now(), keys: j.keys };
  return j.keys;
}

export interface AccessIdentity {
  email: string;
  sub: string;
}

/**
 * Перевіряє заголовок Cf-Access-Jwt-Assertion: підпис RS256 ключем команди, aud, iss і строк дії.
 * team — "<назва>.cloudflareaccess.com", aud — тег AUD застосунку Access.
 */
export async function verifyAccessJwt(token: string, team: string, aud: string): Promise<AccessIdentity> {
  const parts = token.split(".");
  if (parts.length !== 3) throw new Error("malformed token");
  const header = JSON.parse(dec.decode(b64urlToBytes(parts[0])));
  const payload = JSON.parse(dec.decode(b64urlToBytes(parts[1])));
  if (header.alg !== "RS256") throw new Error("unexpected alg");
  const keys = await accessKeys(team);
  const jwk = keys.find((k) => k.kid === header.kid);
  if (!jwk) throw new Error("unknown key id");
  const key = await crypto.subtle.importKey("jwk", jwk, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["verify"]);
  const ok = await crypto.subtle.verify("RSASSA-PKCS1-v1_5", key, b64urlToBytes(parts[2]), enc.encode(`${parts[0]}.${parts[1]}`));
  if (!ok) throw new Error("bad signature");
  const now = Math.floor(Date.now() / 1000);
  if (typeof payload.exp !== "number" || payload.exp < now - 30) throw new Error("expired");
  if (typeof payload.nbf === "number" && payload.nbf > now + 30) throw new Error("not yet valid");
  const auds: string[] = Array.isArray(payload.aud) ? payload.aud : [payload.aud];
  if (!auds.includes(aud)) throw new Error("wrong audience");
  if (payload.iss !== `https://${team}`) throw new Error("wrong issuer");
  if (!payload.email) throw new Error("no email (service tokens are not allowed here)");
  return { email: String(payload.email).toLowerCase(), sub: String(payload.sub ?? "") };
}

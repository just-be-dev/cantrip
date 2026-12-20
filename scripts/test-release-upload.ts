/**
 * Exercises the site's multipart release upload (site/src/pages/api/releases/[version]/upload.ts)
 * against a local `alchemy dev` site: a zip bigger than Cloudflare's 100 MB request limit goes up
 * in parts and comes back byte-identical, and a failed or aborted upload leaves latest.json alone.
 *
 *   mise run site &   # note the port it serves on
 *   CANTRIP_SITE=http://localhost:1337 \
 *   CANTRIP_RELEASE_TOKEN=<.alchemy/state/cantrip/<stage>/ReleaseToken.json's text> \
 *   bun scripts/test-release-upload.ts
 *
 * It publishes throwaway versions (test-<time>-…) into the local bucket.
 */
const site = (process.env.CANTRIP_SITE ?? "http://localhost:1337").replace(/\/$/, "");
const token = process.env.CANTRIP_RELEASE_TOKEN ?? "";
if (!token) throw new Error("set CANTRIP_RELEASE_TOKEN");

const auth = { authorization: `Bearer ${token}` };
const partSize = 50 * 1024 * 1024;
const run = `test-${Date.now()}`;

const hex = (bytes: ArrayBuffer | Uint8Array) => new Bun.CryptoHasher("sha256").update(bytes).digest("hex");

const call = async (method: string, url: string, body?: BodyInit, type?: string) => {
  const response = await fetch(url, {
    method,
    body,
    headers: { ...auth, ...(type ? { "content-type": type } : {}) },
  });
  const text = await response.text();
  return { status: response.status, body: text ? (JSON.parse(text) as Record<string, unknown>) : {} };
};

const latest = async () => (await fetch(`${site}/latest.json`)).text();

const check = (ok: boolean, what: string) => {
  if (!ok) throw new Error(`✗ ${what}`);
  console.log(`✓ ${what}`);
};

const upload = async (version: string, data: Uint8Array) => {
  const endpoint = `${site}/api/releases/${version}/upload`;
  const created = await call("POST", endpoint);
  check(created.status === 201, `${version}: upload started`);
  const query = `uploadId=${encodeURIComponent(String(created.body.uploadId))}`;
  const parts: { partNumber: number; etag: string }[] = [];
  for (let offset = 0, n = 1; offset < data.length; offset += partSize, n++) {
    const part = await call("PUT", `${endpoint}?${query}&part=${n}`, data.subarray(offset, offset + partSize));
    check(part.status === 200, `${version}: part ${n} uploaded`);
    parts.push({ partNumber: n, etag: String(part.body.etag) });
  }
  return { endpoint, query, parts };
};

const complete = (u: Awaited<ReturnType<typeof upload>>, sha256: string, size: number) =>
  call("POST", `${u.endpoint}?${u.query}`, JSON.stringify({ parts: u.parts, sha256, size, arch: "arm64" }), "application/json");

// 1. Bigger than a request may be: up in three parts, back byte for byte.
const data = new Uint8Array(120 * 1024 * 1024 + 12345);
for (let i = 0; i < data.length; i += 65536) crypto.getRandomValues(data.subarray(i, i + 65536));
const sha256 = hex(data);
const good = `${run}-big`;
const u = await upload(good, data);
const done = await complete(u, sha256, data.length);
check(done.status === 201, `${good}: completed (${(data.length / 1e6).toFixed(1)} MB in ${u.parts.length} parts)`);
const offered = JSON.parse(await latest()) as { version: string; sha256: string; file: string };
check(offered.version === good && offered.sha256 === sha256, "latest.json offers it");
const downloaded = new Uint8Array(await (await fetch(`${site}/download/${offered.file}`)).arrayBuffer());
check(downloaded.length === data.length && hex(downloaded) === sha256, "the download is byte-identical");
check((await call("POST", u.endpoint)).status === 409, "publishing it again is a 409");

// 2. Aborted: latest.json stays, and nothing is published.
const before = await latest();
const aborted = `${run}-aborted`;
const a = await upload(aborted, data.subarray(0, 6 * 1024 * 1024));
check((await call("DELETE", `${a.endpoint}?${a.query}`)).status === 204, `${aborted}: aborted`);
check((await complete(a, hex(data.subarray(0, 6 * 1024 * 1024)), 6 * 1024 * 1024)).status !== 201, `${aborted}: can't complete after abort`);
check((await latest()) === before, "latest.json unchanged after an abort");
check((await fetch(`${site}/download/Cantrip-${aborted}.zip`)).status === 404, "the aborted zip isn't there");

// 3. A zip that doesn't match its checksum: deleted, latest.json stays.
const bad = `${run}-bad`;
const b = await upload(bad, data.subarray(0, 6 * 1024 * 1024));
const wrong = await complete(b, "0".repeat(64), 6 * 1024 * 1024);
check(wrong.status === 422, `${bad}: a wrong sha256 is refused (${wrong.status})`);
check((await latest()) === before, "latest.json unchanged after a bad checksum");
check((await fetch(`${site}/download/Cantrip-${bad}.zip`)).status === 404, "the bad zip was deleted");

// 4. Nobody else may.
const stranger = await fetch(`${site}/api/releases/${run}-x/upload`, { method: "POST", headers: { authorization: "Bearer nope" } });
check(stranger.status === 401, "a wrong token is refused");

console.log("all good");

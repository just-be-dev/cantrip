/**
 * Publishes a release in parts, so a zip may be bigger than the 100 MB
 * Cloudflare allows a request body: an R2 multipart upload driven through
 * the site. scripts/release.sh is the client; the release workflow
 * (.github/workflows/release.yml) runs it on every push to main. Every
 * request needs `Authorization: Bearer <token>` (who may: lib/publish.ts).
 *
 *   POST   /api/releases/<version>/upload
 *          → 201 { uploadId }, or 409 if the version is already published
 *   PUT    /api/releases/<version>/upload?uploadId=…&part=<n>   (n from 1; a part per request)
 *          → 200 { partNumber, etag }
 *   POST   /api/releases/<version>/upload?uploadId=…
 *          { parts: [{ partNumber, etag }], sha256, size, arch, minimumSystemVersion, commit }
 *          → 201 the Release, now in latest.json
 *   DELETE /api/releases/<version>/upload?uploadId=…   → 204, the parts are dropped
 *
 * Every part but the last must be the same size, at least 5 MiB (R2's rule).
 * Completing assembles `releases/Cantrip-<version>.zip`, reads it back and
 * checks its SHA-256 and size; only then does latest.json point at it. A zip
 * that doesn't match is deleted and latest.json is left alone, as it is by
 * an upload that fails or is aborted: the release on offer is always whole.
 * R2 drops parts of an upload nobody completes after a week.
 */
import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { authorize, json, offer, validSha256, validVersion } from "../../../../lib/publish.ts";
import { releaseKey, type Release } from "../../../../lib/releases.ts";

export const prerender = false;

interface Completion {
  readonly parts: ReadonlyArray<{ readonly partNumber: number; readonly etag: string }>;
  readonly sha256: string;
  readonly size: number;
  readonly arch?: string;
  readonly minimumSystemVersion?: string;
  readonly commit?: string;
}

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** The request's version, zip key and upload id, once it's allowed to publish. */
const begin = async (
  request: Request,
  version: string | undefined,
): Promise<
  | { ok: false; response: Response }
  | { ok: true; commit?: string; version: string; file: string; key: string; uploadId?: string }
> => {
  const auth = await authorize(request);
  if (!auth.ok) return { ok: false, response: json({ error: `unauthorized: ${auth.error}` }, 401) };
  if (!validVersion(version)) return { ok: false, response: json({ error: "bad version" }, 400) };
  const file = `Cantrip-${version}.zip`;
  const uploadId = new URL(request.url).searchParams.get("uploadId") ?? undefined;
  return { ok: true, commit: auth.commit, version, file, key: releaseKey(file), uploadId };
};

const sha256Of = async (key: string) => {
  const object = await env.RELEASES.get(key);
  if (object === null) return undefined;
  // workerd's, on `crypto`; the DOM lib's Crypto type doesn't know it.
  const workers = crypto as Crypto & { DigestStream: typeof DigestStream };
  const digest = new workers.DigestStream("SHA-256");
  await object.body.pipeTo(digest);
  const hex = [...new Uint8Array(await digest.digest)]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  return { sha256: hex, size: object.size };
};

export const POST: APIRoute = async ({ request, params }) => {
  const start = await begin(request, params.version);
  if (!start.ok) return start.response;
  const { commit, version, file, key, uploadId } = start;
  const published = async () => (await env.RELEASES.head(key)) !== null;

  if (uploadId === undefined) {
    if (await published()) return json({ error: `${version} is already published` }, 409);
    const upload = await env.RELEASES.createMultipartUpload(key, {
      httpMetadata: { contentType: "application/zip" },
    });
    return json({ uploadId: upload.uploadId }, 201);
  }

  let body: Completion;
  try {
    body = (await request.json()) as Completion;
  } catch {
    return json({ error: "expected JSON" }, 400);
  }
  const sha256 = String(body.sha256 ?? "").toLowerCase();
  if (!validSha256(sha256)) return json({ error: "sha256 is required" }, 400);
  if (!Number.isSafeInteger(body.size) || body.size <= 0) {
    return json({ error: "size is required" }, 400);
  }
  if (!Array.isArray(body.parts) || body.parts.length === 0) {
    return json({ error: "parts are required" }, 400);
  }

  const upload = env.RELEASES.resumeMultipartUpload(key, uploadId);
  // Someone published this version meanwhile: keep theirs.
  if (await published()) {
    await upload.abort().catch(() => {});
    return json({ error: `${version} is already published` }, 409);
  }
  try {
    await upload.complete(body.parts.map(({ partNumber, etag }) => ({ partNumber, etag })));
  } catch (error) {
    return json({ error: `completing the upload failed: ${message(error)}` }, 400);
  }

  const written = await sha256Of(key);
  if (written === undefined || written.sha256 !== sha256 || written.size !== body.size) {
    await env.RELEASES.delete(key);
    return json(
      {
        error: "the assembled zip doesn't match; it was deleted",
        expected: { sha256, size: body.size },
        got: written ?? null,
      },
      422,
    );
  }

  const release: Release = {
    version,
    file,
    sha256,
    size: written.size,
    arch: body.arch ?? "arm64",
    minimumSystemVersion: body.minimumSystemVersion ?? "15.0",
    // From GitHub's signed claims when there are some, not the request's say-so.
    commit: commit ?? body.commit ?? "",
    publishedAt: new Date().toISOString(),
  };
  await offer(release);
  return json(release, 201);
};

export const PUT: APIRoute = async ({ request, params }) => {
  const start = await begin(request, params.version);
  if (!start.ok) return start.response;
  const { key, uploadId } = start;
  if (uploadId === undefined) return json({ error: "uploadId is required" }, 400);
  const part = Number(new URL(request.url).searchParams.get("part"));
  if (!Number.isInteger(part) || part < 1 || part > 10000) {
    return json({ error: "part must be 1 to 10000" }, 400);
  }
  if (request.body === null) return json({ error: "empty body" }, 400);
  try {
    const uploaded = await env.RELEASES.resumeMultipartUpload(key, uploadId).uploadPart(
      part,
      request.body,
    );
    return json({ partNumber: uploaded.partNumber, etag: uploaded.etag });
  } catch (error) {
    return json({ error: `uploading part ${part} failed: ${message(error)}` }, 400);
  }
};

export const DELETE: APIRoute = async ({ request, params }) => {
  const start = await begin(request, params.version);
  if (!start.ok) return start.response;
  const { key, uploadId } = start;
  if (uploadId === undefined) return json({ error: "uploadId is required" }, 400);
  try {
    await env.RELEASES.resumeMultipartUpload(key, uploadId).abort();
  } catch (error) {
    return json({ error: `aborting failed: ${message(error)}` }, 400);
  }
  return new Response(null, { status: 204 });
};

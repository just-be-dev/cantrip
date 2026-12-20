/**
 * Publishes a release: `PUT /api/releases/<version>` with the zipped
 * Cantrip.app as the body, `Authorization: Bearer <token>`, and
 *
 *   x-cantrip-sha256       the zip's SHA-256 (R2 refuses a body that doesn't match)
 *   x-cantrip-commit       the commit it was built from
 *   x-cantrip-arch         e.g. arm64
 *   x-cantrip-min-macos    Info.plist's LSMinimumSystemVersion
 *
 * The zip goes to `releases/Cantrip-<version>.zip` and latest.json then
 * points at it.
 *
 * One request carries the whole zip, so this only takes zips under
 * Cloudflare's 100 MB body limit. scripts/release.sh uploads in parts
 * instead (./[version]/upload.ts); this stays for small zips and older
 * clients. Who may publish: lib/publish.ts.
 *
 * A version that's already published answers 409 and changes nothing.
 */
import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";
import { authorize, json, offer, validSha256, validVersion } from "../../../lib/publish.ts";
import { releaseKey, type Release } from "../../../lib/releases.ts";

export const prerender = false;

export const PUT: APIRoute = async ({ request, params }) => {
  const auth = await authorize(request);
  if (!auth.ok) return json({ error: `unauthorized: ${auth.error}` }, 401);

  const version = params.version;
  if (!validVersion(version)) return json({ error: "bad version" }, 400);

  const sha256 = request.headers.get("x-cantrip-sha256")?.toLowerCase() ?? "";
  if (!validSha256(sha256)) return json({ error: "x-cantrip-sha256 is required" }, 400);
  if (request.body === null) return json({ error: "empty body" }, 400);

  const file = `Cantrip-${version}.zip`;
  if ((await env.RELEASES.head(releaseKey(file))) !== null) {
    return json({ error: `${version} is already published` }, 409);
  }
  const object = await env.RELEASES.put(releaseKey(file), request.body, {
    sha256,
    httpMetadata: { contentType: "application/zip" },
  });
  if (object === null) return json({ error: "upload failed" }, 500);

  const release: Release = {
    version,
    file,
    sha256,
    size: object.size,
    arch: request.headers.get("x-cantrip-arch") ?? "arm64",
    minimumSystemVersion: request.headers.get("x-cantrip-min-macos") ?? "15.0",
    // From GitHub's signed claims when there are some, not the request's say-so.
    commit: auth.commit ?? request.headers.get("x-cantrip-commit") ?? "",
    publishedAt: new Date().toISOString(),
  };
  await offer(release);
  return json(release, 201);
};

/**
 * What the release routes share: who may publish, and the answers they give.
 *
 * The token is the release workflow's GitHub OIDC token (see github-oidc.ts):
 * only that workflow, on main of the repo the stack names, can publish, and
 * nothing secret is stored. Under `alchemy dev` there's no GitHub, so a local
 * stack binds RELEASE_TOKEN instead and that is accepted.
 */
import { env } from "cloudflare:workers";
import { verify } from "./github-oidc.ts";
import { latestKey, type Release } from "./releases.ts";

const digest = async (text: string) =>
  new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));

/** Compares digests of the two tokens in constant time, so the check leaks neither. */
const sameToken = async (given: string, expected: string) => {
  const [a, b] = await Promise.all([digest(given), digest(expected)]);
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i]! ^ b[i]!;
  return diff === 0;
};

/** Who's publishing: the commit they built, or why they may not. */
export const authorize = async (
  request: Request,
): Promise<{ ok: true; commit?: string } | { ok: false; error: string }> => {
  const given = request.headers.get("authorization")?.replace(/^Bearer\s+/i, "") ?? "";
  if (!given) return { ok: false, error: "missing token" };
  if (env.RELEASE_TOKEN) {
    return (await sameToken(given, env.RELEASE_TOKEN))
      ? { ok: true }
      : { ok: false, error: "bad token" };
  }
  if (!env.RELEASE_GITHUB_REPOSITORY) return { ok: false, error: "publishing is off here" };
  const result = await verify(given, {
    audience: new URL(request.url).origin,
    repository: env.RELEASE_GITHUB_REPOSITORY,
    workflow: ".github/workflows/release.yml",
    ref: "refs/heads/main",
  });
  return result.ok ? { ok: true, commit: result.claims.sha } : result;
};

export const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body, null, 2), {
    status,
    headers: { "content-type": "application/json" },
  });

/** A version as a release names it, e.g. `0.1.0-0da9964`. */
export const validVersion = (version: string | undefined): version is string =>
  version !== undefined && /^[\w.+-]+$/.test(version);

export const validSha256 = (sha256: string) => /^[0-9a-f]{64}$/.test(sha256);

/** Makes a release the one on offer. Only once its zip is whole and checked. */
export const offer = (release: Release) =>
  env.RELEASES.put(latestKey, JSON.stringify(release, null, 2), {
    httpMetadata: { contentType: "application/json" },
  });

/**
 * Signing the agent in with the Claude CLI's login (Claude Code), so it runs on the user's
 * Claude subscription with no API key of its own.
 *
 * The token comes from, in order: `CLAUDE_CODE_OAUTH_TOKEN` (what `claude setup-token`
 * prints), the CLI's credentials in the login keychain ("Claude Code-credentials"), or its
 * `~/.claude/.credentials.json`. Cantrip only reads them, never refreshes them itself: the
 * refresh token rotates, so refreshing here would sign the CLI out. When the access token has
 * expired, the CLI is run (`claude auth status`, then a one-line `claude -p`) to refresh it.
 *
 * Requests made with the token carry it as a Bearer with the OAuth beta, and their system
 * prompt opens with Claude Code's identity, without which the API turns them away.
 */
import * as Effect from "effect/Effect"
import * as HttpBody from "effect/http/HttpBody"
import * as HttpClient from "effect/http/HttpClient"
import * as HttpClientError from "effect/http/HttpClientError"
import * as HttpClientRequest from "effect/http/HttpClientRequest"
import * as Schema from "effect/Schema"
import * as Semaphore from "effect/Semaphore"
import { AgentUnavailable } from "../host/Agent.ts"

const IDENTITY = "You are Claude Code, Anthropic's official CLI for Claude."
const OAUTH_BETA = "oauth-2025-04-20"
/** A token this close to expiring is treated as expired. */
const MARGIN_MS = 2 * 60_000
/** How long a token read from the keychain is trusted before it's read again. */
const REREAD_MS = 5 * 60_000

const home = process.env.HOME ?? "/"

const Credentials = Schema.fromJsonString(Schema.Struct({
  claudeAiOauth: Schema.optionalKey(Schema.Struct({
    accessToken: Schema.String,
    expiresAt: Schema.optionalKey(Schema.Finite)
  }))
}))
const decodeCredentials = Schema.decodeUnknownOption(Credentials)

interface Token {
  readonly value: string
  /** Epoch ms; undefined for a token that doesn't say (a long-lived one). */
  readonly expiresAt: number | undefined
}

const run = async (argv: ReadonlyArray<string>, timeout: number) => {
  try {
    const child = Bun.spawn([...argv], { stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout, cwd: home })
    const out = await new Response(child.stdout).text()
    return (await child.exited) === 0 ? out : undefined
  } catch {
    return undefined
  }
}

const parse = (text: string | undefined): Token | undefined => {
  if (text === undefined) return undefined
  const decoded = decodeCredentials(text.trim())
  const oauth = decoded._tag === "Some" ? decoded.value.claudeAiOauth : undefined
  return oauth ? { value: oauth.accessToken, expiresAt: oauth.expiresAt } : undefined
}

/** The CLI's stored login, from the keychain (macOS) or its credentials file. */
const stored = async (): Promise<Token | undefined> => {
  const keychain = parse(await run(["/usr/bin/security", "find-generic-password", "-s", "Claude Code-credentials", "-w"], 5_000))
  if (keychain) return keychain
  const file = Bun.file(`${process.env.CLAUDE_CONFIG_DIR ?? `${home}/.claude`}/.credentials.json`)
  return (await file.exists()) ? parse(await file.text()) : undefined
}

const fresh = (token: Token | undefined): token is Token =>
  token !== undefined && (token.expiresAt === undefined || token.expiresAt - MARGIN_MS > Date.now())

/** The `claude` executable: on PATH (the app gives the host the usual places), or its installer's. */
const claudeBin = () => Bun.which("claude") ?? `${home}/.local/bin/claude`

/** Has the CLI refresh its login, cheaply first. */
const refresh = async (): Promise<Token | undefined> => {
  await run([claudeBin(), "auth", "status", "--json"], 20_000)
  const after = await stored()
  if (fresh(after)) return after
  await run([claudeBin(), "-p", "Reply with just: ok", "--model", "haiku"], 90_000)
  return stored()
}

/** A source of the current token, read once and then again as it ages. */
export const claudeToken = Effect.gen(function*() {
  const lock = yield* Semaphore.make(1)
  let cached: { readonly token: Token; readonly readAt: number } | undefined
  const unavailable = (message: string) => new AgentUnavailable({ message })
  return lock.withPermit(Effect.gen(function*() {
    const fromEnv = process.env.CLAUDE_CODE_OAUTH_TOKEN?.trim()
    if (fromEnv) return fromEnv
    if (cached && fresh(cached.token) && Date.now() - cached.readAt < REREAD_MS) return cached.token.value
    let token = yield* Effect.promise(stored)
    if (token === undefined) {
      return yield* unavailable(
        "Sign in to the Claude CLI (`claude auth login`), or set an API key under \"agent\" in config.json"
      )
    }
    if (!fresh(token)) token = yield* Effect.promise(refresh)
    if (!fresh(token)) {
      return yield* unavailable("The Claude CLI's login has expired; run `claude` once to renew it")
    }
    cached = { token, readAt: Date.now() }
    return token.value
  }))
})

// ── Requests ────────────────────────────────────────────────────────────────

const SystemBlock = Schema.Struct({ type: Schema.String, text: Schema.optionalKey(Schema.String) })
const Payload = Schema.Struct({
  system: Schema.optionalKey(Schema.Union([Schema.String, Schema.Array(Schema.Json)]))
})
const decodePayload = Schema.decodeUnknownOption(Payload)
const decodeBlock = Schema.decodeUnknownOption(SystemBlock)

const identityFirst = (system: string | ReadonlyArray<Schema.Json> | undefined): ReadonlyArray<Schema.Json> => {
  const identity = { type: "text", text: IDENTITY }
  if (system === undefined) return [identity]
  if (typeof system === "string") return [identity, { type: "text", text: system }]
  const first = system[0] === undefined ? undefined : decodeBlock(system[0])
  return first?._tag === "Some" && first.value.text === IDENTITY ? system : [identity, ...system]
}

/** Opens a Messages request's system prompt with Claude Code's identity. */
const withIdentity = (request: HttpClientRequest.HttpClientRequest) => {
  const body = request.body
  if (body._tag !== "Uint8Array" || !body.contentType.includes("json")) return request
  const text = body.text ?? new TextDecoder().decode(body.body)
  let json: unknown
  try {
    json = JSON.parse(text)
  } catch {
    return request
  }
  const payload = decodePayload(json)
  if (payload._tag === "None" || typeof json !== "object" || json === null) return request
  const rewritten = { ...json, system: identityFirst(payload.value.system) }
  return HttpClientRequest.setBody(request, HttpBody.text(JSON.stringify(rewritten), body.contentType))
}

/** Signs `request` with `token` in place of an API key. */
const signed = (request: HttpClientRequest.HttpClientRequest, token: string) => {
  const betas = (request.headers["anthropic-beta"] ?? "").split(",").map((b) => b.trim()).filter((b) => b !== "")
  return withIdentity(request).pipe(
    HttpClientRequest.removeHeader("x-api-key"),
    HttpClientRequest.setHeader("authorization", `Bearer ${token}`),
    HttpClientRequest.setHeader("anthropic-beta", [...new Set([...betas, OAUTH_BETA])].join(","))
  )
}

/** An HTTP client middleware that signs every request with the Claude CLI's token. */
export const signWith = (token: Effect.Effect<string, AgentUnavailable>) =>
  HttpClient.mapRequestEffect((request: HttpClientRequest.HttpClientRequest) =>
    token.pipe(
      Effect.map((value) => signed(request, value)),
      Effect.mapError((e) =>
        new HttpClientError.HttpClientError({
          reason: new HttpClientError.TransportError({ request, description: e.message, cause: e })
        })
      )
    )
  )

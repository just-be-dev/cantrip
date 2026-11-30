/**
 * The agent behind `!`, built with Tardigrade (https://tardigrade.sh): tardie's agent actor,
 * hosted in this process with `tardie/platform/bun`. Every conversation is one of its threads,
 * a durable event log under `~/Library/Application Support/Cantrip/agent`.
 *
 * `host/Agent.ts` imports this on first use and owns its lifetime. It's checked with
 * `src/agent/tsconfig.json`, whose settings match the ones tardie's sources are written for.
 *
 * It's configured by config.json's `agent`, read afresh for each conversation; the runtime is
 * rebuilt when it changes, except for `model` and `effort`, which are live: the bar's ⌘K sets
 * them (`choose`, which writes them back here), and a conversation takes them up from its next
 * message (a thread logs its model, so a new one is logged as `ModelUpdated`; the effort is
 * read for every model call). Anthropic's models are listed from its API, keeping the newest
 * of each line; other providers offer `model` and any `models`:
 *
 * ```json
 * "agent": {
 *   "provider": "anthropic",          // anthropic (default), openai, openrouter, google, …, or any with baseUrl + protocol
 *   "model": "claude-sonnet-5-5",     // the provider's model id
 *   "effort": "high",                 // low, medium, high (default), xhigh, max: for models that take one
 *   "models": ["…"],                  // other providers: more models to choose from
 *   "auth": "claude",                 // Anthropic's default: the Claude CLI's login (ClaudeAuth.ts); "key" for an API key
 *   "apiKeyEnv": "ANTHROPIC_API_KEY", // where its key is: the host's environment, else the login shell's
 *   "apiKey": "…",                    // or the key itself
 *   "directory": "~",                 // where its shell and file tools work
 *   "tools": true,                    // false: no tools, it only talks
 *   "instructions": "…"               // added to its system prompt
 * }
 * ```
 */
import * as Config from "effect/Config"
import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Layer from "effect/Layer"
import * as Schema from "effect/Schema"
import * as Semaphore from "effect/Semaphore"
import * as Stream from "effect/Stream"
import { Agent as TardieAgent } from "tardie/agent"
import { ModelInfo, ModelUpdated } from "tardie/agent"
import { liveModelServices, modelActs } from "tardie/agent/services"
import { Actor, actorMethod, event } from "tardie/core"
import { Library, workspace } from "tardie/libraries"
import { modelConfigOf, modelCredentialsFrom } from "tardie/model/config"
import { modelProviderConnectionOf } from "tardie/model/directory"
import { layerModelLock } from "tardie/model/lock"
import { providerLayer } from "tardie/model/providers/layer"
import { host, localWorkspace } from "tardie/platform/bun"
import { claudeToken, signWith } from "./ClaudeAuth.ts"
import {
  type AgentChoice,
  AgentError,
  type AgentOptions,
  AgentUnavailable,
  type Conversation,
  type Implementation,
  type ModelChoice,
  type Step,
  type Turn
} from "../host/Agent.ts"

// ── Settings ────────────────────────────────────────────────────────────────

const ConfigFile = Config.String("CANTRIP_CONFIG").pipe(
  Config.withDefault(`${process.env.HOME}/.config/cantrip/config.json`)
)

const Protocol = Schema.Literals(["anthropic-messages", "openai-responses", "openai-chat-completions"])

const SettingsSchema = Schema.Struct({
  provider: Schema.optionalKey(Schema.String),
  model: Schema.optionalKey(Schema.String),
  effort: Schema.optionalKey(Schema.String),
  models: Schema.optionalKey(Schema.Array(Schema.String)),
  baseUrl: Schema.optionalKey(Schema.String),
  protocol: Schema.optionalKey(Protocol),
  auth: Schema.optionalKey(Schema.Literals(["claude", "key"])),
  apiKey: Schema.optionalKey(Schema.String),
  apiKeyEnv: Schema.optionalKey(Schema.String),
  contextWindow: Schema.optionalKey(Schema.Int),
  directory: Schema.optionalKey(Schema.String),
  tools: Schema.optionalKey(Schema.Boolean),
  instructions: Schema.optionalKey(Schema.String)
})

/** What config.json's `agent` asks for, with the defaults filled in. */
interface Settings {
  readonly provider: string
  readonly model: string
  readonly effort: Effort | undefined
  /** More models to offer, for providers whose models aren't listed. */
  readonly models: ReadonlyArray<string>
  readonly baseUrl: string
  readonly protocol: typeof Protocol.Type
  /** `claude`: signed in with the Claude CLI's login (Anthropic only). `key`: an API key. */
  readonly auth: "claude" | "key"
  readonly apiKey: string | undefined
  readonly apiKeyEnv: string
  readonly contextWindow: number
  readonly directory: string
  readonly tools: boolean
  readonly instructions: string | undefined
}

/** The efforts a model can be asked for, weakest first (Anthropic's `output_config.effort`). */
const EFFORTS = ["low", "medium", "high", "xhigh", "max"] as const
type Effort = typeof EFFORTS[number]
/** What a model that takes an effort is asked for when config.json names none. */
const DEFAULT_EFFORT: Effort = "high"

/** Each provider's model when config.json names none. */
const defaultModels: Readonly<Record<string, string>> = {
  anthropic: "claude-sonnet-5-5",
  openai: "gpt-5",
  openrouter: "anthropic/claude-sonnet-4.5"
}

const defaultKeyEnv = (provider: string) =>
  provider === "google" ? "GEMINI_API_KEY" : `${provider.toUpperCase().replace(/[^A-Z0-9]/g, "_")}_API_KEY`

const home = process.env.HOME ?? "/"
const expandTilde = (path: string) => {
  if (path === "~") return home
  return path.startsWith("~/") ? `${home}${path.slice(1)}` : path
}

const messageOf = (cause: unknown) => cause instanceof Error ? cause.message : String(cause)

/** config.json, as far as the agent cares. The app reads the rest. */
const ConfigJson = Schema.fromJsonString(Schema.Struct({ agent: Schema.optionalKey(SettingsSchema) }))

const settingsFrom = (given: typeof SettingsSchema.Type): Effect.Effect<Settings, AgentUnavailable> =>
  Effect.gen(function*() {
    const provider = given.provider ?? "anthropic"
    const preset = modelProviderConnectionOf(provider)
    const baseUrl = given.baseUrl ?? preset?.baseUrl
    const protocol = given.protocol ?? preset?.protocol
    if (baseUrl === undefined || protocol === undefined || protocol === "bedrock-converse") {
      return yield* new AgentUnavailable({
        message: `Cantrip doesn't know the provider "${provider}"; give its "baseUrl" and "protocol" under "agent" in config.json`
      })
    }
    const model = given.model ?? defaultModels[provider]
    if (model === undefined) {
      return yield* new AgentUnavailable({ message: `Name a "model" for ${provider} under "agent" in config.json` })
    }
    // Anthropic signs in with the Claude CLI unless config.json gives a key (or asks for one).
    const auth = given.auth ??
      (provider === "anthropic" && given.apiKey === undefined && given.apiKeyEnv === undefined ? "claude" : "key")
    if (auth === "claude" && protocol !== "anthropic-messages") {
      return yield* new AgentUnavailable({ message: `"auth": "claude" only works with Anthropic's API, not ${provider}` })
    }
    return {
      provider,
      model,
      effort: EFFORTS.find((e) => e === given.effort),
      models: given.models ?? [],
      baseUrl,
      protocol,
      auth,
      apiKey: given.apiKey,
      apiKeyEnv: given.apiKeyEnv ?? defaultKeyEnv(provider),
      contextWindow: given.contextWindow ?? 200_000,
      directory: expandTilde(given.directory ?? "~"),
      tools: given.tools ?? true,
      instructions: given.instructions
    }
  })

const readSettings = Effect.gen(function*() {
  const path = yield* ConfigFile
  const file = Bun.file(path)
  const text = yield* Effect.tryPromise({
    try: async () => (await file.exists()) ? await file.text() : "{}",
    catch: (e) => new AgentUnavailable({ message: `Can't read ${path}: ${messageOf(e)}` })
  })
  const config = yield* Schema.decodeEffect(ConfigJson)(text).pipe(
    Effect.mapError((e) => new AgentUnavailable({ message: `${path}: ${e.message}` }))
  )
  return yield* settingsFrom(config.agent ?? {})
}).pipe(Effect.catchTag("ConfigError", (e) => Effect.fail(new AgentUnavailable({ message: e.message }))))

/**
 * A GUI app's environment has none of the shell's exports, so a key that isn't in ours is
 * asked of the login shell (`$SHELL -ilc`), behind a marker its startup chatter can't fake.
 */
const fromLoginShell = (name: string) =>
  Effect.tryPromise(async () => {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return undefined
    const marker = "__CANTRIP_ENV__"
    const child = Bun.spawn([process.env.SHELL ?? "/bin/zsh", "-ilc", `printf '${marker}%s' "$${name}"`], {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
      timeout: 5_000
    })
    const out = await new Response(child.stdout).text()
    await child.exited
    const at = out.lastIndexOf(marker)
    const value = at < 0 ? "" : out.slice(at + marker.length).trim()
    return value.length > 0 ? value : undefined
  }).pipe(Effect.orElseSucceed(() => undefined))

const apiKey = (settings: Settings) =>
  Effect.gen(function*() {
    const key = settings.apiKey ?? process.env[settings.apiKeyEnv] ?? (yield* fromLoginShell(settings.apiKeyEnv))
    if (key === undefined || key.trim() === "") {
      return yield* new AgentUnavailable({
        message: `Set ${settings.apiKeyEnv}, or "apiKey" under "agent" in ~/.config/cantrip/config.json`
      })
    }
    return key.trim()
  })

// ── The actor ───────────────────────────────────────────────────────────────

const systemPrompt = (settings: Settings) =>
  [
    "You are the agent in Cantrip, a command bar on the user's Mac. They summon you by typing `!` and a request.",
    "Be brief and direct: your reply appears in a small panel, rendered as Markdown. Lead with the answer.",
    settings.tools
      ? `Your workspace is ${settings.directory} on their Mac, and your shell runs there as them: use it to look things up and get things done. Ask before anything destructive or hard to undo. Tool results reach you JSON-encoded, so a command's output arrives as a quoted string with escapes like \\n: that's the encoding, not what's in the files.`
      : "You have no tools: answer from what you know.",
    settings.instructions ?? ""
  ].filter((line) => line.length > 0).join("\n\n")

/** The workspace's tools without its file listing, which in a home folder would be enormous. */
const tools = workspace.pipe(Library.context({ user: null }))

/**
 * A thread logs the model it was configured with and keeps it; `ModelUpdated` moves it to
 * another. tardie has no method that logs one, so the actor has its own: `model`.
 */
const ModelChosen = event("ModelUpdated", ModelUpdated)

const methodsFor = (settings: Settings) => ({
  model: actorMethod({
    inputSchema: Schema.Struct({ model: Schema.String }),
    outputSchema: Schema.Struct({}),
    onReceive: ModelChosen.from((input: { readonly model: string }) => ({
      model: { provider: settings.provider, model_id: input.model },
      contextWindowTokens: settings.contextWindow
    })),
    result: () => ({ status: "completed" as const, output: {} })
  })
})

const actorFor = (settings: Settings) =>
  Actor.make(
    "cantrip",
    Effect.gen(function*() {
      const toolset = yield* TardieAgent.tools(settings.tools ? [tools] : [])
      const context = yield* TardieAgent.compact(TardieAgent.messages)
      return yield* TardieAgent.make({
        system: systemPrompt(settings),
        tools: toolset,
        context,
        methods: methodsFor(settings)
      })
    })
  )

/** Where tardie expects the credential when the Claude CLI's login stands in for a key. */
const CLAUDE_LOGIN = "CLAUDE_CODE_OAUTH_TOKEN"

/** How the model's requests are signed: an API key, or a source of the Claude CLI's token. */
type Credential = { readonly _tag: "Key"; readonly key: string } | {
  readonly _tag: "Claude"
  readonly token: Effect.Effect<string, AgentUnavailable>
}

/** tardie's provider loader, with Anthropic's requests signed by the Claude CLI's login. */
const claudeProviderLayer = (token: Effect.Effect<string, AgentUnavailable>): typeof providerLayer => (options) => {
  if (options.provider !== "anthropic") return providerLayer(options)
  const previous = options.client.transformClient
  return providerLayer({
    ...options,
    client: {
      ...options.client,
      apiKey: undefined,
      transformClient: (http) => signWith(token)(previous ? previous(http) : http)
    }
  })
}

const servicesFor = (settings: Settings, credential: Credential, live: Live) => {
  const env = credential._tag === "Claude" ? CLAUDE_LOGIN : settings.apiKeyEnv
  const connection = { baseUrl: settings.baseUrl, protocol: settings.protocol, env: [env] }
  const config = modelConfigOf({
    allow: "*",
    providers: { [settings.provider]: connection },
    default: { provider: settings.provider, model_id: settings.model }
  })
  // The lock tardie's CLI would write, made here from config.json instead.
  const lock = layerModelLock({
    schema: 2,
    providers: { [settings.provider]: connection },
    models: lockModels(live).map((id) => ({
      provider: settings.provider,
      model_id: id,
      contextWindowTokens: settings.contextWindow
    }))
  }, config)
  const model = liveModelServices({
    providerLayer: credential._tag === "Claude" ? claudeProviderLayer(credential.token) : providerLayer,
    // Read for every model call, so a new effort applies to the very next one.
    configure: (selected) => {
      const effort = effortFor(live, selected.model_id)
      return effort !== undefined && selected.protocol === "anthropic-messages"
        ? { anthropic: { output_config: { effort } } }
        : {}
    },
    // tardie wants a credential either way; the Claude CLI's token replaces this one per request.
    credentials: modelCredentialsFrom(config, { [env]: credential._tag === "Claude" ? "claude-cli" : credential.key })
  }).pipe(Layer.provideMerge(lock))
  // A new thread is configured with the model the agent is set to when it starts, not the
  // lock's default: what this is read for is the live choice.
  const info = Layer.succeed(ModelInfo, {
    get model() {
      return { provider: settings.provider, model_id: live.model }
    },
    contextWindowTokens: settings.contextWindow
  })
  return Layer.mergeAll(info, modelActs).pipe(
    Layer.provide(model),
    Layer.merge(localWorkspace({ directory: settings.directory }))
  )
}

const Storage = Config.String("CANTRIP_AGENT_DATA").pipe(
  Config.withDefault(`${home}/Library/Application Support/Cantrip/agent`)
)
const instance = "cantrip"

const startRuntime = (settings: Settings, credential: Credential, live: Live) =>
  Effect.gen(function*() {
    if (credential._tag === "Claude") yield* credential.token // signed in at all? say so now
    const storage = yield* Storage.pipe(Effect.orElseSucceed(() => `${home}/Library/Application Support/Cantrip/agent`))
    // tardie validates the model configuration by throwing.
    const layer = yield* Effect.try({
      try: () => servicesFor(settings, credential, live),
      catch: (e) => new AgentUnavailable({ message: messageOf(e) })
    })
    return yield* host(actorFor(settings), { storage, layer }).pipe(
      Effect.mapError((e) => new AgentUnavailable({ message: `The agent didn't start: ${messageOf(e)}` }))
    )
  })

type Runtime = Effect.Success<ReturnType<typeof startRuntime>>
type Thread = NonNullable<Effect.Success<ReturnType<Runtime["getThread"]>>>

// ── Reading a turn from the log ─────────────────────────────────────────────

/** The parts of the agent's log events a turn is drawn from; everything else is ignored. */
const LogEvent = Schema.Struct({
  type: Schema.String,
  purpose: Schema.optionalKey(Schema.String),
  text: Schema.optionalKey(Schema.String),
  callId: Schema.optionalKey(Schema.String),
  error: Schema.optionalKey(Schema.NullOr(Schema.String)),
  ref: Schema.optionalKey(Schema.Struct({ seq: Schema.Finite, act: Schema.String })),
  body: Schema.optionalKey(Schema.Struct({ type: Schema.optionalKey(Schema.String), turnId: Schema.optionalKey(Schema.String) })),
  toolCalls: Schema.optionalKey(Schema.Array(Schema.Struct({ callId: Schema.String, name: Schema.String, input: Schema.Json })))
})
type LogEvent = typeof LogEvent.Type
const decodeEvent = Schema.decodeUnknownOption(LogEvent)

const ToolInput = Schema.Struct({ command: Schema.optionalKey(Schema.String), path: Schema.optionalKey(Schema.String) })
const decodeToolInput = Schema.decodeUnknownOption(ToolInput)

const toolDetail = (input: Schema.Json) => {
  const given = decodeToolInput(input)
  const named = given._tag === "Some" ? given.value.command ?? given.value.path : undefined
  if (named !== undefined) return named
  const json = JSON.stringify(input)
  return json.length > 120 ? `${json.slice(0, 117)}…` : json
}

const refKey = (ref: { readonly seq: number; readonly act: string }) => `${ref.seq}/${ref.act}`

/**
 * The steps of turn `turnId` in a thread's log. A model call still streaming (keyed by
 * `refKey`) is drawn from `live`, its text so far, until its promise settles in the log.
 */
const turnSteps = (
  records: ReadonlyArray<{ readonly event: unknown }>,
  turnId: string,
  live: ReadonlyMap<string, string>
): ReadonlyArray<Step> => {
  const steps: Array<Step> = []
  const tools = new Map<string, number>()
  const settled = new Set<string>()
  let inTurn = false
  for (const record of records) {
    const decoded = decodeEvent(record.event)
    if (decoded._tag === "None") continue
    const event: LogEvent = decoded.value
    if (event.type === "MessageReceived") {
      inTurn = event.body?.type === "TurnRequested" && event.body.turnId === turnId
    } else if (!inTurn) {
      continue
    } else if (event.type === "PromiseSettled" && event.ref) {
      settled.add(refKey(event.ref))
    } else if (event.type === "ModelReturned" && event.purpose === "inference") {
      const said = event.text?.trim()
      if (said) steps.push({ _tag: "Text", text: said })
      for (const call of event.toolCalls ?? []) {
        tools.set(call.callId, steps.length)
        steps.push({
          _tag: "Tool",
          name: call.name.replace(/^workspace[._-]+/, ""),
          detail: toolDetail(call.input),
          state: "running"
        })
      }
    } else if (event.type === "ToolReturned" && event.callId !== undefined) {
      const at = tools.get(event.callId)
      const step = at === undefined ? undefined : steps[at]
      if (at !== undefined && step?._tag === "Tool") steps[at] = { ...step, state: event.error ? "failed" : "done" }
    } else if (event.type === "TurnSettled") {
      break
    }
  }
  for (const [key, said] of live) {
    if (!settled.has(key) && said.trim()) steps.push({ _tag: "Text", text: said })
  }
  return steps
}

// ── Conversations ───────────────────────────────────────────────────────────

/**
 * How often a turn is shown afresh: words streaming in are passed on this often (the app's pen
 * writes them out smoothly between), while the thread's log, which grows with the conversation
 * and costs a read of all of it, is looked at every `LOG_EVERY` ticks.
 */
const TICK = "40 millis"
const LOG_EVERY = 4

const AnswerOutput = Schema.Struct({ text: Schema.String })
const decodeAnswer = Schema.decodeUnknownOption(AnswerOutput)

type MethodState = Effect.Success<ReturnType<Thread["methodState"]>>

const turnOf = (state: MethodState, steps: ReadonlyArray<Step>): Turn => {
  switch (state.status) {
    case "pending":
      return { steps, status: "running" }
    case "completed": {
      const answer = decodeAnswer(state.output)
      return { steps, status: "completed", answer: answer._tag === "Some" ? answer.value.text : "" }
    }
    case "failed":
      return { steps, status: "failed", reason: state.error }
    case "cancelled":
      return { steps, status: "cancelled", reason: state.reason }
  }
}

const conversationOn = (runtime: Runtime, thread: Thread, settings: Settings, live: Live): Conversation => {
  /** The model the thread is on, once its first message has configured it. */
  let threadModel: string | undefined
  const fail = (e: unknown) => new AgentError({ message: messageOf(e) })
  /** Moves the thread to the model the agent is set to now, if that's another, and waits for it. */
  const takeUpModel = Effect.gen(function*() {
    const want = live.model
    if (threadModel !== undefined && threadModel !== want) {
      const id = crypto.randomUUID()
      yield* thread.invoke("model", { model: want }, { id }).pipe(Effect.mapError(fail))
      for (let tries = 0; tries < 100; tries++) {
        const state = yield* thread.methodState("model", id).pipe(Effect.mapError(fail))
        if (state.status !== "pending") break
        yield* Effect.sleep("20 millis")
      }
      yield* Effect.logInfo(`Conversation moved to ${want}`)
    }
    threadModel = want
  })
  return {
  get model() {
    return `${settings.provider}/${live.model}`
  },
  directory: settings.tools ? settings.directory : undefined,
  send: (prompt, onUpdate) => {
    const id = crypto.randomUUID()
    return Effect.gen(function*() {
      yield* takeUpModel
      // The model's text as it streams, by call, until the log has it.
      const live = new Map<string, string>()
      const watcher = yield* runtime.execution.stream.pipe(
        Stream.filter((u) => u.address?.thread === thread.coordinate.thread),
        Stream.runForEach((u) =>
          Effect.sync(() => {
            const { type, purpose, kind, text } = u.payload
            if (type !== "model.delta" || purpose !== "inference" || kind !== "text" || typeof text !== "string") return
            const key = refKey(u.ref)
            live.set(key, (live.get(key) ?? "") + text)
          })
        ),
        Effect.forkChild
      )
      yield* thread.invoke("message", { text: prompt }, { id }).pipe(Effect.mapError(fail))
      let last = ""
      let state: MethodState = { status: "pending" }
      let records: ReadonlyArray<{ readonly event: unknown }> = []
      for (let tick = 0;; tick++) {
        if (tick % LOG_EVERY === 0) {
          state = yield* thread.methodState("message", id).pipe(Effect.mapError(fail))
          records = yield* thread.records().pipe(Effect.mapError(fail))
        }
        const turn = turnOf(state, turnSteps(records, id, live))
        const seen = JSON.stringify(turn)
        if (seen !== last) {
          last = seen
          yield* onUpdate(turn)
        }
        if (turn.status !== "running") {
          yield* Fiber.interrupt(watcher)
          return turn
        }
        yield* Effect.sleep(TICK)
      }
    }).pipe(
      // Leaving mid-turn stops it, so it doesn't carry on (and spend) unseen.
      Effect.onInterrupt(() => thread.cancel("message", id, "Closed in Cantrip").pipe(Effect.ignore))
    )
  }
  }
}

// ── Models and effort ───────────────────────────────────────────────────────

/**
 * What the agent is set to now, read by everything that runs (a new thread's model, each call's
 * effort, a conversation's next message): config.json's `model` and `effort`, or what ⌘K chose
 * since (`choose`, which saves them there too), and the models offered, as last listed.
 */
interface Live {
  model: string
  effort: Effort | undefined
  models: ReadonlyArray<ModelChoice>
}

/** The models a runtime's lock must hold: every one offered, and the one it's set to. */
const lockModels = (live: Live) => [...new Set([live.model, ...live.models.map((m) => m.id)])].sort()

/**
 * The effort `model` is asked for: the one chosen (or the default) if it takes it, else the
 * strongest it takes below that, else its weakest; none for a model that takes none.
 */
const effortFor = (live: Live, model: string): Effort | undefined => {
  const takes = EFFORTS.filter((e) => live.models.find((m) => m.id === model)?.efforts.includes(e))
  if (takes.length === 0) return undefined
  const want = live.effort ?? DEFAULT_EFFORT
  if (takes.includes(want)) return want
  const rank = EFFORTS.indexOf(want)
  return [...takes].reverse().find((e) => EFFORTS.indexOf(e) < rank) ?? takes[0]
}

/** "claude-sonnet-5-5" → "Sonnet 5.5", "claude-opus-4-5-20251101" → "Opus 4.5"; other ids as they are. */
const nameOf = (id: string) => {
  const parts = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?$/.exec(id)
  if (!parts) return id
  const [, line = "", major = "", minor] = parts
  return `${line.charAt(0).toUpperCase()}${line.slice(1)} ${major}${minor === undefined ? "" : `.${minor}`}`
}

const Supported = Schema.optionalKey(Schema.Struct({ supported: Schema.Boolean }))
/** Anthropic's `GET /v1/models`, as far as the agent cares. */
const ModelList = Schema.Struct({
  data: Schema.Array(Schema.Struct({
    id: Schema.String,
    display_name: Schema.optionalKey(Schema.String),
    line: Schema.optionalKey(Schema.String),
    capabilities: Schema.optionalKey(Schema.Struct({
      effort: Schema.optionalKey(Schema.Struct({
        supported: Schema.optionalKey(Schema.Boolean),
        low: Supported,
        medium: Supported,
        high: Supported,
        xhigh: Supported,
        max: Supported
      }))
    }))
  }))
})
type ListedModel = typeof ModelList.Type["data"][number]
const decodeModelList = Schema.decodeUnknownEffect(ModelList)

const choiceOf = (listed: ListedModel): ModelChoice => {
  const effort = listed.capabilities?.effort
  return {
    id: listed.id,
    name: (listed.display_name ?? nameOf(listed.id)).replace(/^Claude /, ""),
    efforts: effort?.supported === true ? EFFORTS.filter((e) => effort[e]?.supported === true) : []
  }
}

/** The models to offer: `listed`, then config.json's `model` and `models` if they aren't among them. */
const offered = (settings: Settings, listed: ReadonlyArray<ModelChoice>, all: ReadonlyArray<ModelChoice> = listed) => {
  const out = [...listed]
  for (const id of [settings.model, ...settings.models]) {
    if (!out.some((m) => m.id === id)) out.push(all.find((m) => m.id === id) ?? { id, name: nameOf(id), efforts: [] })
  }
  return out
}

/**
 * The provider's models, signed in as the agent is. Anthropic lists them (newest first): the
 * newest of each line are offered. Other providers offer what config.json names.
 */
const listModels = (settings: Settings, credential: Credential) =>
  Effect.gen(function*() {
    if (settings.protocol !== "anthropic-messages") return offered(settings, [])
    const headers: Record<string, string> = { "anthropic-version": "2023-06-01" }
    if (credential._tag === "Claude") {
      headers["authorization"] = `Bearer ${yield* credential.token}`
      headers["anthropic-beta"] = "oauth-2025-04-20"
    } else {
      headers["x-api-key"] = credential.key
    }
    const base = settings.baseUrl.replace(/\/+$/, "").replace(/\/v1$/, "")
    const json = yield* Effect.tryPromise(async () => {
      const response = await fetch(`${base}/v1/models?limit=100`, { headers, signal: AbortSignal.timeout(10_000) })
      if (!response.ok) throw new Error(`${response.status} ${await response.text()}`)
      return await response.json() as unknown
    })
    const list = yield* decodeModelList(json)
    const all = list.data.map(choiceOf)
    const newest = new Map<string, ModelChoice>()
    list.data.forEach((listed, i) => {
      const line = listed.line ?? listed.id.replace(/-\d.*$/, "")
      if (!newest.has(line)) newest.set(line, all[i]!)
    })
    return offered(settings, [...newest.values()], all)
  }).pipe(
    Effect.catch((e) =>
      Effect.as(Effect.logWarning(`Couldn't list the models: ${messageOf(e)}`), offered(settings, []))
    )
  )

/** Writes the agent's model and effort into config.json's `agent`, keeping everything else. */
const saveChoice = (live: Live) =>
  Effect.gen(function*() {
    const path = yield* ConfigFile
    yield* Effect.tryPromise({
      try: async () => {
        const file = Bun.file(path)
        const config = (await file.exists()) ? JSON.parse(await file.text()) as Record<string, unknown> : {}
        const agent = typeof config["agent"] === "object" && config["agent"] !== null
          ? config["agent"] as Record<string, unknown>
          : {}
        config["agent"] = { ...agent, model: live.model, ...(live.effort === undefined ? {} : { effort: live.effort }) }
        await Bun.write(path, `${JSON.stringify(config, null, 2)}\n`)
      },
      catch: (e) => new AgentUnavailable({ message: `Couldn't save to ${path}: ${messageOf(e)}` })
    })
  }).pipe(Effect.catchTag("ConfigError", (e) => Effect.fail(new AgentUnavailable({ message: e.message }))))

/** Starts the agent on demand, and again when config.json's `agent` changes. */
export const make: Effect.Effect<Implementation> = Effect.gen(function*() {
  const lock = yield* Semaphore.make(1)
  let current: { readonly key: string; readonly runtime: Runtime } | undefined
  const live: Live = { model: "", effort: undefined, models: [] }
  /** Whom the models were listed for (provider, endpoint, sign-in), so they're listed once. */
  let listedFor: string | undefined
  let claude: Effect.Effect<string, AgentUnavailable> | undefined

  const credentialFor = (settings: Settings): Effect.Effect<Credential, AgentUnavailable> =>
    settings.auth === "claude"
      ? Effect.gen(function*() {
        claude ??= yield* claudeToken
        return { _tag: "Claude", token: claude } as const
      })
      : Effect.map(apiKey(settings), (key) => ({ _tag: "Key", key }) as const)

  /** Takes up config.json's model and effort, which `choose` keeps in step. */
  const sync = (settings: Settings) => {
    live.model = settings.model
    live.effort = settings.effort
    live.models = offered(settings, live.models)
  }

  const list = (settings: Settings) =>
    Effect.gen(function*() {
      const key = JSON.stringify([settings.provider, settings.baseUrl, settings.auth, settings.models])
      if (listedFor === key) return
      live.models = yield* listModels(settings, yield* credentialFor(settings))
      listedFor = key
    })

  const optionsNow = (): AgentOptions => ({
    model: live.models.find((m) => m.id === live.model) ?? { id: live.model, name: nameOf(live.model), efforts: [] },
    effort: effortFor(live, live.model),
    models: live.models
  })

  const options = (listing: boolean) =>
    Effect.gen(function*() {
      const settings = yield* readSettings
      if (listing) yield* list(settings)
      sync(settings)
      return optionsNow()
    })

  const choose = (choice: AgentChoice) =>
    Effect.gen(function*() {
      sync(yield* readSettings)
      if (choice.model !== undefined) {
        if (!live.models.some((m) => m.id === choice.model)) {
          return yield* new AgentUnavailable({ message: `There's no model "${choice.model}" to choose` })
        }
        live.model = choice.model
      }
      if (choice.effort !== undefined) {
        const effort = EFFORTS.find((e) => e === choice.effort)
        if (effort === undefined) return yield* new AgentUnavailable({ message: `There's no effort "${choice.effort}"` })
        live.effort = effort
      }
      yield* saveChoice(live)
      yield* Effect.logInfo(`Agent set to ${live.model}, ${effortFor(live, live.model) ?? "no"} effort`)
      return optionsNow()
    })

  const close = Effect.suspend(() => {
    const running = current
    current = undefined
    return running ? running.runtime.close.pipe(Effect.ignore) : Effect.void
  })

  // The model and effort are live, so they don't restart it; the models its lock holds do.
  const runtimeFor = (settings: Settings) =>
    lock.withPermit(Effect.gen(function*() {
      const key = JSON.stringify({ ...settings, model: undefined, effort: undefined, lock: lockModels(live) })
      if (current?.key === key) return current.runtime
      yield* close
      const runtime = yield* startRuntime(settings, yield* credentialFor(settings), live)
      current = { key, runtime }
      yield* Effect.logInfo(`Agent started: ${settings.provider}/${live.model} in ${settings.directory}`)
      return runtime
    }))

  const start = Effect.gen(function*() {
    const settings = yield* readSettings
    // Listed before it starts, so its lock holds every model it may be moved to.
    yield* list(settings)
    sync(settings)
    const runtime = yield* runtimeFor(settings)
    const unavailable = (e: unknown) => new AgentUnavailable({ message: `No conversation: ${messageOf(e)}` })
    const { coordinate } = yield* runtime.allocateRootThread({ instance }).pipe(Effect.mapError(unavailable))
    const thread = yield* runtime.getThread({ instance, thread: coordinate.thread }).pipe(Effect.mapError(unavailable))
    if (!thread) return yield* unavailable("its thread vanished")
    return conversationOn(runtime, thread, settings, live)
  })

  return { start, options, choose, close: lock.withPermit(close) }
})

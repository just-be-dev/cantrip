/**
 * The agent behind `!` in the bar. Typing `!` and a request in the root search starts a
 * conversation (`ask`), which runs as a session like a spell's (see `Conversation.ts`).
 *
 * The agent itself is a Tardigrade (https://tardigrade.sh) actor, in `../agent/Tardigrade.ts`.
 * It's imported the first time someone asks, not at launch, so a host that's never asked
 * anything doesn't load (or pay for) the framework; and it's typechecked on its own
 * (`src/agent/tsconfig.json`), since tardie ships TypeScript written for other compiler settings.
 *
 * Like daemons, the agent's runtime is host-owned, not session-owned: one for every
 * conversation, closed with the host's scope.
 */
import * as Context from "effect/Context"
import * as Data from "effect/Data"
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as Semaphore from "effect/Semaphore"

/** A step of a turn: something the model said, or a tool it ran. */
export type Step =
  | { readonly _tag: "Text"; readonly text: string }
  | {
    readonly _tag: "Tool"
    readonly name: string
    /** The command, path, or (failing those) arguments it was given. */
    readonly detail: string
    readonly state: "running" | "done" | "failed"
  }

/** A turn as it stands: its steps so far, and whether it's over. */
export interface Turn {
  readonly steps: ReadonlyArray<Step>
  readonly status: "running" | "completed" | "failed" | "cancelled"
  /** The final answer, once completed. */
  readonly answer?: string | undefined
  /** Why it failed or was cancelled. */
  readonly reason?: string | undefined
}

/** One conversation: a thread of the agent's. */
export interface Conversation {
  /** `provider/model`, for showing. */
  readonly model: string
  /** Where its tools work, or undefined when it has none. */
  readonly directory: string | undefined
  /**
   * Sends `prompt` as the user, calling `onUpdate` as the turn goes and last with it settled.
   * Interrupting it cancels the turn.
   */
  readonly send: (prompt: string, onUpdate: (turn: Turn) => Effect.Effect<void>) => Effect.Effect<Turn, AgentError>
}

/** A model the agent can be set to (`Protocol.WireModel`). */
export interface ModelChoice {
  readonly id: string
  readonly name: string
  /** The efforts it takes, weakest first; empty when it has no such setting. */
  readonly efforts: ReadonlyArray<string>
}

/** What the agent is set to, and could be. */
export interface AgentOptions {
  readonly model: ModelChoice
  /** The effort it's asked for with `model`; none when the model has no such setting. */
  readonly effort: string | undefined
  /** The models to choose from: just its own until they've been listed. */
  readonly models: ReadonlyArray<ModelChoice>
}

/** A change to the agent's settings (`setAgent`). */
export interface AgentChoice {
  readonly model?: string | undefined
  readonly effort?: string | undefined
}

/** The agent can't run as configured: no key, an unknown provider, an unreadable config.json. */
export class AgentUnavailable extends Data.TaggedError("AgentUnavailable")<{ readonly message: string }> {}

/** A turn couldn't be sent or followed. */
export class AgentError extends Data.TaggedError("AgentError")<{ readonly message: string }> {}

/** What `../agent/Tardigrade.ts` exports as `make`. */
export interface Implementation {
  /** A new conversation, starting the agent if it isn't running (or config.json changed). */
  readonly start: Effect.Effect<Conversation, AgentUnavailable>
  /**
   * What it's set to, from config.json. `list`: ask the provider for its models first, once
   * (with the credential the agent signs in with); otherwise they're whatever was listed so far.
   */
  readonly options: (list: boolean) => Effect.Effect<AgentOptions, AgentUnavailable>
  /** Sets its model or effort: from the open conversation's next message on, saved in config.json. */
  readonly choose: (choice: AgentChoice) => Effect.Effect<AgentOptions, AgentUnavailable>
  /** Stop the agent's runtime, if it started. */
  readonly close: Effect.Effect<void>
}

const implementationPath = `${import.meta.dir}/../agent/Tardigrade.ts`

export class Agent extends Context.Service<Agent, {
  readonly start: Effect.Effect<Conversation, AgentUnavailable>
  readonly options: (list: boolean) => Effect.Effect<AgentOptions, AgentUnavailable>
  readonly choose: (choice: AgentChoice) => Effect.Effect<AgentOptions, AgentUnavailable>
}>()("cantrip/host/Agent") {
  static readonly layer = Layer.effect(
    Agent,
    Effect.gen(function*() {
      // Imported on first use; a failed import is retried the next time.
      let loaded: Implementation | undefined
      const implementation = Effect.suspend(() =>
        loaded ? Effect.succeed(loaded) : Effect.tryPromise({
          try: async () => {
            const module: { readonly make: Effect.Effect<Implementation> } = await import(implementationPath)
            return module.make
          },
          catch: (e) => new AgentUnavailable({ message: `The agent didn't load: ${e instanceof Error ? e.message : e}` })
        }).pipe(
          Effect.flatten,
          Effect.tap((made) => Effect.sync(() => (loaded = made)))
        )
      )
      const lock = yield* Semaphore.make(1)
      yield* Effect.addFinalizer(() => Effect.suspend(() => loaded?.close ?? Effect.void))
      const loadedOnce = lock.withPermit(implementation)
      return Agent.of({
        start: loadedOnce.pipe(Effect.flatMap((agent) => agent.start)),
        options: (list) => loadedOnce.pipe(Effect.flatMap((agent) => agent.options(list))),
        choose: (choice) => loadedOnce.pipe(Effect.flatMap((agent) => agent.choose(choice)))
      })
    })
  )
}

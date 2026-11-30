/**
 * A conversation with the agent (`Agent.ts`), shown as one detail view whose field is the
 * reply box: the exchanges so far as a transcript (`View.Utterance`: the user's words, the
 * oracle's, notes of the tools it ran), the latest streaming in at the bottom.
 * Replies wait their turn; leaving the view cancels a turn that's still going.
 */
import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Semaphore from "effect/Semaphore"
import type { SpellServices } from "../sdk/Services.ts"
import { Ui } from "../sdk/Ui.ts"
import * as View from "../sdk/View.ts"
import { Agent, type AgentUnavailable, type Conversation, type Step, type Turn } from "./Agent.ts"

interface Exchange {
  readonly prompt: string
  turn: Turn | undefined
  /** It couldn't be sent at all. */
  error: string | undefined
}

const configPath = `${process.env.HOME}/.config/cantrip/config.json`

/** `text` as a code span, however many backticks it holds. */
const code = (text: string) => {
  const line = text.split("\n")[0] ?? ""
  const short = line.length > 90 ? `${line.slice(0, 89)}…` : line
  const ticks = "`".repeat(Math.max(0, ...Array.from(short.matchAll(/`+/g), (m) => m[0].length)) + 1)
  const pad = short.startsWith("`") || short.endsWith("`") ? " " : ""
  return `${ticks}${pad}${short}${pad}${ticks}`
}

const quote = (text: string) =>
  text.trim().split("\n").map((line) => `> ${line}`).join("\n")

const stepMarkdown = (step: Step) => {
  if (step._tag === "Text") return step.text
  const mark = step.state === "running" ? "…" : step.state === "done" ? "✓" : "✗"
  return `${mark} **${step.name}** ${code(step.detail)}`
}

const exchangeMarkdown = (exchange: Exchange) => {
  const parts = [quote(exchange.prompt)]
  const turn = exchange.turn
  if (exchange.error !== undefined) parts.push(`**Couldn't ask:** ${exchange.error}`)
  if (turn) parts.push(...turn.steps.map(stepMarkdown))
  if (turn?.status === "failed") parts.push(`**Failed:** ${turn.reason ?? "unknown error"}`)
  if (turn?.status === "cancelled") parts.push("_Stopped._")
  return parts.join("\n\n")
}

/** The conversation as utterances: the user's words, the oracle's, and notes of what it did. */
const utterances = (exchanges: ReadonlyArray<Exchange>): ReadonlyArray<View.Utterance> => {
  const out: Array<View.Utterance> = []
  const note = (markdown: string) => {
    const last = out.at(-1)
    if (last?.voice === "note") out[out.length - 1] = { voice: "note", markdown: `${last.markdown}\n\n${markdown}` }
    else out.push({ voice: "note", markdown })
  }
  for (const exchange of exchanges) {
    out.push({ voice: "user", markdown: exchange.prompt.trim() })
    const turn = exchange.turn
    if (exchange.error !== undefined) note(`**Couldn't ask:** ${exchange.error}`)
    for (const step of turn?.steps ?? []) {
      if (step._tag === "Text") out.push({ voice: "oracle", markdown: step.text })
      else note(stepMarkdown(step))
    }
    // While it thinks, the app spins a rune where its words will come (`activity`).
    if (turn?.status === "failed") note(`**Failed:** ${turn.reason ?? "unknown error"}`)
    if (turn?.status === "cancelled") note("_Stopped._")
  }
  return out
}

const unavailableMarkdown = (prompt: string, error: AgentUnavailable) =>
  [
    quote(prompt),
    "### The oracle can't answer yet",
    error.message,
    "By default it signs in with the Claude CLI: run `claude` in a terminal and sign in. Or give it an API key under `\"agent\"` in `~/.config/cantrip/config.json`:",
    "```json\n\"agent\": {\n  \"provider\": \"anthropic\",\n  \"model\": \"claude-sonnet-5-5\",\n  \"apiKeyEnv\": \"ANTHROPIC_API_KEY\"\n}\n```"
  ].join("\n\n")

/** The last answer, or failing that the last thing the agent said. */
const lastAnswer = (exchanges: ReadonlyArray<Exchange>) => {
  for (const { turn } of [...exchanges].reverse()) {
    if (turn?.answer) return turn.answer
    const said = turn?.steps.filter((s) => s._tag === "Text").at(-1)
    if (said?._tag === "Text") return said.text
  }
  return undefined
}

const transcript = (exchanges: ReadonlyArray<Exchange>) => exchanges.map(exchangeMarkdown).join("\n\n---\n\n")

/**
 * What the familiar acts out (`View.Activity`): the latest exchange's turn, by its last step. A
 * finished tool means the model is up again, which is thinking until it speaks.
 */
const activityOf = (exchange: Exchange | undefined): View.Activity => {
  if (!exchange) return "idle"
  if (exchange.error !== undefined) return "failed"
  const turn = exchange.turn
  if (!turn) return "thinking"
  if (turn.status === "failed") return "failed"
  if (turn.status !== "running") return "idle"
  const last = turn.steps.at(-1)
  if (last?._tag === "Text") return "speaking"
  return last?.state === "running" ? "working" : "thinking"
}

/** The conversation `prompt` opens, as the program of a session's first view. */
export const conversation = (prompt: string): Effect.Effect<void, never, SpellServices | Agent> =>
  Effect.gen(function*() {
    const ui = yield* Ui
    const agent = yield* Agent
    const exchanges: Array<Exchange> = [{ prompt, turn: undefined, error: undefined }]
    const oneAtATime = yield* Semaphore.make(1)
    let chat: Conversation | undefined
    let running: Fiber.Fiber<unknown, unknown> | undefined

    const busy = () => exchanges.some((e) => e.error === undefined && (!e.turn || e.turn.status === "running"))

    const render: Effect.Effect<void> = Effect.suspend(() => {
      const answer = lastAnswer(exchanges)
      const actions: Array<View.Action> = []
      if (answer !== undefined) actions.push({ _tag: "Copy", title: "Copy Answer", icon: "doc.on.doc", text: answer })
      actions.push({ _tag: "Copy", title: "Copy Conversation", icon: "text.bubble", text: transcript(exchanges) })
      if (busy()) actions.push({ _tag: "Run", title: "Stop", icon: "stop.circle", effect: stop })
      return ui.render(View.detail({
        markdown: transcript(exchanges),
        transcript: utterances(exchanges),
        actions,
        input: { placeholder: busy() ? "Reply when it's done…" : "Reply to the oracle…", onSubmit: reply },
        activity: activityOf(exchanges.at(-1))
      }))
    })

    const stop: Effect.Effect<void> = Effect.suspend(() => running ? Fiber.interrupt(running) : Effect.void)

    /** Sends one exchange, after any before it. */
    const send = (exchange: Exchange) =>
      oneAtATime.withPermit(Effect.gen(function*() {
        if (!chat) return
        yield* ui.setLoading(true)
        const turn = yield* chat.send(exchange.prompt, (turn) =>
          Effect.suspend(() => {
            exchange.turn = turn
            return render
          })).pipe(
            Effect.forkChild,
            Effect.tap((fiber) => Effect.sync(() => (running = fiber))),
            Effect.flatMap(Fiber.join),
            Effect.onInterrupt(() =>
              Effect.suspend(() => {
                exchange.turn = { steps: exchange.turn?.steps ?? [], status: "cancelled" }
                return render
              })
            ),
            Effect.catch((e) =>
              Effect.suspend(() => {
                exchange.error = e.message
                return render
              })
            ),
            Effect.ensuring(Effect.andThen(Effect.sync(() => (running = undefined)), ui.setLoading(false)))
          )
        return turn
      }))

    function reply(text: string) {
      return Effect.suspend(() => {
        if (!chat || text.trim() === "") return Effect.void
        const exchange: Exchange = { prompt: text, turn: undefined, error: undefined }
        exchanges.push(exchange)
        return Effect.andThen(render, send(exchange))
      })
    }

    yield* render
    yield* ui.setLoading(true)
    const started = yield* Effect.result(agent.start)
    if (started._tag === "Failure") {
      yield* ui.setLoading(false)
      return yield* ui.render(View.detail({
        markdown: unavailableMarkdown(prompt, started.failure),
        actions: [{ _tag: "Open", title: "Open config.json", icon: "doc.text", target: configPath }],
        activity: "failed"
      }))
    }
    chat = started.success
    // Stopping a turn only stops it; the conversation stays open for more.
    yield* send(exchanges[0]!).pipe(Effect.ignore)
    return yield* Effect.never
  }).pipe(Effect.asVoid)

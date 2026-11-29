// A chevron in the menu bar that tidies it, like Bartender or Hidden Bar: click it
// and every app's items left of it go away; click again and they're back.
// ⌘-drag menu bar items left of the chevron to tuck them away, right of it to keep
// them. Shown items hide again on their own after a while (right-click to choose
// how long, or never).
//
// Needs macOS 27 and Cantrip in /Applications, and asks for Accessibility the first
// time, to see which items sit left of the chevron. Hiding is per app: an app with
// any item right of the chevron keeps all of them, and macOS's own items (clock,
// Wi-Fi, Control Center) always stay. Quitting Cantrip, or turning this spell off,
// gives the bar back.
import { homedir } from "node:os"
import * as Effect from "effect/Effect"
import * as FiberHandle from "effect/FiberHandle"
import * as FileSystem from "effect/FileSystem"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"
import * as SubscriptionRef from "effect/SubscriptionRef"
import { Daemon, MenuBar } from "cantrip"

const State = Schema.Struct({
  hidden: Schema.Boolean,
  /** Seconds before shown items hide again; `null` never. */
  rehide: Schema.NullOr(Schema.Number)
})
type State = typeof State.Type

const initial: State = { hidden: true, rehide: 15 }
const file = `${homedir()}/Library/Application Support/Cantrip/barkeep.json`
const StateJson = Schema.fromJsonString(State)

const delays: ReadonlyArray<readonly [string, number | null]> = [
  ["5 Seconds", 5],
  ["15 Seconds", 15],
  ["1 Minute", 60],
  ["Never", null]
]

export const barkeep = Daemon.summon({
  title: "Barkeep",
  icon: "chevron.left",
  run: Effect.gen(function*() {
    const fs = yield* FileSystem.FileSystem
    const saved = yield* fs.readFileString(file).pipe(
      Effect.flatMap(Schema.decodeUnknownEffect(StateJson)),
      Effect.orElseSucceed(() => initial)
    )
    const state = yield* SubscriptionRef.make(saved)
    const rehide = yield* FiberHandle.make()

    const set = (f: (s: State) => State) => SubscriptionRef.update(state, f)
    const toggle = set((s) => ({ ...s, hidden: !s.hidden }))
    const save = (s: State) =>
      Schema.encodeEffect(StateJson)(s).pipe(
        Effect.flatMap((json) => fs.writeFileString(file, json)),
        Effect.catch((error) => Effect.logWarning(`Couldn't save ${file}`, error))
      )

    const render = (s: State) =>
      MenuBar.render({
        icon: s.hidden ? "chevron.left" : "chevron.right",
        tooltip: s.hidden ? "Show hidden menu bar items" : "Hide menu bar items left of here",
        hideLeft: s.hidden,
        onClick: toggle,
        menu: [
          MenuBar.header("Barkeep"),
          MenuBar.item(s.hidden ? "Show Hidden Items" : "Hide Items", {
            icon: s.hidden ? "eye" : "eye.slash",
            onSelect: toggle
          }),
          MenuBar.item("Hide Again After", {
            icon: "timer",
            submenu: delays.map(([title, seconds]) =>
              MenuBar.item(title, {
                checked: s.rehide === seconds,
                onSelect: set((current) => ({ ...current, rehide: seconds }))
              })
            )
          }),
          MenuBar.separator,
          MenuBar.item("⌘-drag items left of the chevron to hide them", { icon: "hand.draw" })
        ]
      })

    yield* SubscriptionRef.changes(state).pipe(
      Stream.changes,
      Stream.runForEach((s) =>
        Effect.gen(function*() {
          yield* render(s)
          yield* save(s)
          if (s.hidden || s.rehide === null) yield* FiberHandle.clear(rehide)
          else {
            yield* FiberHandle.run(
              rehide,
              Effect.sleep(`${s.rehide} seconds`).pipe(Effect.andThen(set((c) => ({ ...c, hidden: true }))))
            )
          }
        })
      )
    )
  })
})

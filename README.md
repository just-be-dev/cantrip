# Cantrip 🔮

A command bar for macOS: press **⌥ Space**, type, hit ↵. The UI is Rust, drawn
with [Rune](https://github.com/anomalyco/rune) (GPU-rendered, with native AppKit
menus and status items). The commands, called **spells**, are
[Effect](https://effect.website) programs that run on [Bun](https://bun.sh).

```text
┌───────────── Cantrip.app (Rust · Rune) ────────┐        ┌──── bun host ─────┐
│ hotkey · panel · fuzzy search · apps · views   │ stdio  │ loads spells      │
│ draws List / Detail natively, copy/open/HUD    │◀──────▶│ runs Effect fibers│
└────────────────────────────────────────────────┘  JSON  └───────────────────┘
                                                   lines   ~/.config/cantrip/grimoire/*.ts
```

## Install

```sh
curl -fsSL https://cantrip.just-be.dev/install.sh | sh
```

Or download the zip from [cantrip.just-be.dev](https://cantrip.just-be.dev). It needs macOS 15
or later on Apple silicon. The app isn't notarized, so a browser download is quarantined: right-click
→ Open, or `xattr -dr com.apple.quarantine /Applications/Cantrip.app`. The installer avoids that.

## Quick start (from source)

```sh
mise install            # bun 1.4.4 (pinned in mise.toml)
mise run install        # runtime deps
mise run dev            # run from source; the bar opens at launch
mise run install-app    # build Cantrip.app → /Applications and launch it
```

Your spells live in your **grimoire**, `~/.config/cantrip/grimoire/`. On first
launch Cantrip creates it and copies in the examples from
[`grimoire/`](grimoire). Edit them or add files there, and
they reload as soon as you save.

Spells are **disabled until you enable them**, the examples included, and so
is any file you add. A disabled spell stays in the grimoire but isn't loaded:
no commands, no menu bar item, no CLI command. **Open Grimoire** lists every
spell; disabled ones are written faintly, and selecting one (↵, or a click)
enables it. ⌘K → Disable Spell turns one off again. In a terminal,
`cantrip spells` lists them and `cantrip enable|disable <name>` toggles one.
The enabled ones are listed in the grimoire's `spells.json`
(`{ "enabled": ["uuid"] }`), which you can also edit by hand. A grimoire
from before this had everything in it enabled when it was first upgraded.

The installed app turns on **Launch at Login** the first time it runs. Toggle
it from the 🪄 menu bar icon, or in **Settings**. The menu also has:

| Item | Does |
|-|-|
| Settings… (⌘,) | the hotkey, the theme, and opening at login (see [Settings](#settings)) |
| Open Grimoire | opens your spells folder |
| Open Journal | opens the host's log |
| Reload Grimoire (⌘R) | loads new and changed spells (saving a file does this too) |
| Restart Host | restarts the background bun process that runs spells and daemons; stops any running spell and restarts every daemon |

The bar's search finds the same commands.

## The agent

Type `!` and the wand summons the agent: the `!` vanishes, the wand thrusts,
the results make way for a summoning circle, and an oracle rises out of it, a
little flame with ink-dark eyes, looking up at you, and writes its greeting
beneath (a different one each time: "How may I serve?", "What would you
know?"…). Say what you want (`what's filling up my disk?`) and ↵. The
conversation opens with the oracle at the corner of the page, acting out its
turn: it looks up with lights circling while it thinks (and a rune turns where
its words will come), squints and spins sparks while a command runs, hops along
as it answers, and beams when it's done. Your own words stand in the bar's face. It speaks in its own hand, an old-world face
(Luminari) with a soft glow that stays on its words, and its answer writes
itself in: each letter comes into being as an arcane mark (a rune in Sigil, a
star in Arcane) that melts into the letter, glowing, then cooling to ink. The commands it runs are
listed as it runs them.

The field becomes the reply box: type and ↵ to answer it, or ↵ on an empty
field to copy its answer (⌘K has Copy Conversation, Stop, and New Conversation).
Esc leaves, which stops a turn that's still going, and brings you back to the
oracle listening; ⌫ on the empty field (or Esc again) sends it away.

While the oracle is there, the footer shows what it's set to (`Sonnet 5.5 ·
High effort`). Change either in ⌘K (Model, Effort), or click the footer: the
models are your provider's (for Anthropic, the newest of each line, listed with
your sign-in), and the efforts are the ones the model takes. A change holds for
the conversation you're in from its next message, and for every one after;
it's saved in config.json.

The agent is built with [Tardigrade](https://tardigrade.sh), hosted inside the
spell host. It has a shell and file tools in your home folder by default, and
runs commands as you; it's told to ask before anything destructive. Each
conversation is a durable Tardigrade thread under
`~/Library/Application Support/Cantrip/agent`.

It runs Claude Sonnet 5.5, signed in with the **Claude CLI's login**: if
`claude` works in your terminal, `!` works too, on your Claude subscription, with
no API key. Cantrip reads the CLI's token (`CLAUDE_CODE_OAUTH_TOKEN` if set, as
`claude setup-token` prints, else the CLI's keychain item), and when it has
expired runs `claude` to renew it rather than renewing it itself, so the CLI
stays signed in. To use an API key or another provider instead, configure
`agent` in [config.json](#config).

## Keys

| Key | Does |
|-----|------|
| ⌥ Space | open or close the bar |
| ↑ ↓ / ⌃N ⌃P | move the selection |
| ↵ / ⌘↵ | first / second action |
| ⌘K | every action for the selection |
| Esc | close actions → go back one view → clear the search → hide |
| `!` | summon the oracle to ask it something (see [The agent](#the-agent)); ⌫ sends it away |
| ⌘R | Reload Grimoire (from the root search) |
| ⌘, | Settings |

The bar hides when it loses focus. Reopen it within 90 seconds and you're
right where you left off; after that it starts fresh.

## Search ranking

The search learns what you mean. Every time you pick a result after typing
something, Cantrip remembers that pick for that query: type `no`, choose Notion
a few times, and Notion comes above Notes for `no`. Picks also count, at half
weight, for queries that start one another (choosing Notion after `not` helps
`no`, and the other way round). One pick is a nudge, a few make a habit, and
a pick's weight halves every week without another, so what you chose lately
wins over old habits. A learned result still has to match what you type, so
typing on to `notes` gives Notes. What's learned stays on this Mac, in
Cantrip's user defaults; `defaults delete dev.just-be.cantrip learned` forgets
it all.

For a ranking that should never change, add `boosts` to
[config.json](#config).

## Writing a spell

A spell is a `.ts` file in your grimoire, `~/.config/cantrip/grimoire/`. Every exported
`Spell.make(...)` becomes a command. A directory with an `index.ts` works too.
Names starting with `_` are skipped, which is handy for shared helpers.

You don't need to install anything. Cantrip links `cantrip` and `effect` into
`node_modules/` and writes a `tsconfig.json`, so your editor has types.

```ts
import * as Effect from "effect/Effect"
import { Action, Spell, Ui } from "cantrip"

// No view: the bar hides at once, the spell runs, and a HUD flashes.
export const uuid = Spell.make({
  title: "Generate UUID",
  icon: "number",              // SF Symbol, emoji, or a file path
  mode: "no-view",
  run: Effect.gen(function*() {
    const id = crypto.randomUUID()
    yield* Ui.copy(id)
    yield* Ui.hud(`Copied ${id}`)
  })
})

// A list that the bar filters as you type.
export const fruit = Spell.make({
  title: "Fruit",
  run: Ui.list({
    items: ["Apple", "Banana"].map((name) => ({
      title: name,
      actions: [
        Action.copy("Copy", name),
        Action.push("Details", Ui.detail({ markdown: `# ${name}` })),
        Action.run("Shout", Ui.toast({ title: `${name}!`, style: "success" }))
      ]
    }))
  })
})

// A list that searches as you type: debounced, and each keystroke cancels the last search.
export const search = Spell.make({
  title: "Search Things",
  run: Ui.searchList({
    placeholder: "Search…",
    search: (query) => Effect.succeed([{ title: `You typed ${query}` }])
  })
})
```

### The model

- **`run` is an Effect.** It may require any of `SpellServices`: `Ui`,
  `HttpClient`, `FileSystem`, `Path`, or `ChildProcessSpawner`. The host
  provides them all.
- **Each view gets its own `Ui`.** `Ui.render` updates *that* view, even after
  something has been pushed on top of it. `Ui.query` is a `Stream` of that
  view's search text.
- **Views are data.** `View.list` and `View.detail` describe what to show, and
  the app draws it. `Action.copy` and `Action.open` run in the app with no round
  trip. `Action.run(effect)` and `Action.push(program)` call back into your spell.
- **Pushed views are programs.** `Action.push("Open", someEffect)` runs
  `someEffect` with a `Ui` bound to the new view, so it can loop, poll, or
  search. Esc interrupts it.
- **Scopes follow the UI.** Closing a view closes its scope, so fibers,
  `acquireRelease` resources, and child processes it started are cleaned up.
  Closing the spell closes all of them.
- **Errors show up.** A failed `run` shows the `Cause` in the bar. A failed
  action shows in the footer. A spell that fails to load is listed in a toast.
  Logs (`console.log`, `Effect.log`) go to `~/Library/Logs/Cantrip/host.log`.

### Ui API

| | |
|-|-|
| `Ui.render(view)` / `Ui.list(...)` / `Ui.detail(...)` | show or update this view |
| `Ui.push(viewOrProgram)` / `Ui.pop` | navigate |
| `Ui.query` | `Stream<string>` of this view's search text |
| `Ui.searchList({ search, debounce? })` | query → debounce → switchMap → render |
| `Ui.setLoading(bool)` | loading bar |
| `Ui.toast({ title, message?, style? })` | footer message |
| `Ui.hud(text)` / `Ui.hide` | hide the bar (and flash a message) |
| `Ui.copy(text)` / `Ui.open(urlOrPath)` | clipboard / default handler |

A detail view can take input, as the agent's conversation does:
`View.detail({ markdown, input: { placeholder, onSubmit: (text) => effect } })`
makes the bar's field its reply box. ↵ with text runs `onSubmit` and clears the
field; on an empty field it runs the first action. The view keeps to its bottom.
Give it a `transcript` of utterances (`{ voice: "user" | "oracle" | "note",
markdown }`) and it draws a conversation, the oracle's words in its own voice.
Give it an `activity` (`"thinking"`, `"working"`, `"speaking"`, `"idle"`,
`"failed"`) and the wand summons the oracle to act it out, and what's said while
it speaks writes itself in.

## Daemons

A **daemon** is a spell that stays running and puts an item in the menu bar,
for things you want to see at a glance or that need to keep going while the
bar is closed. Export `Daemon.summon(...)` from any grimoire file, next to or
instead of spells.

```ts
import * as Effect from "effect/Effect"
import { Daemon, MenuBar } from "cantrip"

export const battery = Daemon.summon({
  title: "Battery",
  icon: "battery.100",
  run: Effect.gen(function*() {
    yield* Effect.addFinalizer(() => Effect.log("stopped"))  // runs when the daemon stops
    while (true) {
      const level = 0.62  // read it however you like
      yield* MenuBar.render({
        icon: MenuBar.ring(level, { tone: level < 0.2 ? "critical" : "normal" }),
        title: `${Math.round(level * 100)}%`,
        menu: [
          MenuBar.header("Battery"),
          MenuBar.item("Charge", { progress: level, accessory: "62%", subtitle: "2h 10m left" }),
          MenuBar.separator,
          MenuBar.item("Refresh", { key: "r", onSelect: Effect.log("refresh") })
        ]
      })
      yield* Effect.sleep("1 minute")
    }
  })
})
```

- **Lifetime.** A daemon starts with the host and runs until Cantrip quits
  or crashes, Restart Host, or its file changes. Each of these closes its
  scope, so finalizers run first. Saving a file restarts only the daemons in
  that file (or that directory spell); the rest keep running. If the new
  version fails to load, the old one keeps running.
- **Restart or stop?** In a finalizer, `Daemon.stopReason` says why it's
  stopping: `"shutdown"` (quit or crash), `"reload"` (its file changed),
  `"restart"` (Restart Host, or an update via `mise run install-app`),
  `"removed"`, or `"failed"`. `Daemon.isHandingOff` is true for reload and
  restart, when the daemon is back a moment later: hand state over instead of
  tearing it down. Insomnia keeps a running session through those and only
  restores sleep on a real stop.
- **The item.** `MenuBar.render` shows or updates it, and the app draws it
  natively. The icon is an `Icon` string or `MenuBar.ring(value, { tone, busy,
  pulse, badge })`, a ring that animates between values. `title` is short text
  next to the icon.
- **The menu.** `MenuBar.item(title, options)` takes `subtitle`, `icon`,
  `checked`, `disabled`, `key` (⌘-shortcut), `submenu`, and one of
  `onSelect` (an effect run in the daemon), `copy`, or `open`. With
  `progress` (0–1) and `accessory` it becomes a gauge row instead.
  `MenuBar.opened` is a stream that emits each time the user opens the menu.
- **Searchable.** Every item you can choose in the menu also shows up in the
  bar's search, titled by its menu path ("Keep Awake › 1 Hour").
- **Errors.** If `run` fails, the item turns into a warning with the error and
  a Restart item.
- **Services.** `MenuBar`, `Scope` (the daemon's own), and the platform
  services spells get (`HttpClient`, `FileSystem`, `Path`,
  `ChildProcessSpawner`). There's no `Ui`; use `MenuBar.hud` and
  `MenuBar.open`.

- **Shared services.** `layer` (optional) is built once in the daemon's scope;
  `run`, menu actions, and the daemon's CLI command all get what it provides.

Two real ones ship in [`grimoire/`](grimoire), disabled like every spell until
you enable them in the Grimoire (or `cantrip enable <name>`): **claude-usage.ts** (what's
left of your Claude plan limits, as a ring) and **insomnia/** (keeps the Mac
awake with the lid closed; see the comment at the top of `index.ts` for the
one-time sudoers rule). Disabling Insomnia stops it for good, so it restores
normal sleep. The grimoire is only seeded on first launch, so if yours
predates them, copy them into `~/.config/cantrip/grimoire`.

## CLI commands

A spell or daemon can bring a terminal command along: give it a `command`, an
[`effect/cli`](runtime/node_modules/effect/dist/cli/Command.d.ts) `Command`.
Cantrip links it into `~/.local/bin` under the command's name, so it's on
your PATH as soon as you save the file.

```ts
import * as Command from "effect/cli/Command"
import * as Flag from "effect/cli/Flag"
import * as Console from "effect/Console"

export const uuid = Spell.make({
  title: "Generate UUID",
  run: /* … */,
  command: Command.make("uuid", { count: Flag.Int("count").pipe(Flag.withDefault(1)) }, ({ count }) =>
    Effect.forEach(Array.from({ length: count }), () => Console.log(crypto.randomUUID())))
})
```

```console
$ uuid --count 2
$ cantrip            # lists every command from your grimoire
```

- **It runs in Cantrip, not in your shell.** The link starts a small client
  that hands argv to the running host over a socket and streams stdout,
  stderr, and piped stdin back. `Console.log` prints to your terminal, Ctrl-C
  interrupts the handler, and the exit code comes back (0 ok, 1 failed, 2 bad
  arguments, 130 interrupted). If Cantrip isn't running, the client launches
  it first.
- **A daemon's command runs inside the daemon**, with its `layer`'s services
  and `MenuBar`. So `insomnia start 1h` drives the same live session as the
  menu, and `claude-usage` prints the same snapshot the ring shows.
- **Handlers get** the platform services, plus `Stdio` and `Terminal` wired
  to your terminal. There's no `Ui`. Prompts and raw keyboard input aren't
  supported.
- **Links.** Cantrip only adds and removes its own symlinks (they point at
  `~/.config/cantrip/bin/cantrip`). If a file with the same name is already
  there it's left alone, and the host log says so. Set `CANTRIP_BIN_DIR` to
  link somewhere else. Names are lowercase (`a-z0-9._-`) and unique across the
  grimoire.

## Settings

Search the bar for **Settings** (or press ⌘,, or pick **Settings…** in the 🪄
menu):

- **Hotkey**: press ↵, then the new chord. It needs ⌘, ⌃ or ⌥; Esc gives up
  and keeps the old one. A chord another app or macOS already uses (⌘ Space is
  Spotlight's) is refused, and the row says who has it. The new hotkey works at
  once and is written to `config.json`. ⌘↵ resets it to ⌥ Space.
- **Theme**: opens the theme picker, which comes back to Settings.
- **Open at Login**: ↵ toggles it.

## Config

`~/.config/cantrip/config.json` (optional; Settings writes `hotkey` for you):

```json
{
  "hotkey": "option+space",
  "bun": "/opt/homebrew/bin/bun",
  "theme": "sigil",
  "boosts": { "no": "Notion", "ca": ["Calendar", "Calculator"] }
}
```

`boosts` pins results to the top of the search, above anything learned: for
each query, a result's name (or a list of them, in order) or its id
(`app:/Applications/Notion.app`). A rule applies while what you type starts
with its query, ignoring case (`no` covers `not` and `notion` too); when several
fit, the longest wins. A pinned result still has to match what you type, and a
name that matches nothing is ignored. Edits take effect the next time Cantrip
starts.

`theme` is the bar's magic: `sigil` (the default: ink and tarnished gold, letters
that arrive as orbs and runes) or `arcane` (violet glass, sparkles and sparks).
**Change Theme** in the bar (or Settings) switches on the fly; the one you
pick there is remembered and wins over the config file.

The hotkey takes `cmd`, `option`, `ctrl`, and `shift`, plus a key
(`space`, `a`–`z`, `0`–`9`, `f1`–`f20`, `comma`, …). Edited by hand, it takes
effect the next time Cantrip starts. Without a `bun` entry, Cantrip runs the bun
inside the app (`scripts/bundle.sh` copies the version mise.toml pins), so the
installed app needs no bun of its own. A `cargo run` build looks in
`~/.bun/bin`, the mise shims, Homebrew, and your login shell. It needs bun ≥
1.4.4; the host log warns if it's older.

`agent` configures [the agent](#the-agent). Everything in it is optional:

```json
{
  "agent": {
    "provider": "anthropic",
    "model": "claude-sonnet-5-5",
    "effort": "high",
    "auth": "claude",
    "directory": "~",
    "tools": true,
    "instructions": "Answer in British English."
  }
}
```

`provider` is `anthropic` (the default), `openai`, `openrouter`, `google`, or any
other Tardigrade knows; for one it doesn't, give `baseUrl` and `protocol`
(`anthropic-messages`, `openai-responses`, or `openai-chat-completions`).
`model` defaults to a current model for the three named first
(`claude-sonnet-5-5` for Anthropic). `effort` (`low`, `medium`, `high`,
`xhigh`, `max`; default `high`) is how hard it thinks, for models that take one.
⌘K sets both and writes them here. Other providers' models aren't listed: add
more to choose from as `models` (ids). `auth` is how it signs in: `claude`, the
Claude CLI's login (Anthropic's default), or `key`, an API key (the default for
every other provider, and for Anthropic once `apiKey` or `apiKeyEnv` is given).
The key is read from `apiKeyEnv` (default: the provider's, like
`ANTHROPIC_API_KEY`) in the host's environment, then your login shell's, or
given directly as `apiKey`.
`directory` is where its shell and file tools work; `"tools": false` takes them
away. `instructions` are added to its system prompt; `contextWindow` (tokens,
default 200000) sets when it compacts. It's read for each new conversation.

Environment variables, for development:

| Variable | |
|-|-|
| `CANTRIP_GRIMOIRE` | use a different grimoire |
| `CANTRIP_RUNTIME` | use a different `runtime/` |
| `CANTRIP_SHOW_ON_LAUNCH=1` | open the bar at launch |
| `CANTRIP_KEEP_OPEN=1` | don't hide when the bar loses focus |
| `CANTRIP_BIN_DIR` | where command links go (default `~/.local/bin`) |
| `CANTRIP_CONFIG` | the agent reads this config.json instead |
| `CANTRIP_AGENT_DATA` | where the agent keeps its conversations |

## Layout

```text
app/        Rust crate on Rune: panel, hotkey, host bridge, views, menu bar (src/)
runtime/    the `cantrip` package: SDK (src/sdk), bun host (src/host), and the Tardigrade agent (src/agent)
grimoire/   example spells and daemons, copied (disabled) to ~/.config/cantrip/grimoire on first run
scripts/    bundle.sh builds Cantrip.app; release.sh publishes it to the website
site/       the website, cantrip.just-be.dev (Astro), where Cantrip is downloaded from
alchemy.run.ts  deploys the website and its R2 bucket of releases (projects.just-be.dev)
```

## The website and releases

[cantrip.just-be.dev](https://cantrip.just-be.dev) is an Astro site (`site/`) on a Cloudflare
Worker, deployed by `alchemy.run.ts` on every push to `main` (other branches get previews). Release
zips live in an R2 bucket next to it; the site serves `/download` (the latest zip),
`/download/Cantrip-<version>.zip`, `/latest.json`, and `/install.sh`, rendered per request with the
latest version and SHA-256 baked in.

```sh
mise run site               # alchemy dev: the site locally, with a local bucket
mise run site-media         # re-render the site's screenshots and demo video from the app
```

Releases publish themselves. Every push to `main` that touches the app (`app/`, `runtime/`,
`grimoire/`, the build scripts) reaches the GitHub mirror, where
[`.github/workflows/release.yml`](.github/workflows/release.yml) builds Cantrip.app on macOS and
runs `scripts/release.sh`, which uploads it in parts through `/api/releases/<version>/upload`. The site accepts
only that workflow on `main`, by its GitHub OIDC token, so there's no secret to keep. Versions are
Info.plist's version plus the commit (`0.1.0-0da9964`); bump Info.plist for one worth naming.

The wire protocol is documented in
[`runtime/src/host/Protocol.ts`](runtime/src/host/Protocol.ts) and mirrored in
[`app/src/protocol.rs`](app/src/protocol.rs). You
can drive the host by hand with `mise run host`:

```sh
echo '{"type":"run","session":"s1","command":"uuid"}' | mise run host
```

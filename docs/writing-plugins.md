# Write a plugin

A plugin teaches Skeinboard about another issue tracker, another code host or another coding agent. It is a WebAssembly module with a manifest beside it. You can write one in any language that has an [Extism](https://extism.org) plugin kit, and Skeinboard gives you a starter in Rust.

[Plugins](./plugins.md) covers how to install and turn off a plugin somebody else wrote.

## Write a plugin in Rust

You need Rust with the WebAssembly target.

```sh
rustup target add wasm32-unknown-unknown
```

Create the plugin and install it.

```sh
skbd plugin create tracker
skbd plugin add tracker --build
```

The first command writes the source into a directory named `tracker`. The second compiles it to `plugin.wasm`, puts that beside the manifest and installs the plugin.

The starter reports the issues it finds in `~/.skeinboard/tracker/issues.json`, so give it one.

```json
[{ "id": "TRACKER-1", "title": "Tidy the shed", "state": "open" }]
```

Run `skbd scan`, and the issue is a card on the board. Now change `issues` in `src/lib.rs` to call your tracker, and list every program, directory, host and variable it reaches in `plugin.json`.

`--build` compiles only when there is no `plugin.wasm` in the directory. Delete the old one before you install a change.

```sh
rm tracker/plugin.wasm
skbd plugin add tracker --build --force
```

### Use the SDK

The starter declares the board's functions itself and needs no crate of Skeinboard's. With `--sdk` the new plugin is built on the `skbd-plugin-sdk` crate, which has those functions and the board's types ready. Name the crate's directory in a checkout of Skeinboard, or the URL of a git repository that holds it.

```sh
skbd plugin create tracker --sdk ~/repos/skeinboard/plugins/sdk
```

With the SDK a sweep looks like this. `parse` stands for your own code.

```rust
use extism_pdk::{FnResult, Json, plugin_fn};
use skbd_plugin_sdk::api::{Scanned, Scope};

#[plugin_fn]
pub fn sweep(Json(scope): Json<Scope>) -> FnResult<Json<Scanned>> {
    let listed = skbd_plugin_sdk::exec("tracker-cli", &["mine", "--json"])?;
    Ok(Json(parse(&listed.stdout, scope.limit)))
}
```

| SDK function                      | Needs   | Does                                                               |
| --------------------------------- | ------- | ------------------------------------------------------------------ |
| `exec(program, args)`             | `exec`  | runs a program and gives its exit status, output and errors        |
| `exec_within(program, args, ms)`  | `exec`  | does the same, and ends the program after that many milliseconds   |
| `exec_each(program, args)`        | `exec`  | runs every program of that name on `PATH`                          |
| `read(path)`                      | `read`  | reads a file as text                                               |
| `read_part(path, offset, length)` | `read`  | reads part of a file. A negative `offset` counts back from the end |
| `list(dir, depth)`                | `read`  | lists the `.jsonl` files under a directory                         |
| `write(path, text)`               | `write` | writes a file                                                      |
| `env(name)`                       | `env`   | gives an environment variable, when it is set                      |
| `setting(key)`                    |         | gives one of the plugin's own settings as text                     |
| `wait(ms)`                        |         | waits, for up to thirty seconds                                    |
| `extism_pdk::http::request`       | `hosts` | makes an HTTP request                                              |

The plugins Skeinboard is built with use the same contract, so their source is a good reference. It is in `plugins/github`, `plugins/linear`, `plugins/claude`, `plugins/codex` and `plugins/git`.

### Use another language

The module imports `skbd_exec`, `skbd_read`, `skbd_list`, `skbd_write`, `skbd_env` and `skbd_wait` from the `extism:host/user` namespace.

| Function     | Takes                                                             | Returns                                                |
| ------------ | ----------------------------------------------------------------- | ------------------------------------------------------ |
| `skbd_exec`  | `{ "program", "args" }`, with `"within"` or `"each"` when wanted  | `{ "ok", "code", "stdout", "stderr" }`                 |
| `skbd_read`  | `{ "path" }`, with `"offset"`, `"length"`, `"lines"`, `"holding"` | `{ "text", "size", "from", "read" }`                   |
| `skbd_list`  | `{ "dir", "depth" }`                                              | `{ "files": [{ "file", "name", "born", "touched" }] }` |
| `skbd_write` | `{ "path", "text" }`                                              | `{ "file" }`                                           |
| `skbd_env`   | the variable's name as text                                       | its value, or empty text                               |
| `skbd_wait`  | a number of milliseconds as text                                  | empty text                                             |

A refusal from the first four comes back as `{ "refused": "why" }`.

- `"within"` ends the program after that many milliseconds, and after two minutes at most. The program runs in the system's temporary directory. A program that fails or runs out of time is refused.
- `"each": true` runs every program of that name on `PATH` and returns `{ "each": [{ "path", "ok", "stdout" }] }`, first found first.
- `"lines": true` ends a read on a whole line. `"holding": [..]` keeps only the lines that hold one of the given texts. One read returns at most 8 MB.

## The manifest

`plugin.json` says what the plugin provides and what it may reach.

```json
{
  "name": "tracker",
  "version": "0.1.0",
  "api": 1,
  "capabilities": ["issues"],
  "permissions": {
    "exec": ["tracker-cli"],
    "read": ["~/.tracker"],
    "hosts": ["tracker.example"],
    "env": ["TRACKER_TOKEN"]
  },
  "ids": {
    "prefix": "tracker",
    "written": [
      { "find": "\\bTR-\\d+\\b" },
      { "find": "https://tracker\\.example/issue/(TR-\\d+)", "id": "$1" }
    ]
  },
  "settings": [
    { "key": "limit", "kind": "number", "default": 100, "about": "issues a sweep asks for" },
    {
      "key": "bin",
      "default": "tracker-cli",
      "about": "the tracker-cli program",
      "program": "tracker-cli"
    }
  ]
}
```

| Field          | What                                                                         |
| -------------- | ---------------------------------------------------------------------------- |
| `name`         | lowercase letters, digits and dashes. It names the installed directory       |
| `version`      | the plugin's own version, shown by `skbd plugins`                            |
| `api`          | the version of the plugin contract. This board speaks `1` and loads no other |
| `capabilities` | what the plugin provides, from the list below                                |
| `permissions`  | what the plugin may reach. A plugin with none reaches nothing                |
| `ids`          | what the plugin's ids look like. A plugin that reports items must give it    |
| `settings`     | what the person can change about the plugin. See [Settings](#settings)       |

### Capabilities

| Capability       | The plugin provides                                                         |
| ---------------- | --------------------------------------------------------------------------- |
| `changes`        | your open pull requests or merge requests                                   |
| `issues`         | the issues or tickets assigned to you                                       |
| `change-actions` | merging a change, marking it ready, approving CI, reviewing it, opening one |
| `issue-actions`  | closing an issue                                                            |
| `agent`          | a coding agent the board can start and read                                 |
| `hooks`          | a hook of the board's kept in another program                               |

The sweep asks a plugin with `changes` or `issues` for items. An action goes to the plugin that owns the item and declares the capability. A plugin with `agent` adds a coding agent under the plugin's name, and `skbd config set agent <name>` chooses it for new work.

### Permissions

| Permission | Lets the plugin                                                                     |
| ---------- | ----------------------------------------------------------------------------------- |
| `exec`     | run a program by its bare name, such as `gh`. A path is refused                     |
| `read`     | read files under a directory. A leading `~` is your home directory                  |
| `write`    | write one file, named whole, and read it back. A leading `~` is your home directory |
| `hosts`    | make HTTP requests to a host. With none listed the plugin has no network            |
| `env`      | read an environment variable                                                        |

The board resolves a path before it checks `read`, so `..` and a symbolic link do not lead out of a listed directory. A refusal names the entry the manifest is missing.

A program the plugin runs gets the board's environment, without the variables that only other plugins list under `env`.

### Settings

Each entry under `settings` is one value the person can change. The board saves it in `~/.skeinboard/config.json` as `<plugin>.<key>`, shows it under the plugin in the settings window, and checks what is typed against its kind.

| Field     | What                                                                                 |
| --------- | ------------------------------------------------------------------------------------ |
| `key`     | one word of letters and digits. `limit` of the `tracker` plugin is `tracker.limit`   |
| `kind`    | `text`, `number` or `boolean`. Text when left out                                    |
| `default` | the value when the person set none. It has to be of the setting's kind               |
| `about`   | one line on what the setting is for                                                  |
| `env`     | an environment variable that overrides the file. Its name has to start with `SKBD_`  |
| `program` | a program under `exec`. The setting's value is the file the board runs for that name |

The plugin reads its own settings as Extism config, each as text, and cannot read another plugin's. In the SDK that is `setting("limit")`.

The board uses three keys itself. A sweep passes `<plugin>.org` and `<plugin>.limit` to the plugin in its request. `<plugin>.defaultRepo` is the repository a bare number typed into the board means.

A setting with `program` lets the person point the board at another copy of a program. The plugin still asks for the program by its bare name and never sees the path.

## What the board asks

Each request is a call to a function the module exports. The request and the answer are JSON. A plugin with `changes` or `issues` must export these two.

| Function | Request                           | Answer                                  |
| -------- | --------------------------------- | --------------------------------------- |
| `sweep`  | `{ "org": "acme", "limit": 100 }` | everything of yours that is still open  |
| `fetch`  | `{ "refs": ["tracker:TR-7"] }`    | those items, whatever state they are in |

`org` is left out when the person set none. The board calls `fetch` for an item a task holds that left the sweep, which is how a task learns that its issue closed.

Both answer with the same shape.

```json
{
  "items": [
    {
      "ref": "tracker:TR-7",
      "kind": "issue",
      "title": "Mend the gate",
      "state": "open",
      "url": "https://tracker.example/issue/TR-7"
    }
  ],
  "edges": [["tracker:TR-7", "github:acme/shop#12"]],
  "texts": { "tracker:TR-7": "The gate drags on the path." },
  "notes": ["2 issues could not be read"]
}
```

- `items` holds one entry for each issue or change. Its `ref` is the manifest's `prefix`, a colon and the id. `kind` is `issue` or `pr`.
- `edges` pairs two refs that belong to one job, and the board puts both on one task. One end of each pair must be the plugin's own.
- `texts` holds an item's description by its ref.
- `notes` holds what the person should know about the answer. The sweep prints each one.

The board drops an item whose `ref` does not start with the plugin's own prefix, so a plugin cannot change what GitHub or Linear said. Two plugins cannot share a prefix, and the second one is left out.

### Optional functions

The board calls each of these only when the module has it.

| Function    | Request                           | Answer                                                         |
| ----------- | --------------------------------- | -------------------------------------------------------------- |
| `for_task`  | `{ "items": [..] }`               | everything the plugin holds for one task, given all its items  |
| `detail`    | `{ "items": [..] }`               | a list of the same items, with what costs more to read         |
| `heard`     | `{ "items": [..] }`               | `{ "said", "texts", "notes" }`, what other people said on them |
| `act`       | `{ "do": "merge", "ref": "..." }` | `{ "refused", "set", "facts" }`                                |
| `spent`     | `{}`                              | `{ "steps", "left" }`, the cost of its calls since last asked  |
| `allowance` | `{}`                              | the system's own count of what is left, by counter             |
| `usage`     | `{}`                              | what is left of the plans the system sells, as a list of plans |

- `for_task` is how `skbd scan --task` finds an item that links to one of the task's, such as a ticket a pull request is attached to. It answers with the same shape as `sweep`. Without it the board fetches the plugin's own items.
- `detail` gets every item the sweep gathered, and a plugin changes only its own.
- `heard` gets only items that moved since the board last read them.
- `act` needs `issue-actions` for `close`, and `change-actions` for the rest. In the answer, `refused` says why the action was not taken, and `set` holds fields of the item to change at once, such as `{ "state": "merged" }`.
- `spent` and `allowance` are for a system that meters its API. `allowance` answers with `{ "resources": { "graphql": { "limit": 5000, "remaining": 4000, "reset": 1796239500 } } }`, and the board keeps the first reading a plugin gives.

### Actions

Every action names what it is taken on in `ref`, apart from `open`, which names a repository in `in`.

| `do`         | Also carries                                    | Facts in the answer                                                  |
| ------------ | ----------------------------------------------- | -------------------------------------------------------------------- |
| `merge`      | `dry_run`                                       |                                                                      |
| `ready`      |                                                 |                                                                      |
| `approve-ci` |                                                 |                                                                      |
| `close`      | `reason`, `comment`                             |                                                                      |
| `discuss`    |                                                 | `discussion`, with the change's head, its branch and its threads     |
| `review`     | `commit`, `event`, `body`, `threads`, `replies` | `url`, and `threads` with the ids of the new threads, in their order |
| `resolve`    | `thread`                                        |                                                                      |
| `open`       | `head`, `base`, `title`, `body`, `draft`        | `url`                                                                |

- `review` posts one review with all its comments. Refuse it when the change is no longer at `commit`, because the line numbers are counted there. `event` is `approve`, `request-changes` or `comment`.
- A thread is `{ "path", "lines", "old_side", "body" }`. `lines` is the first and the last line, and a thread without it is on the whole file. `old_side` counts the lines before the change.
- A reply is `{ "thread", "body" }`.
- The branch of an `open` is pushed before the plugin is asked.

### Plan usage

A whole sweep asks each plugin for `usage`, and the board's footer shows a chip for each plan. A plan is `{ "id", "title", "plan", "unlimited", "limits", "at" }`, and each limit is `{ "name", "used", "resetsAt", "resets", "remaining", "entitlement" }`. `used` is a percentage. `resetsAt` is a timestamp, and `resets` is for a system that says when in words. `at` says when the numbers were true, for a plugin that reads them from a file.

## Links to other providers

A pull request that names `TR-7` in its description is work on that issue. The board finds that link itself. It reads the description of each change in the sweep for the patterns under `ids.written`, and it puts the change and the item on one task when the sweep holds both.

Each `written` entry has a regular expression in `find`. The id is the whole match unless `id` builds it from the groups, as `$1` does in the manifest above. A pattern can match text that is not an id, such as `UTF-8`. That links nothing, because no item in the sweep has that id.

A pattern for a link also lets `skbd new <url>`, `skbd attach <id> <url>` and the board's [command palette](./board.md) take that link. Put `"kind": "pr"` on the entry when the link is to a change.

`skbd split` separates two refs the board linked, and the next sweep leaves them apart.

### Filter sections

A plugin adds sections to the board's filter menu with `facets` under `ids`. Each facet reads one value out of an item's id.

```json
"facets": [
  { "key": "group", "title": "GitLab", "find": "^([\\w.-]+)/" },
  { "key": "project", "title": "Project", "find": "^([\\w.-]+/[\\w.-]+)[#!]", "under": "group" }
]
```

`find` is a regular expression over the id without its prefix, and the value is `$1` unless `value` builds it another way. An id the pattern does not match has no value in that facet. `title` heads the section. A facet with `under` has no section of its own, and its values are listed under the values of the facet it names. `key` is the name the person's choices are saved under, and two plugins that use one key share a section.

## Report a failure

An error from a function costs the plugin's own items, and the sweep prints its first line as a note.

A plugin can stop the sweep instead, when going on would hide a broken setup. It raises an error whose text is `skbd-failure:` followed by `{ "step": "..", "message": "..", "detail": [".."] }`. The scan exits with the message and prints each `detail` line under it. In Rust, `skbd_plugin_sdk::api::raised` builds that text from a `Failure`.

## An agent plugin

A plugin with the `agent` capability answers for one coding agent. The board starts the agent's program itself, in a terminal, with the arguments the plugin gives. The plugin reads the agent's saved sessions, so its manifest lists the directory they are kept in under `read`.

In Rust, implement `skbd_plugin_sdk::api::agent::Adapter` and export it with `skbd_plugin_sdk::export_agent!(MyAgent::new(skbd_plugin_sdk::Board));`. The helpers in `api::sessions` read the start, the end or every line of a session.

| Function       | Request                                 | Answer                                                                                                               |
| -------------- | --------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `about`        | `{}`                                    | `{ "title", "bin", "takesSettings" }`                                                                                |
| `prompt_args`  | `{ "first": prompt, "settings" }`       | the arguments that start the agent on a prompt                                                                       |
| `resume_args`  | `{ "first": id, "settings", "prompt" }` | the arguments that pick a session back up                                                                            |
| `transcripts`  | `{}`                                    | every saved session as `{ "id", "file", "born" }`                                                                    |
| `opening`      | `{ "file" }`                            | `{ "prompts", "cwd" }`, as the session began                                                                         |
| `session_here` | `{}`                                    | the session this process runs inside, or `null`                                                                      |
| `said`         | `{ "file" }`                            | what the person typed and what ended each turn                                                                       |
| `activity`     | `{ "file" }`                            | `"thinking"`, `"typing"`, `"idle"`, `{ "running": tool }`, `{ "waiting": "a command" }` or `null`                    |
| `session_name` | `{ "file" }`                            | the name the person gave the session, or `null`                                                                      |
| `state`        | `{ "file" }`                            | `working`, `blocked`, `idle` or `null`                                                                               |
| `hosted_args`  | `{}`                                    | arguments for an agent the daemon's terminal hosts                                                                   |
| `usage`        | `{}`                                    | what is left of the plan the agent runs on, as a list of plans                                                       |
| `settings`     | `{ "command" }`                         | the settings that have the agent run that command on each hook event, for an agent that takes its hooks as it starts |
| `hook_state`   | `{ "event" }`                           | `working`, `blocked`, `idle`, or `gone` when the session ended                                                       |
| `asking`       | `{ "event" }`                           | `{ "tool", "questions" }` when the event says the agent is about to ask with its own question tool                   |
| `turn_away`    | `{ "reason" }`                          | what the hook prints to refuse that tool with that reason                                                            |
| `set_hooks`    | `{ "command" }`                         | `{ "file", "changed", "problem", "notes" }`, after the board's hook went in or came out                              |

The board refuses an agent plugin with no `about`, or one whose `about` names no `bin`. It takes any other missing function to have nothing to say, but an agent needs `prompt_args` to start on a job, and `resume_args`, `transcripts` and `opening` to be resumed.

- `bin` is the program's bare name. `takesSettings` says the program takes hooks as `--settings`, the way Claude Code does.
- `opening` must give the prompts as they were typed, because the board finds an agent's session by the task id its first prompt names.
- `activity` is asked every few seconds for each agent on screen, so read only the end of the file for it.
- `usage` is the list described in [Plan usage](#plan-usage). A plugin that has to run its agent's program to learn the plan passes `"within"` to `skbd_exec`, so the program cannot hold the sweep up.

### An agent with a hooks file

An agent that reports its state through a hooks file of its own declares `hooks` beside `agent` and lists that file under `write`. `skbd hooks <agent>` calls `set_hooks` with the command the agent should run, which ends in `hook <agent>-state`. With `--remove` it passes no command. The agent then runs that command on each event, and the board passes the event to `hook_state`.

## A hook plugin

A plugin with the `hooks` capability and no `agent` keeps a hook of the board's in another program. `skbd hooks <name>` asks it to put its hook in. The built-in `git` plugin is one. It names a `pre-push` hook in git's global config, so the board reads a task again as soon as its branch is pushed.

| Function     | Request               | Answer                                                           |
| ------------ | --------------------- | ---------------------------------------------------------------- |
| `set_hooks`  | `{ "command" }`       | `{ "file", "changed", "problem", "notes" }`                      |
| `hook_event` | `{ "args", "input" }` | what the run means to the board, or `null` when it means nothing |

`set_hooks` gets the command the program should run, which is `"<skbd>" hook <name>`. The plugin adds whatever its program needs around it. `skbd hooks <name> --remove` passes no command.

- `file` says where the hook is kept, in words a person can read.
- `changed` says whether anything was written.
- `problem` says why the hook was left as it was, and `skbd hooks` fails with it.
- `notes` holds lines for `skbd hooks` to print.

When the program runs the command, the board calls `hook_event` with the arguments and the input the program gave it. The one answer the board acts on is a push.

```json
{ "pushed": { "url": "git@github.com:owner/repo.git", "branches": ["fix-it"], "after": "git" } }
```

The board reads again every task the push concerns. `after` names the program above the hook that is still sending. The board waits for that program to end first, because a hook that runs before a push would otherwise read the task too early.

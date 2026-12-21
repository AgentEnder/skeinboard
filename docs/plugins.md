# Plugins

A plugin teaches Skeinboard about another place your work lives, such as an issue tracker the board does not know. You install one from a directory, and the sweep asks it for your items along with GitHub and Linear.

GitHub and Linear are plugins too. The board is built with them, so they need no install, and they use the same contract as a plugin you write. Their source is in `plugins/github` and `plugins/linear`.

## What a plugin is

A plugin is a directory with two files.

```text
tracker/
  plugin.json   what the plugin provides and what it may reach
  plugin.wasm   the plugin, compiled to WebAssembly
```

Skeinboard runs the module with [Extism](https://extism.org). The module cannot open a file, start a program or reach the network by itself. It asks the board for each of those, and the board answers only for what `plugin.json` lists.

## Install a plugin

| To                                    | Run                                               |
| ------------------------------------- | ------------------------------------------------- |
| install every plugin in a folder      | `skbd plugin add <dir>`                           |
| install every plugin in a repository  | `skbd plugin add https://host/owner/repo`         |
| install one plugin of several         | `skbd plugin add <from> --only <name>`            |
| compile a plugin that is only source  | `skbd plugin add <from> --build`                  |
| replace one that is installed         | `skbd plugin add <from> --force`                  |
| list every plugin and what each needs | `skbd plugins`                                    |
| turn one off, or back on              | `skbd plugin off <name>`, `skbd plugin on <name>` |
| take one out                          | `skbd plugin remove <name>`                       |

A folder is a plugin when it holds `plugin.json`. `skbd plugin add` looks in the folder you name and up to four folders below it, so one repository can hold several plugins. An address that starts with `https://`, `ssh://`, `file://` or `git@` is a git repository, and the board fetches its newest commit to look at.

`skbd plugin add` loads each plugin first and installs nothing that does not load. When one plugin of several cannot be installed, none of them is. It then prints what each plugin may reach, so read that before you run a sweep. Plugins are copied to `~/.skeinboard/plugins/<name>`, with a note of the folder or the repository and commit each came from.

A plugin that lists `gh` under `exec` can do anything `gh` can do with your account. Install a plugin only when you trust its author with what it asks for.

A plugin that ships `plugin.wasm` runs only inside the limits its manifest sets. A plugin that ships Rust source and no `plugin.wasm` has to be compiled, and `--build` runs its build scripts on your machine with no such limits. Build only source you have read or trust.

### Turn a plugin off

`skbd plugin off <name>` keeps a plugin installed and stops the board loading it. A sweep skips it, its agent is not offered, and its ids and filter sections are no longer read. This works for the plugins the board is built with too, so `skbd plugin off linear` is how to stop sweeping Linear. The names are kept in the `plugins.off` setting.

### In the board

The settings window has a Plugins section. It lists every plugin with what it provides, and pressing one shows what it may reach, where it came from and its settings. Each plugin has a switch that turns it off or on, and an installed one has a remove button that asks before it removes.

Install there by typing a folder or the address of a git repository, or by choosing a folder. The board shows each plugin it found and what that plugin may reach, and installs nothing until you press install. A plugin that has to be compiled is marked, and the button reads "build and install".

## The manifest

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

| Capability       | The plugin provides                              |
| ---------------- | ------------------------------------------------ |
| `changes`        | your open pull requests or merge requests        |
| `issues`         | the issues or tickets assigned to you            |
| `change-actions` | merging a change, marking it ready, approving CI |
| `issue-actions`  | closing an issue                                 |
| `agent`          | a coding agent the board can start and read      |
| `hooks`          | a hook of the board's kept in another program    |

The sweep asks a plugin with `changes` or `issues` for items. An action goes to the plugin that owns the item and declares the capability. A plugin with `agent` adds a coding agent under the plugin's name, and `skbd config set agent <name>` chooses it for new work. Claude and Codex are built-in plugins of this kind. A plugin with `hooks` is one `skbd hooks <name>` can ask to put its hook in, as described in [A hook plugin](#a-hook-plugin).

### Permissions

| Permission | Lets the plugin                                                                     |
| ---------- | ----------------------------------------------------------------------------------- |
| `exec`     | run a program by its bare name, such as `gh`. A path is refused                     |
| `read`     | read files under a directory. A leading `~` is your home directory                  |
| `write`    | write one file, named whole, and read it back. A leading `~` is your home directory |
| `hosts`    | make HTTP requests to a host. With none listed the plugin has no network            |
| `env`      | read an environment variable                                                        |

The board resolves a path before it checks `read`, so `..` and a symbolic link do not lead out of a listed directory. A refusal names the entry the manifest is missing.

### Settings

Each entry under `settings` is one value the person can change. The board saves it in `~/.skeinboard/config.json` as `<plugin>.<key>`, lists it in `skbd config` and under the plugin in the settings window, and checks what is typed against its kind.

| Field     | What                                                                                 |
| --------- | ------------------------------------------------------------------------------------ |
| `key`     | one word of letters and digits. `limit` of the `tracker` plugin is `tracker.limit`   |
| `kind`    | `text`, `number` or `boolean`. Text when left out                                    |
| `default` | the value when the person set none. It has to be of the setting's kind               |
| `about`   | one line on what the setting is for                                                  |
| `env`     | an environment variable that overrides the file. Its name has to start with `SKBD_`  |
| `program` | a program under `exec`. The setting's value is the file the board runs for that name |

The plugin reads its own settings as config, each as text. With the SDK that is `skbd_plugin_sdk::setting("limit")`, and with Extism alone it is the PDK's config call. A plugin is handed its own settings and no other plugin's.

The sweep also passes a provider two of its settings directly. `<plugin>.org` and `<plugin>.limit` arrive as the `org` and `limit` of the scope, so a provider that declares them needs no config call for those. `<plugin>.defaultRepo` is the repository a bare number typed into the board means.

A setting with `program` lets the person point the board at another copy of a program the plugin runs. The plugin still asks for the program by its bare name.

## What the board asks

Each request is a call to a function the module exports. The request and the answer are JSON.

| Function | Request                        | Answer                                  |
| -------- | ------------------------------ | --------------------------------------- |
| `sweep`  | `{ "limit": 100 }`             | everything of yours that is still open  |
| `fetch`  | `{ "refs": ["tracker:TR-7"] }` | those items, whatever state they are in |

The board calls `fetch` for an item a task holds that left the sweep, which is how a task learns that its issue closed.

A plugin with more to say exports more functions. The board calls each one only when the module has it.

| Function    | Request                           | Answer                                                         |
| ----------- | --------------------------------- | -------------------------------------------------------------- |
| `for_task`  | `{ "items": [..] }`               | everything the plugin holds for one task, given all its items  |
| `detail`    | `{ "items": [..] }`               | the same items, with what costs more to read filled in         |
| `heard`     | `{ "items": [..] }`               | what other people said on those items                          |
| `act`       | `{ "do": "merge", "ref": "..." }` | what the action came to                                        |
| `spent`     | `{}`                              | what the plugin's calls cost since the board last asked        |
| `allowance` | `{}`                              | the system's own count of what is left, by counter             |
| `usage`     | `{}`                              | what is left of the plans the system sells, as a list of plans |

- `for_task` is how `skbd scan --task` finds an item that links to one of the task's, such as a ticket a pull request is attached to. Without it the board fetches the plugin's own items.
- `detail` gets every item the sweep gathered, and a plugin changes only its own.
- `heard` gets only items that moved since the board last read them.
- `act` needs `change-actions` for `merge`, `ready` and `approve-ci`, and `issue-actions` for `close`. The board picks the first plugin that answers for the item's ids and declares the capability.
- `spent` and `allowance` are for a system that meters its API. The board logs the cost and shows what is left. `allowance` answers with `{ "resources": { "graphql": { "limit": 5000, "remaining": 4000, "reset": 1796239500 } } }`, and the board keeps the first reading a plugin gives.

`skbd scan --no-<name>` leaves a plugin out of one run.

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
- `notes` holds what you should know about the answer. The sweep prints each one.

The board drops an item whose `ref` does not start with the plugin's own prefix, so a plugin cannot change what GitHub or Linear said.

## An agent plugin

A plugin with the `agent` capability answers for one coding agent. The board starts the agent's program itself, in a terminal, with the arguments the plugin gives. The plugin reads the agent's saved sessions, so its manifest lists the directory they are kept in under `read`.

| Function       | Request                                 | Answer                                                                                                               |
| -------------- | --------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `about`        | `{}`                                    | `{ "title", "bin", "takesSettings" }`                                                                                |
| `prompt_args`  | `{ "first": prompt, "settings" }`       | the arguments that start the agent on a prompt                                                                       |
| `resume_args`  | `{ "first": id, "settings", "prompt" }` | the arguments that pick a session back up                                                                            |
| `transcripts`  | `{}`                                    | every saved session as `{ "id", "file", "born" }`                                                                    |
| `opening`      | `{ "file" }`                            | `{ "prompts", "cwd" }`, as the session began                                                                         |
| `session_here` | `{}`                                    | the session this process runs inside, or `null`                                                                      |
| `said`         | `{ "file" }`                            | what the person typed and what ended each turn                                                                       |
| `activity`     | `{ "file" }`                            | what the agent is doing now, or `null`                                                                               |
| `session_name` | `{ "file" }`                            | the name the person gave the session, or `null`                                                                      |
| `state`        | `{ "file" }`                            | `working`, `blocked`, `idle` or `null`                                                                               |
| `hosted_args`  | `{}`                                    | arguments for an agent the daemon's terminal hosts                                                                   |
| `usage`        | `{}`                                    | what is left of the plan the agent runs on, as a list of plans                                                       |
| `settings`     | `{ "command" }`                         | the settings that have the agent run that command on each hook event, for an agent that takes its hooks as it starts |
| `hook_state`   | `{ "event" }`                           | what one of the agent's hook events says it is doing                                                                 |
| `asking`       | `{ "event" }`                           | `{ "tool", "questions" }` when the event says the agent is about to ask with its own question tool                   |
| `turn_away`    | `{ "reason" }`                          | what the hook prints to refuse that tool with that reason                                                            |
| `set_hooks`    | `{ "command" }`                         | `{ "file", "changed", "problem", "notes" }`, after the board's hook went in or came out                              |

The first four are required, and a plugin without one of the rest is taken to have nothing to say. `bin` is the program's bare name. `takesSettings` says the program takes hooks as `--settings`, the way Claude Code does. The board finds an agent's session by the task id its opening prompt names, so `opening` must give the prompts as they were typed.

`activity` is asked every few seconds for each agent on screen, so read the end of the file for it. `skbd_list` gives every `.jsonl` file under a listed directory. `skbd_read` takes `"lines": true` to end a read on a whole line, and `"holding": [..]` to keep only the lines that hold one of the given texts.

A whole sweep asks every plugin for `usage` and keeps the answers, and the board's footer shows a chip for each plan. A plan is `{ "id", "title", "plan", "unlimited", "limits", "at" }`, and each limit is `{ "name", "used", "resetsAt", "resets", "remaining", "entitlement" }`. `used` is a percentage. `resetsAt` is a timestamp, and `resets` is for a system that says when in words. `at` says when the numbers were true, for a plugin that reads them from a file.

A plugin that has to run its agent's program to learn the plan passes `"within"` to `skbd_exec`, as a number of milliseconds. The program then runs in an empty directory and is ended after that long.

An agent that reports its state through a hooks file of its own declares `hooks` beside `agent` and lists that file under `write`. `skbd hooks <agent>` calls `set_hooks` with the command the agent should run, which ends in `hook <agent>-state`, and `--remove` calls it with no command. The agent then runs that command on each event, and the board passes the event to `hook_state`. `hook_state` answers `working`, `blocked`, `idle`, or `gone` when the session ended. `skbd_write` takes `{ "path", "text" }`.

In Rust, implement `skbd_plugin_sdk::api::agent::Adapter` and export it with `skbd_plugin_sdk::export_agent!(MyAgent::new(skbd_plugin_sdk::Board));`. The helpers in `api::sessions` read the start, the end or every line of a session.

## A hook plugin

A plugin with the `hooks` capability keeps a hook of the board's in another program. `skbd hooks` lists every plugin that declares it, and `skbd hooks <name>` asks that one to put its hook in. The built-in `git` plugin is one. It names a `pre-push` hook in git's global config, so the board reads a task again as soon as its branch is pushed. Its source is in `plugins/git`.

| Function     | Request               | Answer                                                           |
| ------------ | --------------------- | ---------------------------------------------------------------- |
| `set_hooks`  | `{ "command" }`       | `{ "file", "changed", "problem", "notes" }`                      |
| `hook_event` | `{ "args", "input" }` | what the run means to the board, or `null` when it means nothing |

`set_hooks` gets the command the program should run, which is `"<skbd>" hook <name>`. The plugin adds whatever its program needs around it. `--remove` calls it with no command. In the answer, `file` says where the hook is kept, in words a person can read. `changed` says whether anything was written. `problem` says why the hook was left as it was, and `skbd hooks` fails with it. `skbd hooks` prints each line of `notes`.

The program then runs that command, and the board calls `hook_event` with the arguments and the input the program gave it. The one answer the board acts on is a push:

```json
{ "pushed": { "url": "git@github.com:owner/repo.git", "branches": ["fix-it"], "after": "git" } }
```

The board reads again every task the push concerns. `after` names the program above the hook that is still sending. The board waits for that program to end first, because a hook that runs before a push would otherwise read the task too early.

Pass `"each": true` to `skbd_exec` to run every program of a listed name on `PATH`. The answer is `{ "each": [{ "path", "ok", "stdout" }] }`, first found first. The `git` plugin uses it to find a git too old to run the hook. In Rust this is `exec_each`.

## Links to other providers

A pull request that names `TR-7` in its description is work on that issue. Neither GitHub nor the tracker records that link, so the board finds it. It reads the description of each change in the sweep for the patterns under `ids.written`, and it puts the change and the item on one task when the sweep holds both.

Each `written` entry has a regular expression in `find`. The id is the whole match unless `id` builds it from the groups, as `$1` does above. A pattern for a link also lets `skbd new <url>`, `skbd attach <id> <url>` and the board's [command palette](./board.md) take that link, and `"kind": "pr"` on the entry says the link is to a change. A pattern can match text that is not an id, such as `UTF-8`. That links nothing, because no item in the sweep has that id.

### Filter sections

A plugin adds sections to the board's filter menu with `facets` under `ids`. Each facet reads one value out of an item's id.

```json
"facets": [
  { "key": "group", "title": "GitLab", "find": "^([\\w.-]+)/" },
  { "key": "project", "title": "Project", "find": "^([\\w.-]+/[\\w.-]+)[#!]", "under": "group" }
]
```

`find` is a regular expression over the id without its prefix, and the value is `$1` unless `value` builds it another way. An id the pattern does not match has no value in that facet. `title` heads the section. A facet with `under` has no section of its own, and its values are listed under the values of the facet it names. `key` is the name the person's choices are saved under, and two plugins that use one key share a section.

`skbd split` separates two refs the board linked, and the next sweep leaves them apart.

## Write a plugin in Rust

`skbd plugin create <name>` writes the source of a new plugin into a directory named for it. The plugin builds as it is. It reports the issues listed in `~/.skeinboard/<name>/issues.json`, so replace that with a call to your tracker.

```sh
skbd plugin create tracker
skbd plugin add tracker --build
```

`--build` compiles the source to WebAssembly and puts `plugin.wasm` beside the manifest before it installs. It needs the target once, from `rustup target add wasm32-unknown-unknown`.

A plugin made this way declares the board's three functions itself and needs no crate of Skeinboard's. `--sdk` builds it on the `skbd-plugin-sdk` crate, which has those functions and the board's types ready. Name the crate's directory in a checkout of Skeinboard, or the URL of a git repository that holds it.

```sh
skbd plugin create tracker --sdk ~/repos/skeinboard/plugins/sdk
```

With the SDK a sweep looks like this.

```rust
use extism_pdk::{FnResult, Json, plugin_fn};
use skbd_plugin_sdk::api::{Scanned, Scope};

#[plugin_fn]
pub fn sweep(Json(scope): Json<Scope>) -> FnResult<Json<Scanned>> {
    let listed = skbd_plugin_sdk::exec("tracker-cli", &["mine", "--json"])?;
    Ok(Json(parse(&listed.stdout, scope.limit)))
}
```

| SDK function                | Needs   | Does                                                           |
| --------------------------- | ------- | -------------------------------------------------------------- |
| `exec(program, args)`       | `exec`  | runs a program and gives its exit status, output and errors    |
| `exec_each(program, args)`  | `exec`  | runs every program of that name on `PATH`                      |
| `read(path)`                | `read`  | reads a file as text                                           |
| `read_part(path, at, len)`  | `read`  | reads part of a file. A negative `at` counts back from the end |
| `env(name)`                 | `env`   | gives an environment variable, when it is set                  |
| `extism_pdk::http::request` | `hosts` | makes an HTTP request                                          |

Any language with an Extism plugin kit works. The module imports `skbd_exec`, `skbd_read`, `skbd_list`, `skbd_write`, `skbd_env` and `skbd_wait` from the `extism:host/user` namespace. `skbd_wait` takes a number of milliseconds as text and returns after that long, up to thirty seconds, because a plugin cannot sleep on its own. `skbd_exec` and `skbd_read` take a JSON request and return JSON, and a refusal comes back as `{ "refused": "why" }`.

A program a plugin runs gets the board's environment, without the variables other plugins list under `env`. A setting can choose the file a listed name runs, as `github.bin` does for `gh`, and the plugin never sees the path.

## When a plugin fails

A plugin that fails costs its own items and nothing else. The sweep prints a note that names the plugin and the first line of the error, and it still folds in what the other plugins said.

A plugin can stop the sweep instead, when going on would hide a broken setup. It raises an error whose text is `skbd-failure:` followed by `{ "step": "..", "message": "..", "detail": [".."] }`. The scan exits with the message and prints each `detail` line under it. `skbd_plugin_api::raised` builds that text from a `Failure` in Rust. GitHub does this when `gh` fails, and Linear does it for a token that is still a `secret://` ref. A plugin that cannot load is named in every sweep until you fix or remove it, and `skbd plugins` lists it as `BROKEN` with the reason.

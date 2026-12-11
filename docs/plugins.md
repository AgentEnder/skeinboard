# Plugins

A plugin teaches Skeinboard about another place your work lives, such as an issue tracker the board does not know. You install one from a directory, and the sweep asks it for your items along with GitHub and Linear.

GitHub and Linear are built in and need no plugin.

## What a plugin is

A plugin is a directory with two files.

```text
tracker/
  plugin.json   what the plugin provides and what it may reach
  plugin.wasm   the plugin, compiled to WebAssembly
```

Skeinboard runs the module with [Extism](https://extism.org). The module cannot open a file, start a program or reach the network by itself. It asks the board for each of those, and the board answers only for what `plugin.json` lists.

## Install a plugin

| To                                   | Run                             |
| ------------------------------------ | ------------------------------- |
| install the plugin in a directory    | `skbd plugin add <dir>`         |
| compile its Rust source first        | `skbd plugin add <dir> --build` |
| replace one that is installed        | `skbd plugin add <dir> --force` |
| list the plugins and what each needs | `skbd plugins`                  |
| take one out                         | `skbd plugin remove <name>`     |

`skbd plugin add` loads the plugin first and installs nothing that does not load. It then prints what the plugin may reach, so read that before you run a sweep. Plugins are copied to `~/.skeinboard/plugins/<name>`.

A plugin that lists `gh` under `exec` can do anything `gh` can do with your account. Install a plugin only when you trust its author with what it asks for.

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
  }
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

### Capabilities

| Capability       | The plugin provides                              |
| ---------------- | ------------------------------------------------ |
| `changes`        | your open pull requests or merge requests        |
| `issues`         | the issues or tickets assigned to you            |
| `change-actions` | merging a change, marking it ready, approving CI |
| `issue-actions`  | closing an issue                                 |
| `agent`          | a coding agent the board can start and read      |

The sweep asks a plugin with `changes` or `issues` for items. The board does not ask a plugin for actions or for an agent yet, so GitHub handles every action and the agents are Claude and Codex.

### Permissions

| Permission | Lets the plugin                                                          |
| ---------- | ------------------------------------------------------------------------ |
| `exec`     | run a program by its bare name, such as `gh`. A path is refused          |
| `read`     | read files under a directory. A leading `~` is your home directory       |
| `hosts`    | make HTTP requests to a host. With none listed the plugin has no network |
| `env`      | read an environment variable                                             |

The board resolves a path before it checks `read`, so `..` and a symbolic link do not lead out of a listed directory. A refusal names the entry the manifest is missing.

## What the board asks

Each request is a call to a function the module exports. The request and the answer are JSON.

| Function | Request                        | Answer                                  |
| -------- | ------------------------------ | --------------------------------------- |
| `sweep`  | `{ "limit": 100 }`             | everything of yours that is still open  |
| `fetch`  | `{ "refs": ["tracker:TR-7"] }` | those items, whatever state they are in |

The board calls `fetch` for an item a task holds that left the sweep, which is how a task learns that its issue closed.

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

## Links to other providers

A pull request that names `TR-7` in its description is work on that issue. Neither GitHub nor the tracker records that link, so the board finds it. It reads the description of each change in the sweep for the patterns under `ids.written`, and it puts the change and the item on one task when the sweep holds both.

Each `written` entry has a regular expression in `find`. The id is the whole match unless `id` builds it from the groups, as `$1` does above. A pattern can match text that is not an id, such as `UTF-8`. That links nothing, because no item in the sweep has that id.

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
| `read(path)`                | `read`  | reads a file as text                                           |
| `read_part(path, at, len)`  | `read`  | reads part of a file. A negative `at` counts back from the end |
| `env(name)`                 | `env`   | gives an environment variable, when it is set                  |
| `extism_pdk::http::request` | `hosts` | makes an HTTP request                                          |

Any language with an Extism plugin kit works. The module imports `skbd_exec`, `skbd_read`, `skbd_env` and `skbd_wait` from the `extism:host/user` namespace. `skbd_wait` takes a number of milliseconds as text and returns after that long, up to thirty seconds, because a plugin cannot sleep on its own. `skbd_exec` and `skbd_read` take a JSON request and return JSON, and a refusal comes back as `{ "refused": "why" }`.

## When a plugin fails

A plugin that fails costs its own items and nothing else. The sweep prints a note that names the plugin and the first line of the error, and it still folds in GitHub and Linear. A plugin that cannot load is named in every sweep until you fix or remove it, and `skbd plugins` lists it as `BROKEN` with the reason.

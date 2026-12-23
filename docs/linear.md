# Linear

Skeinboard works with GitHub alone. If your team also plans in Linear, give the board a token and your tickets join the same cards as the issues and pull requests they are linked to.

The Linear plugin is built in, so there is nothing to install. It does nothing until it has a token.

## Connect it

1. In Linear, open your account's **Security & access** settings and make a personal API key. Read permission is enough.
2. Open the board with the key in `LINEAR_TOKEN`.

```bash
LINEAR_TOKEN=lin_api_... skbd
```

An OAuth access token works too. The board never writes the token to disk, and no agent inherits it, so the variable has to be set each time you open the board. Export it from your shell profile, or have your secret manager fill it in.

`skbd scan` reads the variable from its own environment.

## What it adds

- A sweep also reads the unfinished tickets assigned to you.
- A ticket and an issue that Linear links to each other share a card. A ticket with a pull request attached shows on that pull request's card.
- Cards show each ticket's row and its project, and the filter has a section for Linear teams.
- **start work** on a ticket asks which repos the work needs, because a ticket does not name one.

Skeinboard reads Linear and writes nothing to it.

## The header says **no Linear**

The mark shows when the last sweep could not read Linear and you use it. Hover over it for the reason.

| Reason                                       | What to do                                                                                                       |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `linear skipped: LINEAR_TOKEN not set, ...`  | The board holds tickets, but it was opened without the token. Close it and open it with `LINEAR_TOKEN` set.      |
| `linear skipped: ...` with any other message | Linear refused the token or did not answer. The message is Linear's own. The GitHub half of the sweep still ran. |

A token that starts with `secret://` is a secret reference that nothing resolved. The whole sweep fails on it, so that a broken secret setup cannot leave tickets off the board unnoticed.

## Turn it off

With no token the plugin is idle, and most people can leave it so. To take it out of the settings and the sweep altogether, run `skbd plugin off linear`.

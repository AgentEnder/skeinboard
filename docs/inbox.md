# The inbox

The inbox shows every task as a thread of messages, in place of the columns. Open it to read what your agents said and to answer them.

Press `i`, the **✉ inbox** button in the header, or **View > Show Inbox**. The same key takes you back to the board. The button counts the threads that want a look.

![The inbox, with the list of tasks on the left and an agent's note in the open thread](../docs-site/public/pictures/inbox.jpg)

## The list

What waits on you comes first.

1. A task whose agent asked a question.
2. A task with a draft to read.
3. A task in **your move**. Its row says why.
4. A task with a message you have not read. Its title is bold and has a dot.
5. A task in **your move** marked **reminder**. A draft PR with green CI is one, because nothing is stuck until you mark it ready.
6. Everything else, with **ready to merge** first, then **in motion** and **in review**.

The count on the button covers the first four. A comment's thread in the [review pane](./review-pane.md) counts only when the agent needs an answer there. Any other reply in one gives the task a dot. Within each group the newest comes first. Done tasks are listed last, and only while the done drawer is open.

The search box and the [filters](./board.md#filters) work here as they do on the board. A spinner on a row means the task's agent is at work.

## A thread

The title bar says which column the task is in and why. It has buttons for the agent's **terminal**, the task's review pane, the open PR on GitHub, and the task's **details**. Opening a thread marks its messages as read.

Messages run oldest first.

| From                                  | What it is                                                                      |
| ------------------------------------- | ------------------------------------------------------------------------------- |
| `✻ Claude`, `◎ Codex`                 | what the agent said at the end of a turn, with the session's name if it has one |
| `agent's note`                        | a note the agent wrote on the task                                              |
| `agent on <task>`                     | a message from another task's agent                                             |
| `you`                                 | what you sent from the inbox or typed in the agent's terminal                   |
| `the agent asked`                     | a question, with your answer                                                    |
| `the agent showed a draft`            | a draft, with your verdict                                                      |
| `<name> reviewed`, `<name> commented` | a review or comment nobody has dealt with yet. **open ↗** goes to it            |
| `<name> asks for your review`         | somebody else's open PR                                                         |
| `record`                              | what the task was opened with                                                   |

Each comment on the task's changes is one line, with its file and line number. Press it to open the review pane at that code.

Quiet lines between the messages mark what happened to the task, such as `CI passed`, `new commits`, `approved` and `merged`. Press one with **↗** to open the PR or issue.

While an agent works, a line under the messages says what it is doing, as in `✻ Claude is running Bash`. An agent that `is waiting on background work` has ended its turn, but something it started is still running.

Drag to select text, across messages if you like, and copy it with `cmd-c`. Hover an age such as `3h` to see the date and time.

## Answer from the inbox

The box at the bottom sends a message to the task's agent. Press `r` to type in it and `cmd-enter` to send. The agent gets your words as you wrote them. If its terminal is gone, the agent is resumed to read the message, and a task with no agent gets a new one.

When several agents are open on the task, chips above the box name them. Pick the one you want to talk to.

Other things that wait on you show up above the box.

- **A question** has its form there. See [An agent asks you a question](./agents.md#an-agent-asks-you-a-question).
- **A draft** has a button that opens it beside the thread. See [An agent shows you a draft](./agents.md#an-agent-shows-you-a-draft).
- **Review comments** have two buttons. **address feedback** sends the comments to an agent, and **dismiss feedback** sets them aside.

## Keys

| Key                     | Does                                                |
| ----------------------- | --------------------------------------------------- |
| `j` `k` or the arrows   | open the next or the previous thread                |
| `r`                     | type a message                                      |
| `cmd-enter`             | send it                                             |
| `esc`                   | leave the box, or go back to the board              |
| `i`                     | go back to the board                                |
| `enter` `w` `b` `f` `c` | act on the open thread's task, as they do on a card |

The rest of the [board's keys](./board.md#keyboard) work too, except the ones that move between columns.

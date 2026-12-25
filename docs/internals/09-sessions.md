# Sessions

`playbook sessions` lists your recent agent sessions in one table, so you can see which ones still matter. It is read only. Design: [ADR-0024](../adr/0024-session-management-view-and-lifecycle.md), stage 1.

```
playbook sessions
playbook sessions --json
```

## Columns

| Column | Where it comes from |
|---|---|
| State | From the session row the hooks write: `working`, `waiting`, `idle`, `stale` (no activity for 3 days), `crashed`, `closed`, or `done` (the pull request of the branch is merged or closed). |
| Session | The first 8 characters of the session id. |
| Repo, Branch | The repo from the session row. The branch from the last assistant turn of the transcript, or the branch the session started on when the transcript has none. |
| Worktree | Whether the directory the session started in is a linked git worktree, with the playbook convention that made it (`cc` for `playbook cc launch worktree`, `wu`, `agent`, `review`), `main checkout`, or `gone` when the folder no longer exists. |
| Link | The PR of the branch from `gh pr list --head`, or `issue #N?` when only the branch name has a number (the `?` marks a guess). A session on `main` has no PR link. |
| Last | Time since the newest of the row's times and the transcript's last turn. |
| Context | Input plus cache read plus cache write tokens of the last assistant turn, the size of the prompt the model last read. `-` without a transcript. |
| Cost | The session's cost as the status line last recorded it. `-` in the table and `null` in the JSON when it recorded none. |

Reads: the session rows in `playbook.db`, the tail of each listed transcript for its branch and context, the first transcript lines for its working directory, the status line's cost store, `git` for the worktree and `git status`, and `gh` for the PR. `gh` and `git` calls have timeouts. A missing `gh` or no network leaves the link empty.

## Sweep dry run

```
playbook sessions sweep --dry-run
```

For each finished session, one line says what a sweep would do with its worktree. The verdict comes from the same guards as `playbook worktree remove`: the branch landed, the tree is clean, no live lock and no process using it. A session with activity in the last 15 minutes is left alone, a stale one is listed but not swept, and one with no worktree is only told to close. The flag is required, because only the dry run exists. It removes nothing, stops no process and closes no tab or pane (ADR-0024, stage 4).

## What it never does

- It writes nothing, removes nothing and stops nothing.
- A finished or stale session gets a printed suggestion. When its worktree has uncommitted changes, the suggestion starts with `!` and says nothing is removed.
- It stores and prints no prompt text. The `--json` output holds ids, names, paths, counts and times (epoch seconds, UTC).

## Limits

- The working directory is the first one the transcript records. A session that moves into a worktree later shows where it started.
- Only sessions with a row are listed. A session that started before the hooks were installed has none.
- Codex sessions are not listed, because no hook writes a row for them. The JSON has no `messages` or `unpriced_messages` field since 0.46.0.

The list covers sessions with activity in the last 7 days. A database that cannot be read is an error, because the rows are the only source of the list.

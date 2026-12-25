# Data folder

Every database a playbook tool creates lives in `~/.ae/playbook/data`, shared by `playbook` and `playbook-code`. It is owner only (mode 0700) and is made when the first database opens. `playbook path data` prints it.

## What is in it

| File | Holds | Safe to delete |
|---|---|---|
| `config.db` | All settings: the global, org, repo and per-app tiers, plus the internal `state` table | No: it is your configuration |
| `memory.db` | The memory graph: one row per fact and per link, built from the fact files | Yes: `playbook memory rebuild` makes it again |
| `playbook.db` | The session rows the hooks write (`sessions`, `session_events`, `lifecycle_actions`) and the cost totals the status line writes (`session_cost`, `day_cost`) | Yes, but `playbook sessions` and the local month total start again from empty |
| `usage.db` | Token and cost events of the retired usage dashboard. Nothing reads it now, and `playbook gc` names it | Yes, once you do not need the history |
| `gate/<owner>/<repo>/<worktree-id>.db` | Gate records of one worktree (`gate record`, `gate check`) | Only when the worktree is gone |
| `watch.db` | Watch mode: polling cursors, events already seen, and the work queue | No: deleting it forgets what was seen and what is queued |
| `watch/audit.jsonl` | Watch mode: one line per decision, rotated at 10 MiB, five files kept | Yes: it is a record, nothing reads it back |
| `watch.lock` | The one-instance lock of watch mode, held by the OS while a watch process runs | Yes |
| `code/<owner>/<repo>/store-v<N>.sqlite3` | The code index of a repo: one store for all its worktrees, with a `<worktree-id>.lock` run lock beside it | Yes: `playbook code index` rebuilds it |

Per-worktree gate files keep worktrees of one repo apart, as the old `repos/<owner>/<repo>/<worktree-id>/` folders did. The code store holds one manifest per worktree and one copy of each distinct file content, so worktrees share the parsing work and the disk, and a query still sees only its own worktree's paths. Memory facts stay Markdown files under `~/.ae/playbook/memory` and are the source of truth for `memory.db`. Plans, implement notes and worktree folders stay under `repos/`.

## How databases got here

Earlier versions kept these files elsewhere:

| Now | Before |
|---|---|
| `data/config.db` | `~/.ae/playbook/playbook.db`, one folder up (settings only, not the session file) |
| `data/playbook.db` | `data/sessions.db` |
| `data/memory.db` | `~/.ae/playbook/memory/memory.graph.json` |
| `data/gate/<owner>/<repo>/<worktree-id>.db` | `~/.ae/playbook/repos/<owner>/<repo>/<worktree-id>/state.db` |
| `data/code/<owner>/<repo>/store-v<N>.sqlite3` | `data/code/<owner>/<repo>/<worktree-id>.db`, and before that `~/.ae/playbook/repos/<owner>/<repo>/<worktree-id>/code/index.sqlite3` |

The first command that needs a database moves the old file. The move never deletes data found nowhere else:

- Copy: SQLite's `VACUUM INTO` reads a consistent snapshot including the write-ahead log. The copy is checked table by table and renamed into place only if row counts match. Playbook holds the old file's write lock meanwhile, so no writer can add a row between copy and rename.
- Rename: the old file, with its `-wal` and `-shm` files, becomes `<name>.migrated`. An earlier `<name>.migrated` that reads as a sound database came from such a move and so its rows are in the new file, and it is replaced. One that does not read was parked as corrupt and stays, and the new copy takes a numbered name (`.migrated.1`). The `.migrated` copies are kept. Delete them by hand once the new store works. The code index is a cache, so it moves by a plain rename.
- Lock: a folder `<name>.db.migrate.lock` next to the new file stops two processes moving the same file. One older than five minutes is treated as left by a killed process.
- Notice: one line to stderr, only on a terminal. Hooks never print it.

If the move cannot finish (another process holds the lock, or the old file is busy), the command keeps using the old file for that call, and the next call tries again. A setting or gate verdict is never hidden behind an empty new file.

If both files exist, because an older playbook recreated the old path, the rows are merged by primary key and the old file is renamed again:

| Data | Rule |
|---|---|
| `config.db` | The row with the later `updated_at` wins. Values imported from a leftover `config.json` count as oldest |
| Gate phase rows | The later `recorded_at` wins. The rounds of one plan and phase come whole from one file, never mixed |
| Rows only in the old file | Added |

The graph is the one exception to copying. `memory.graph.json` is derived from the fact files, so `memory.db` is rebuilt from them and the file is renamed to `memory.graph.json.migrated`. If an older playbook writes the file again, it is folded in the same way the next time a tool reads the graph. `playbook memory export --json` prints the graph in the old file's shape.

A file that is not a database is left where it is, or renamed to `.migrated` for the settings database, and the notice names it.

`sessions.db` follows its own rules. A hook or a command moves it on the first open of `playbook.db`. When both files exist, `playbook.db` keeps its rows and the old file is renamed to `.migrated` unread, because a merge by primary key would drop events. A corrupt `sessions.db` is renamed aside and a new `playbook.db` starts. While the move cannot run, the hook skips its write and creates nothing. The status line never moves the file: it skips its cost write until a hook has moved it, and the next render adds the whole difference. `playbook doctor check` says so in the `store schema` row while `sessions.db` waits. `costs.db`, made only by builds from `main`, is not moved: `playbook gc` names it.

> [!WARNING]
> Older playbook versions (0.25.0 and earlier) keep working but read and write the old paths. Upgrade every installed copy.

## Schema version

`config.db` and `playbook.db` each carry a `schema_version` row in a `meta` table, both at version 1 today. On open, a database stamped newer than the build is refused before anything is written, with an error that names both versions and says to run `playbook upgrade`. An equal or older database opens and is stamped. A database from before the row existed counts as version 0, so it always opens. A `schema_version` that is not a whole number is also refused, with nothing changed. A change to either layout bumps its version, so an older build refuses the changed database instead of misreading it.

`usage.db` stopped at version 6 when the usage dashboard was removed ([ADR 0067](../adr/0067-remove-the-usage-feature.md)). Nothing writes it now.

## Cache folder

Files that can be fetched again live in `~/.ae/playbook/cache`, next to the data folder and not in it. Older releases kept `litellm-prices.json` and `litellm-prices.stamp` there for the usage dashboard. Nothing reads them now, and both are safe to delete. `playbook uninstall` and `playbook gc` leave the folder alone.

## Look at it

`playbook doctor check` has a row for the folder: path, file count, kilobytes, any `*.migrated` leftovers or `.tmp-` copies, and per-worktree databases that match no worktree of this clone. Those belong to removed worktrees or another clone of the repo. Check before deleting.

A second row, `store schema`, shows the version stored in `usage.db`, `config.db` and `playbook.db` next to the one this build writes. It reads the files without changing them. A newer database shows as a failure with `run: playbook upgrade`.

`playbook worktree sweep` and `playbook worktree remove` delete the gate database of the worktree they remove, and drop its rows and run lock from the code store, unless another registered worktree still maps to the same id. `playbook code index` also removes content that no worktree lists and worktree rows whose folder has been gone for over a week. It deletes store files of older schema versions once nothing has touched them for thirty days. The first `playbook setup` after an upgrade deletes the old per-worktree code files.

## Uninstall

`playbook uninstall` leaves the data folder alone, like memory and every other piece of state.

## Repo folders

Files that are not databases live under `~/.ae/playbook/repos/<owner>/<repo>/`, where `<owner>/<repo>` comes from the `origin` remote. The folder is the same from every checkout and every worktree of the repo, so anyone can work the path out with `git remote get-url origin`.

| Folder | Holds | Printed by |
|---|---|---|
| `plans/` | Plans, their quality reports and checkpoints | `playbook path plans` |
| `implement/` | Per Work Unit briefs and progress notes | `playbook path implement` |
| `worktrees/` | Worktrees `/playbook:implement` creates | `playbook path worktrees` |
| `handoff/` | Handoffs saved with `playbook handoff save` | `playbook path handoff` |

Earlier versions kept `plans/`, `implement/` and `worktrees/` one level deeper, in `<worktree-id>/`, and handoffs for every directory in `runtime/handoff/`. The first call that needs a folder copies old files in. Nothing is deleted or overwritten:

- `plans/` and `implement/` are copied from every old `<worktree-id>/` folder. A name that already exists in the new folder is left alone, and the clash is counted in the note.
- `worktrees/` is not copied. It holds live git checkouts, which a copy would break. Old ones stay where they are and keep working.
- Handoffs for the current directory, and the directories under it, are copied from `runtime/handoff/` the first time a session starts there. A marker in `handoff/.copied/` stops a handoff that a session already read from coming back.
- A `MOVED.txt` beside the old files says where the copy went and marks the copy as done. One line goes to stderr when files were copied.

Outside a repo with an `origin` remote, handoffs stay in `runtime/handoff/` and the other kinds report that no folder can be resolved.

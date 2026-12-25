# Status line budget

The playbook status line shows what a session costs and how close each limit is. It reads the `rate_limits`, `cost` and `prompt_cache` objects that Claude Code passes on stdin, plus a few usage fields of the Claude Code config file. It reads no token and calls no endpoint ([ADR 0050](../adr/0050-limits-from-claude-data-not-the-login-token.md)). The code is `crates/cli/src/statusline/`.

## Where a limit comes from

| Account | What can be read | Source | Tag |
|---|---|---|---|
| Claude Pro or Max | The 5 hour and the weekly window: percent used and reset time. | The `rate_limits` object Claude Code passes to the statusline command on stdin ([statusline docs](https://code.claude.com/docs/en/statusline)). The playbook statusline keeps the latest copy in `~/.ae/playbook/data/rate_limits.json` (owner only). | `measured` |
| Behind a Claude apps gateway | The spend limit: percent, reset time and, when the gateway and Claude Code are new enough, dollars used, the dollar limit and the period. | `rate_limits.spend_limit` in the same statusline input. | `measured` |
| Enterprise, or Claude Code with a cache | The monthly spend limit in dollars and the dollars used, and the two windows when the plan has them. This source is not documented and can change or be missing. | The usage numbers Claude Code caches in its config file (`~/.claude.json`, or `$CLAUDE_CONFIG_DIR/.claude.json`): `cachedUsageUtilization.utilization.spend.limit` and `.used` (minor units, dollars only, skipped when `spend.enabled` is false), its `utilization.five_hour` and `utilization.seven_day` windows and `fetchedAtMs`, plus the two rate limit tier names under `oauthAccount` for the plan. Only these fields are read. Claude Code does not refresh this cache in normal sessions, so the playbook status line runs `claude -p /usage` to do it (see the notes below). | `cached`, with how old it is |
| API organization | Nothing automatic. The organization budget is set in the Console and no documented API reads it. The Admin API needs an organization admin key and returns usage and cost reports, not the limit. | `usage.budget.monthlyUsd` and `usage.budget.weeklyUsd`, set by you. | `manual` |

Notes:

- When the status line has no dollar figure on stdin and the cached spend figure is over an hour old, `playbook statusline` starts one background `claude -p /usage` run. Claude Code then rewrites its own cache with its own login, and the playbook still reads no token and calls no endpoint. It runs at most once an hour for each Claude config, also after a failed run. It needs `claude` on the `PATH` the status line gets, and `STATUSLINE_USAGE_PROBE=false` turns it off. The run costs no tokens and takes about a second. If Claude Code cannot refresh (offline or logged out), the cache stays old, the `(Xh old)` label stays, and the run repeats once an hour.
- A statusline reading that carries one window keeps the other window as stored, with its own read time, until that window resets. A reading is stale (tagged `stale`) as soon as one part held is over 6 hours old.
- Every Claude Code session sends the limits from its own last reply, so an idle session sends old, lower numbers. Per part (5 hour, weekly, spend limit), a new reading replaces the stored one only when it is newer: the same reset time and an equal or higher figure (usage only grows inside a window), or a later reset time (a new window). A lower figure or an earlier reset time is dropped and the stored part keeps its read time, so only a reading that confirms a part keeps it fresh. A stored part whose reset time has passed is replaced by any reading.
- The statusline input has no limit data on an API key account, and a Pro or Max account gets it only after the first response of a session. The plan windows show up once you have used Claude Code with the playbook statusline (`playbook statusline`). Each window can be missing, and Claude Code drops a window after its reset time, so playbook does the same.
- Playbook reads only what Claude Code already passes to a local command and a few plan and usage fields of the Claude Code config file. It calls no endpoint with your login, reads no credential store, keeps no email, name, id or organization in the limits code, and writes nothing into Claude Code settings or memory. The stored file holds percentages, reset times and the gateway dollar limit, and no account, token or session id.

## The statusline budget line

When the 7 day or 5 hour window is reached, or its pace reaches the cap before it resets, the statusline prints a fourth line. It reads only the `rate_limits` the statusline already receives on stdin, so it adds no network call and no database scan.

| Window | Reached | On pace to reach it |
|---|---|---|
| 7 day | `! 7d CAP HIT` | `! 7d cap in 2d3h` |
| 5 hour | `! 5h CAP HIT` | `! 5h cap in 1h20m` |

- **Time left.** Days and hours when it is a day or more (`4d9h`, `2d`), hours and minutes under a day (`1h20m`, `3h`), minutes under an hour (`45m`) and `<1m` under a minute. Each rounds down.
- **When it is absent.** On a window within its cap, past its reset time or with no reset time, the line is left out and the statusline keeps its other lines. A window that is not yet reached also stays out of the line in its first hour, because the pace is not known yet; a reached window shows at any time. Line 3 keeps its own percentages.
- **Colour.** The line is red, and the leading `!` and the words carry the meaning, so it reads the same without colour.
- **Width.** The line is fitted to `COLUMNS` (120 when unset, and 0 when it is not a number, which leaves only the 7 day segment). The 7 day segment comes first and is kept, and the 5 hour segment is dropped whole on a terminal too narrow for both.
- **No switch.** There is no setting that hides the line.

### The monthly dollar figure

A seat billed by usage has no 5 hour or 7 day window. It has a monthly dollar limit, which Claude Code keeps in the `spend` block of the `cachedUsageUtilization` entry of its config file (`~/.claude.json`, or `$CLAUDE_CONFIG_DIR/.claude.json`). The statusline reads that block, so the same fourth line carries one more segment. It reads the file only when stdin has no dollar figure, and skips a file over 512 KiB.

| State | Text |
|---|---|
| Pace passes the limit | `! acct $986 / $1,500 mo, cap in 1d` |
| Limit reached | `! acct $1,600 / $1,500 mo CAP HIT` |
| Pace stays under | `acct $410 / $1,500 mo, on pace` |
| Pace lands near the limit | `acct $1,200 / $1,500 mo, near cap` |
| Under an hour into the month | `acct $986 / $1,500 mo` |
| Cache older than six hours | `acct $986 / $1,500 mo (10d14h old)` |

- **This chat.** Beside a figure Claude reports, the segment before it shows this chat's cost, `cost.total_cost_usd` from stdin, as `chat $1.20 | acct $412 / $1,000 mo, on pace`. It is left out when the chat has cost nothing yet, and beside the local figure, which is not the account's. It is the first segment dropped on a narrow terminal, since line 3 already shows the same cost.
- **No personal data.** Only the dollar amounts are read from the config file. The email, names and ids next to them are never shown.
- **Which source wins.** The amount used and the limit come from the first source that has them: the statusline reading when it carries dollars and was read within six hours (a Claude apps gateway sends it), then the cache. The cache must have been fetched this UTC month and not in the future, because a figure from last month says nothing about this one. With neither, a monthly budget falls back to this machine's own cost totals (see "A budget alone" below); without a budget the segment is left out, and so is a figure of zero used.
- **A stale cache.** Claude Code writes the cache when it fetches usage, and the `/usage` view does that, so it can be days old. After six hours (`STALE_SECONDS`) the figure is still shown, because spend only grows within a month, but with its age and without a projection. It is red only when the amount already passed the limit.
- **Your own budget.** `usage.budget.monthlyUsd` replaces the limit when it is lower than the one Claude reports, and the text then says `mo budget` instead of `mo`. A higher budget changes nothing.
- **A budget alone.** With no gateway reading and no cache figure, a monthly budget compares against what this machine spent in the calendar month of the status line's time zone. The text says `mo budget (local)` because other machines do not count. The sum covers all accounts on the machine. The status line keeps these totals in its own database, `~/.ae/playbook/data/costs.db`, and no longer reads `usage.db`. Each render with a session id and a cost adds the change in that cost to the row for today. The file has three tables: `sessions` (the last cost of each session), `day_cost` (one row per session and local day) and `meta` (the time of the last prune). A session that runs past midnight splits its cost across days. A cost that drops by more than ten cents counts as a session that started over. Once a day the status line removes rows older than 400 days. The file starts empty, so it holds nothing from before the first render. The month total lives for 10 seconds (`LOCAL_TOTAL_CACHE_SECONDS`) in `monthly-local-total` under the statusline cache folder. A render waits at most 50 milliseconds for the database. When another process holds the lock, the render skips its write and the next render adds the whole difference. When the file is missing, locked or damaged, the segment stays out. Every render with a session id and a positive cost creates `costs.db`, with or without a budget.
- **Not the whole account.** Apart from the local figure, the amount comes from Claude Code, not from this machine's transcripts. Whether it counts the whole organization or only your seat is not documented, so the line never calls it the organization total.
- **No 5 hour note.** When the data has no 5 hour window the line says nothing about it.
- **Narrow terminals.** The words after the figure go first, then the chat cost, then the whole segment. The 7 day alarm is kept.

### Where each window lands on line 3

Line 3 shows each window's percent and, once the window has run for an hour, where it lands at its reset if use goes on at the same pace. The pace maths is the same as line 4.

| Line 3 reads | Meaning |
|---|---|
| `5h 42% → 88% at 14:00` | The 5 hour window is at 42 percent and lands at 88 when it resets at 14:00. |
| `7d 31% → 70%` | The 7 day window is at 31 percent and lands at 70 when it resets. |
| `5h 42% (4h30m left)` | The 5 hour window has no projection: it is under an hour old, or it has reached its cap. |
| `Rate 7d: 60%` | No pace yet, or the window has no reset time. Shown above 50 percent only. |

- **Colour.** The projection is red past 100 percent, yellow from 80 and green below. A projection past the cap also gets a red `!` alarm on line 4.
- **Reached windows.** A window at its cap shows no projection. The 7 day window shows only its percent and the 5 hour window adds the time left to reset. Line 4 says `CAP HIT`.
- **Large numbers.** A projection over 999 percent is written `>999%`.
- **Clock.** The reset time uses `PLAYBOOK_TELEMETRY_TZ` (`utc` or `local`) and is local time otherwise.
- **When it is absent.** Without `rate_limits` on stdin (an API key, Bedrock, Vertex, or before the first reply) the window segments are left out.


## Next message estimate

Line 3 of the statusline shows what the next message will cost at least, and warns when the prompt cache has gone cold. It replaced the per minute rate.

| Line 3 reads | Meaning |
|---|---|
| `$1.2345 (next ≥$0.10, warm 4m left)` | The cache is warm. The next message reads the current context from the cache at the cache read price, and the cache expires in 4 minutes. |
| `$1.2345 ! cold cache, next ≥$1.25` | The cache expired, or the model changed. The next message writes the whole context to the cache again, so it pays the write price. The line is red. |
| `$1.2345 (next ≥$0.10)` | The price is known but the cache state is not (no usable transcript, or no cache write in it). |
| `$1.2345` | No estimate: the model has no price in the table, or the context is empty. After `/clear` the context is empty until the first reply. |

What the figure counts:

- **A lower bound.** It prices only the input side of the context the session already holds. The next message also writes the previous reply and the new prompt to the cache and pays for its output, so the message costs more than the figure. The figure rounds down to the cent, and a value under one cent shows as `<$0.01`.
- **Where the numbers come from.** The token counts and the model id come from the statusline input. The cache state comes from the `prompt_cache` object Claude Code sends on stdin (v2.1.251 and later): `warm`, `ttl`, `expires_at` and `recache_tokens_if_cold`. The countdown is `expires_at` minus now, and under a minute it shows seconds (`warm 45s left`). The cold figure prices `recache_tokens_if_cold` at the write price of `ttl`. The cache is cold when `warm` is false or `expires_at` has passed, and unknown when `caching_observed` is false (caching off or not reported).
- **Older Claude Code.** Without `prompt_cache`, or when it is warm with no `expires_at`, the time of the last request and the cache tier (5 minutes or 1 hour) come from the tail of the session transcript, which the statusline reads on each render (at most 2.25 MiB). The tier is the one of the last cache write the session made. A cache read refreshes the cache lifetime, so the countdown starts at the last request.
- **Refresh.** `playbook setup` sets `statusLine.refreshInterval` to 5 seconds whenever the status line runs `playbook statusline`, replacing any other value, so the countdown keeps ticking while you are idle. A status line that runs another command is left alone. `playbook doctor` warns on layer 5 when the interval differs. Without a refresh interval the countdown stays stale until the next event.
- **Model switch.** A different model starts a new cache, so a switch seen in the transcript shows the cold warning even when `prompt_cache` says warm. Its price uses the 5 minute write, because the tier of the new model's cache is not known.
- **Not seen.** A tool call or subagent that runs longer than the cache lifetime turns the line red during the turn, because the transcript records a message only when it ends. A change to the system prompt also breaks the cache, and the estimate cannot see it.
- **Prices.** They come from the price table built into the binary (`crates/telemetry/src/price_table.rs`). A model that is not in the table shows no estimate.

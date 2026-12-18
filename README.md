# crowsnest

> **This is a modified version of [crowsnest](https://github.com/friesentius/crowsnest) by Tyler Friesen**, kept in a private repository and licensed, like the original, under MIT OR Apache-2.0.
> It is based on upstream 0.2.0. What was changed is listed in [NOTICE](NOTICE); the main changes are that remote second mates' workers and machines are shown (see [Remote second mates](#remote-second-mates)), and a layout made for watching several machines in a narrow pane: a roster section and a host box per machine.
> The install instructions below are upstream's.

A read-only terminal dashboard for a [firstmate](https://github.com/kunchenguid/firstmate) fleet.
Run it in a pane beside firstmate to see, at a glance, every crewmate, its no-mistakes pipeline, its pull request's checks, your self-hosted CI runners, the host's health, and how much of each agent usage window is spent.
It is written in Rust with [ratatui](https://ratatui.rs), and it is a single binary.

```text
╭ ¹crowsnest · Workers firstmate @ deckhand ──────────── 14:27:06 ↻ 40s · Δ12m ╮
│  ? 1 asking you   ◆ 1 at gate  ◐ 4 working  ○ 3 idle  ⚑ 8 held calls         │
├──────────────────────────────────────────────────────────────────────────────┤
│   STATE      TASK                             PIPELINE  PR · CI          AGE │
├─ ▣ deckhand (this machine) · 6 workers ──────────────────────────────────────┤
│   NEEDS YOU 1                                                                │
│ ▸ ? CAPTAIN  TUI dashboard: live status of c…           -                47s │
│              needs you: promoted to ship; building crowsnest v1 (Roster, Ru… │
│   WORKING 3                                                                  │
│   ◐ WORKING  Pantry: guided-tour review foll… ✓✓✓✓✓✓✓✓◐ #122 ◐ 3/4       41m │
│              nm ci round 2: CI checks running, waiting for results... (34m … │
│   ◐ WORKING  Bookshop phase 1a: dev matches … ✓✓✓◐····· -                 6m │
│              nm test starting: claude producing output (6s ago)              │
│   ◐ WORKING  Bookshop phase 1b: security hea…           -                 2m │
│              no-mistakes fix round, waiting until 14:36                      │
│   WAITING 2                                                                  │
│   ○ IDLE     millwork                                   -                  - │
│              no workers                                                      │
│   ○ IDLE     timesheet                                  -                 9d │
│              no workers                                                      │
├─ ▣ fm-office · 3 workers ────────────────────────────────────────────────────┤
│   ~ UNKNOWN  office                                     -                  - │
│              2 workers: 1 working, 1 waiting                                 │
│   WORKING 1                                                                  │
│   ◐ WORKING  glpi-audit                                 -                 4m │
│              reading the audit log schema                                    │
│   WAITING 1                                                                  │
│   ◆ GATE     app-reschedule-fix                         #122 ◐ 3/4       20m │
│              validating the reschedule fix                                   │
│                                                                              │
│   HELD CALLS 8  answer these in chat with firstmate                          │
│    ⚑ webshop-shop-price-ids-2                                        held 8d │
│    ⚑ webshop-release-dev-to-main                                     held 5d │
│    ⚑ webshop-vps-shared-deploy                                       held 4d │
│    ⚑ bookshop-vps-shared-deploy                                      held 4d │
│    ⚑ pantry-storage-r2                                               held 4d │
│    ⚑ brand-direction-later                                           held 3d │
│    ⚑ notes-macros-later                                              held 1d │
│    ⚑ pantry-sitemap-cache                                            held 1d │
├──────────────────────────────────────────────────────────────────────────────┤
│ next pantry-release-0-4-0 - Next: pantry release 0 4 0                       │
╰──────────────────────────────────────────────────────────────────────────────╯
╭ ³HOST deckhand ─────────╮╭ HOST fm-office ── ↻ 20s ╮╭ ⁴USAGE ────────────────╮
│ load ▃▄▄▄ 3.42  16 cpu  ││ load ▃▂▂▃ 1.25  8 cpu   ││ copilot p… ━━━━━━ 100% │
│ mem  ━━━─  72% 9.0G     ││ mem  ━╸──  38% 19.5G    ││ claude se… ━━───│  41% │
│ swap ━───  25% 6.0G     ││ swap ────   5% 7.6G     ││ claude we… ━━──│─  35% │
│ disk / 61%  /home 78%   ││ disk / 40%  /srv 75%    ││ claude Fa… ━───│─  11% │
│ psi  mem 0.4%  cpu 6.1% ││ psi  mem 0.1%  cpu 3.5% ││ +2 more windows        │
╰─────────────────────────╯╰─────────────────────────╯╰────────────────────────╯
 ↑↓  select  ⏎  detail  ?  help  q  quit       nm 9s gh 25s quota 2m remote 20s
```

That is an 80-column pane watching this machine and one remote second mate's.
Rows are grouped by where they stand, under a heading with how many: NEEDS YOU (asking you, blocked, failed or stale), WORKING, WAITING (at a gate, paused, idle or not known), then DONE, most urgent first in each; the arrows move down the board in that order.
A row goes by its task's title where firstmate has one, else its id, and the task name takes the width the other columns leave.
The PIPELINE column, a strip of the run's steps and the step it is on, is there only while a row has a no-mistakes run, and a row without one leaves it empty; when the task name would get fewer than 28 columns it gives up the strip first, then the project column goes, then the step where a strip can take its place.
The second line is a short plain summary: why it needs you, what its run or its last status line says (without the `key=value` fields a status line may end with), or nothing when the first line says it all, as for a working agent that has said nothing yet.
A done row is one dim line at the bottom of its section, its PR in the PR column.
A row that changes while you watch says `changed 0s ago` at the end of its second line for 10 seconds; the AGE column says how long ago its last status line was.
When remote second mates run on other machines, the roster has one section per machine, this one first and titled with its name, then each remote machine under its SSH alias, each listing only that machine's work (a section with nothing to show says so in a line). A remote machine's second mate leads its section, and its second line counts its workers by where they stand and how many of its decisions wait for you (`3 workers: 1 working, 1 waiting, 1 done · 2 decisions waiting`); it shows no PR, since any PR is one of its workers'.
Below 140 columns, rows the workers leave free list the held calls, oldest first, as the HELD CALLS panel does at 140 columns or more.
Below it each machine has a HOST box: side by side while they fit, and wrapping onto more rows as machines are added (with the usage panel beside them, four machines make two rows of two at 80 and at 120 columns). A box shows the 1-minute load with a sparkline of its recent readings, gauges for memory and swap (and, in a wide box, a sparkline of memory too), disk use and pressure.
The USAGE panel beside them shows how much of each window is used (quota-axi reports what is left, crowsnest flips it), most-used first, with the reset time beside it where there is room. Usage is shared by every machine, so there is one panel.
A `│` tick on each bar (`|` with `--ascii`), in a colour of its own, marks the target: the use an even pace would have reached by now, which is how much of the window's time has passed (92% of the way through the week, a tick at 92%). Fill past the tick is ahead of pace, fill short of it is behind. The bar's own colour still follows how much is used, and a window quota-axi reports no elapsed share for (its `pace.elapsedPercent`; Copilot's monthly ones, when it does not know their cycle) has no tick. Turn the tick off under usage in the options menu.
A window being spent faster than its clock runs (quota-axi's pace `ahead`) will run out before it resets: its percentage turns yellow and gets a `▲`, and where there is room the reset time is replaced by when quota-axi projects it runs out (`86%▲  out Fri 12:18`). Percentages are reported whole, so while less than 20% of a window is used the projection is too coarse for minutes and is shown to the hour (`4%▲  out ~Fri 12:00`). A window early in its time, whose projection quota-axi calls `early`, is not flagged. Windows on or under pace look as usual.
A Claude worker that has started subagents (agents it runs inside its own session, such as Claude's Agent tool) leads its second line with `↳2/3`: how many of its subagents, at every depth, are running, of all it has started.
Each running subagent gets an indented row under its worker, with what it does, its type, model, how long ago it started, and the tokens of its last call (`237k`); one a subagent started is indented further.
A subagent runs while it has not finished and its transcript was written in the last 2 minutes (the `subagent running` threshold).
Press Enter on a row to open its detail: every pipeline step with its duration, each PR check, the last status line, the worktree, and every subagent, finished ones dimmed.
Workers on another harness show no count, and their detail says subagent details are not available for that harness yet.
The RUNNERS panel is hidden by default, since most fleets have no self-hosted runners; press `2` to show it (it then takes the first tile before the host boxes). Press Tab to move to the runner panel, pick a runner with the arrows, and press Enter for its detail (see [Runners](#runners)).
At 140 columns or more the host boxes and the usage panel move to a right-hand column, the host boxes two to a row once there is more than one machine, and the held captain calls get their own box.
The small number before each panel's title is its key: press `1` to `5` to hide or show that panel, and the others take its room.

Press `s` for the Fleet screen, and `s` again to go back to the Workers screen; the title says which one is on.
The Fleet screen takes the workers' place (and the held calls' box, whose items it lists) and keeps the other panels:

```text
╭ ¹crowsnest · Fleet firstmate @ deckhand ────────────── 14:27:06 ↻ read 40s ago · changed 47s ago ╮
│   PROJECT                                     LIVE  QUEUED    HELD    DONE                       │
│ ▸ all projects                                   5       2       9       2                       │
│   bookshop                                       2       1       -       1                       │
│   crowsnest                                      1       -       -       -                       │
│   notes-plugin                                   1       -       1       -                       │
│   pantry                                         1       1       3       1                       │
│   webshop                                        -       -       3       -                       │
├──────────────────────────────────────────────────────────────────────────────────────────────────┤
│  WAITING ON YOU 9                                                                                │
│   ✉ notes-pr-review             notes-plugin     scout report waiting to be read                 │
│   ⚑ webshop-shop-price-ids-2    webshop          Held for the captain: webshop shop pr…  held 8d │
│   ⚑ webshop-release-dev-to-main webshop          Held for the captain: webshop release…  held 5d │
│   ⚑ webshop-vps-shared-deploy   webshop          Held for the captain: webshop vps sha…  held 4d │
│   ⚑ bookshop-vps-shared-deploy  -                Held for the captain: bookshop vps sh…  held 4d │
│   ⚑ pantry-storage-r2           pantry           Held for the captain: pantry storage …  held 4d │
│   ⚑ brand-direction-later       -                Held for the captain: brand direction…  held 3d │
│   ⚑ notes-macros-later          notes-plugin     Held for the captain: notes macros la…  held 1d │
│   ⚑ pantry-sitemap-cache        pantry           Held for the captain: pantry sitemap …  held 1d │
│  QUEUED 3                                                                                        │
│   ○ pantry-release-0-4-0        pantry           Next: pantry release 0 4 0                      │
│   ‖ pantry-search               pantry           Search across p…  held: after the 0.4.0 releas… │
│   ○ bookshop-cart               bookshop         Cart and checkout                       blocked │
│  RECENTLY DONE 2                                                                                 │
│   more below                                                                                     │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ ²RUNNERS ✓ moving ───────── q1 ╮╭ ³HOST deckhand ───────────────╮╭ ⁴USAGE ───────────────────────╮
│ ◐ pantry   ✓ moving 8m/40m  ↺2 ││ load ·······▄ 3.42  16 cpu    ││ copilot premium … ━━━━━━ 100% │
│   └ Lint wait 6m → 14:58       ││ mem  ━━━━━━──  72% 9.0G avail ││ claude session    ━━───│  41% │
│ ○ bookshop idle                ││ swap ━━──────  25% 6.0G free  ││ claude week       ━━──│─  35% │
│                                ││ disk / 61%  /home 78%         ││ claude Fable week ━───│─  11% │
│                                ││ psi  mem 0.4%  cpu 6.1%       ││ +2 more windows               │
╰────────────────────────────────╯╰───────────────────────────────╯╰───────────────────────────────╯
 ↑↓  project  tab  backlog  s  workers  o  options  ?  help  q  quit          nm 9s gh 25s quota 2m
```

The table on top counts, for each project, its live workers, its queued items, its held ones and the done ones firstmate keeps; the first row is every project.
Below it is the backlog: what waits on you (scout reports waiting to be read first, then the items held for your call), what is queued (held ones say why), and what was recently done.
Items in flight are the workers on the Workers screen, so they are counted, not listed.
Tab moves the keys between the table and the backlog; moving in the table picks the project the backlog shows.
Enter on a backlog item opens its notes, PR, report, links, blockers and hold under it; Esc closes it.
Press `o` for the options menu, where you can also hide single usage providers or windows, turn the usage target tick off, and change the thresholds and refresh intervals (see [Settings](#settings)).

## Install

### From a release

Each [release](https://github.com/friesentius/crowsnest/releases) has a `.tar.gz` for Linux x86_64 (`x86_64-unknown-linux-gnu`) and for macOS on Apple silicon (`aarch64-apple-darwin`) and Intel (`x86_64-apple-darwin`), plus a `SHA256SUMS` file.
Download the one for your platform, check it against the checksum, and put `crowsnest` on your `PATH`:

```sh
VERSION=0.1.0
TARGET=x86_64-unknown-linux-gnu   # or aarch64-apple-darwin, x86_64-apple-darwin
BASE=https://github.com/friesentius/crowsnest/releases/download/$VERSION
curl -fLO "$BASE/crowsnest-$VERSION-$TARGET.tar.gz"
curl -fLO "$BASE/SHA256SUMS"
grep " crowsnest-$VERSION-$TARGET.tar.gz\$" SHA256SUMS | shasum -a 256 --check
tar -xzf "crowsnest-$VERSION-$TARGET.tar.gz"
mkdir -p ~/.local/bin
install "crowsnest-$VERSION-$TARGET/crowsnest" ~/.local/bin/
```

The archives also carry a build provenance attestation: `gh attestation verify crowsnest-$VERSION-$TARGET.tar.gz --repo friesentius/crowsnest`.

### From source

Crowsnest needs Rust 1.95 or newer.

```sh
cargo install --locked --git https://github.com/friesentius/crowsnest
```

## Run

```sh
crowsnest --fm-home ~/firstmate     # or: FM_HOME=~/firstmate crowsnest
```

The firstmate home is the directory that holds `bin/fm-fleet-snapshot.sh`.
There is no default path: crowsnest uses `--fm-home` or `FM_HOME`, and refuses to start if neither points at a firstmate home.

`crowsnest --help` owns the full list of options.
The ones you are most likely to want:

| Option | Default | What it does |
| --- | --- | --- |
| `--stale-minutes MIN` | 30 | How long a working task may go without a status line or pipeline activity before it is shown as stale. |
| `--parked-minutes MIN` | 10 | How long a no-mistakes gate may wait on its worker before the row is flagged stale and counted in the header. |
| `--wait-grace-minutes MIN` | 5 | How long after a worker's declared `until` time its row is flagged because nothing followed. |
| `--subagent-running-minutes MIN` | 2 | How recently an unfinished subagent's transcript must have been written for it to count as running. |
| `--fleet-interval SECS` | 60 | Seconds between fleet snapshots. |
| `--pipeline-interval SECS` | 15 | Seconds between no-mistakes status reads for each live task. |
| `--github-interval SECS` | 60 | Seconds between GitHub reads while a PR, busy runner or queued job is on screen (at least 30; 5 minutes otherwise). |
| `--runner-root DIR` | your home | Folders to search for runner directories (repeatable); replaces the config file's `[runners] roots`. Runners whose listener is running are found wherever they are (see [Finding runners](#finding-runners)). |
| `--runner-silent-minutes MIN` | 10 | How long a busy runner's step output may stay still (with its job's processes idle) before it is shown as STALLED. |
| `--runner-idle-cpu-seconds SECS` | 2 | CPU-seconds a silent job's processes may use over that window and still count as idle. |
| `--runner-overdue-factor FACTOR` | 2.0 | A job running longer than this many times its typical duration is shown as SLOW. |
| `--runner-pickup-minutes MIN` | 5 | How long a job may stay queued while its runner is idle before the runner is shown as NOT PICKING UP. |
| `--runner-unit DIR=UNIT` | the running listener's unit, else the one `svc.sh install` recorded | The systemd unit that runs a runner directory, for the lane's restart count and the detail's service line (repeatable); wins over the config file's `[runners] units`. |
| `--disk PATH` | `/` and your home | Filesystems shown in the host panel (repeatable). |
| `--remote-interval SECS` | 60 | Seconds between reads of each remote second mate's workers and its machine's health (at least 15). See [Remote second mates](#remote-second-mates). |
| `--no-github`, `--no-quota`, `--no-remote` | | Skip the GitHub, quota-axi or remote second mate reads. |
| `--ascii` | | ASCII borders and glyphs, for fonts without box drawing. |
| `--once` | | Collect everything once, print it as JSON, and exit. |

The stale, parked, wait, subagent and runner thresholds, the intervals, `--ascii`, and the runner folders and units are also [settings](#settings).
A flag wins over the config file for the run it is given on, and the options menu shows that setting as locked.

`NO_COLOR` is honoured.
Colours are the terminal's 16 ANSI colours, so they follow your dark or light theme, and every colour is paired with a glyph and a word.

## Keys

| Key | Action |
| --- | --- |
| `↑` `↓` or `j` `k` | Select a worker (`g` and `G`: first and last); on the Fleet screen, a project or a backlog item |
| `Enter`, `l` or `→` | Open or close its detail |
| `Esc`, `h` or `←` | Close the detail |
| `Tab` | Move the keys to the runner panel and back; there `↑` `↓` pick a runner, `Enter` opens its detail, `Esc` goes back. On the Fleet screen, move them between the projects and the backlog |
| `s` | Switch between the Workers and Fleet screens |
| `f` | Filter the workers: all, active, needs you |
| `r` | Refresh everything now |
| `p` | Pause or resume automatic refresh |
| `o` or `F2` | Options menu |
| `1` to `5` | Hide or show the roster, runners, host, usage or held calls panel |
| `?` | Help |
| `q` or `Ctrl-C` | Quit |

There are deliberately no action keys.
To act on the fleet, talk to firstmate.

## Settings

Press `o` (or `F2`) for the options menu.
Like btop's, it lists categories on the left (panels, usage, thresholds, refresh, runners, display), the selected category's settings on the right, and what the selected setting does underneath.

| Key in the menu | Action |
| --- | --- |
| `↑` `↓` or `j` `k` | Select a setting (`g` and `G`: first and last) |
| `←` `→` or `h` `l` | Change it (`Enter` and `Space` work like `→`); on a saved runner entry this removes it, on an `add` row it opens a line to type in |
| while typing | `Enter` adds what you typed, `Esc` gives up, `Backspace` deletes; every other key, including `1` to `5` and `o`, is text |
| `Tab`, `Shift-Tab` | Next or previous category |
| `1` to `5` | Hide or show a panel, as on the dashboard |
| `Esc`, `o`, `F2` or `q` | Close the menu (`Ctrl-C` still quits) |

Every change applies at once and is saved to `$XDG_CONFIG_HOME/crowsnest/config.toml`, or `~/.config/crowsnest/config.toml` when `XDG_CONFIG_HOME` is not set (a relative `XDG_CONFIG_HOME` is ignored).
That is the only place settings are read from; crowsnest refuses to start if it is inside the firstmate home.
If `config.toml` is a symlink, as dotfile managers make it, the change is written to the file it points to, which keeps its permissions.
The file is created the first time you change something, including when you hide a panel with `1` to `5`, so panel visibility is remembered.
You can also write it by hand; every key is optional:

```toml
[panels]
hidden = ["runners"]                     # roster, runners, host, usage, held

[usage]
hidden = ["copilot/premium_interactions"] # a provider, or provider/window-id
target = true                             # the even-pace tick on each bar

[thresholds]
stale_minutes = 30
parked_minutes = 10
wait_grace_minutes = 5
subagent_running_minutes = 2
runner_silent_minutes = 10
runner_overdue_factor = 2.0
runner_pickup_minutes = 5
runner_idle_cpu_seconds = 2.0

[refresh]
fleet_seconds = 60
pipeline_seconds = 15
github_seconds = 60
remote_seconds = 60

[display]
ascii = false

[runners]
processes = true                          # find runners from running Runner.Listener processes
roots = ["~/ci", "/srv/runners"]          # folders searched for runner folders (default: your home)
names = ["actions-runner*", "gh-*"]       # folder name patterns, * and ? (default: actions-runner*)
units = { "~/ci/actions-runner-app" = "actions-runner-app.service" }  # runner folder = systemd unit
```

| Key | Default | What it does |
| --- | --- | --- |
| `panels.hidden` | `["runners"]` | Panels to hide: `roster`, `runners`, `host`, `usage`, `held`. The others take their room; with the roster hidden, the panels fill the screen. The roster is the place of the Workers or Fleet screen, so hiding it hides both. The list names every hidden panel, so `hidden = []` shows the runner panel too. |
| `usage.hidden` | `[]` | Usage entries to hide: a whole provider (`copilot`), or one window as `provider/window-id` (`copilot/premium_interactions`), using quota-axi's provider names and window ids. The USAGE title counts what is hidden. |
| `usage.target` | `true` | Draw the target tick on each usage bar: where its use would be at an even pace, which is how much of the window's time quota-axi reports has passed. |
| `thresholds.stale_minutes` | 30 | As `--stale-minutes`, 1 to 1440. |
| `thresholds.parked_minutes` | 10 | As `--parked-minutes`, 1 to 1440. |
| `thresholds.wait_grace_minutes` | 5 | As `--wait-grace-minutes`, 0 to 1440. |
| `thresholds.subagent_running_minutes` | 2 | As `--subagent-running-minutes`, 1 to 1440. |
| `thresholds.runner_silent_minutes` | 10 | As `--runner-silent-minutes`, 1 to 1440. |
| `thresholds.runner_overdue_factor` | 2.0 | As `--runner-overdue-factor`, 1.0 to 100.0. |
| `thresholds.runner_pickup_minutes` | 5 | As `--runner-pickup-minutes`, 1 to 1440. |
| `thresholds.runner_idle_cpu_seconds` | 2.0 | As `--runner-idle-cpu-seconds`, 0 to 3600. |
| `refresh.fleet_seconds` | 60 | As `--fleet-interval`, 10 to 3600. |
| `refresh.pipeline_seconds` | 15 | As `--pipeline-interval`, 5 to 3600. |
| `refresh.github_seconds` | 60 | As `--github-interval`, 30 to 3600. |
| `refresh.remote_seconds` | 60 | As `--remote-interval`, 15 to 3600. |
| `display.ascii` | `false` | As `--ascii`. |
| `runners.processes` | `true` | Find runners from the `Runner.Listener` processes that are running, and read each one's systemd unit from its cgroup. See [Finding runners](#finding-runners). |
| `runners.roots` | `[]` | Folders whose subfolders are searched for runner folders. Empty: your home directory. `--runner-root` replaces it for a run. A path starts with `/` or `~/`; one inside the firstmate home is refused and reported. |
| `runners.names` | `[]` | Patterns (`*` and `?`) a subfolder's name must match to be taken for a runner folder. Empty: `actions-runner*`. |
| `runners.units` | `{}` | Runner folder to systemd unit. A folder named here is a runner even when it is under no `roots` folder and has stopped. `--runner-unit` wins for its folder. Written inline (`units = { "dir" = "unit" }`) or as a `[runners.units]` table. |

Hiding a usage window is mostly for windows your plan does not have.
quota-axi reports how much of each window is left, and a window with an allowance of 0 (for example premium interactions on a free plan) is 0 of 0 left, which crowsnest can only show as 100% used.

An unknown key or a value of the wrong type or range is ignored, and the rest of the file still applies.
The footer says what was ignored (`! config: unknown key display.theme`), help (`?`) lists every ignored entry, and `--once` prints them to stderr.
A file that is not valid TOML is ignored as a whole and never overwritten; fix it by hand.
Saving rewrites only the entries whose setting you changed, so your comments, any other keys and any ignored entries stay exactly as written (and are still reported) until you change that setting in the menu; a list crowsnest changes is rewritten, along with anything ignored or commented inside it.

## States

| State | Meaning |
| --- | --- |
| `? CAPTAIN` | The worker has an open decision for you. |
| `✗ BLOCKED` | The worker reported it is blocked. |
| `✗ FAILED` | The worker or its pipeline failed. |
| `! STALE` | Needs a nudge. Either it is working or paused with no busy pane, no moving pipeline, and no status line within the stale threshold; or its no-mistakes run has waited at a gate on the worker longer than `--parked-minutes`; or its declared wait ended more than `--wait-grace-minutes` ago. The second line says which. |
| `◆ GATE` | Its no-mistakes run is parked at a gate, for less than `--parked-minutes`. The STEP column shows how long (`parked 4m`). |
| `◐ WORKING` | Working. |
| `‖ PAUSED` | Paused, for example on a declared wait (`until <time>` in its status line). |
| `✓ DONE` | Reported done, and its pipeline (if any) is finished. A task reported done whose no-mistakes run is still moving shows `WORKING` and its running step until the run ends. |
| `~ UNKNOWN` | Firstmate cannot tell, for example because the worker's pane is gone. |
| `○ IDLE` | Nothing in flight, for example a secondmate with no active child work. |

Rows sort in that order, so whatever needs you is always first (within each machine's section, when there are several).
The terminal title shows how many workers are asking for you, for example `crowsnest (1)`.

A parked gate is the quiet kind of stall: no-mistakes reports the run as `running` while it waits for its agent, and nothing else moves.
Crowsnest reads the gate's `awaiting_agent: parked <duration>` and keeps that time counting between reads, so a gate that waits past the threshold turns into a `! STALE` row (`parked at review gate for 1h17m, waiting on the worker`) and is counted in the header as `! 2 stale (1 parked, 1 wait over)`.
A busy pane does not hide a stalled gate: the gate is waiting for an answer either way.
A no-mistakes that does not report how long a gate has waited (no `awaiting_agent` line) still shows `GATE` with the gate's name, but cannot be escalated by time.
A worker whose declared wait has passed is flagged the same way, except while its pipeline is still moving, which counts as the work.

## Runners

The RUNNERS panel is hidden until you show it (`2`, or `panels.hidden` without `runners`). It has one lane per self-hosted runner, and its title answers "is a runner stuck?" at a glance: `✗ 1 stalled` (or `✗ 1 down`, `✗ 1 not picking up`, and `✗ 2 stuck` when different runners are in different trouble), `▲ 1 slow`, `✓ all moving`, or nothing while every runner is idle.

```text
╭ RUNNERS ✗ 1 stalled ────────────────── queue 1 ╮
│ ◐ pantry    ✓ moving · online            q1 6m │
│   ◐ Unit + e2e tests #122   8m ━━──────── ~40m │
│     step 4/9 setup-node 8m · out 1s ago        │
│   ○ Lint & typecheck #124      wait 6m → 14:58 │
│ ○ bookshop  idle · online ?                    │
│ ✗ millwork  DOWN · offline                     │
│ ▲ larder    SLOW                               │
│   ◐ Build docs site #41    52m ━━━━━━━━━▲ ~21m │
│     out 1s ago                                 │
│     Tab focus · ↑↓ runner · Enter detail       │
╰────────────────────────────────────────────────╯
```

A busy runner's lane shows the running job with its PR (or branch), how long it has run against its typical duration, the current step, and when its output last moved.
Below it are the jobs queued for that runner, oldest first, with how long each has waited and, for the next one, an estimated start (`→ 14:58`) from the typical durations of what is ahead.
Below 140 columns the lane folds into one line under the runner.
GitHub picks which queued job goes next, so only the next start and the time the queue drains are estimates worth trusting; the detail says so.
Each repository's queue is read on its own. One that cannot be read (a deleted or private repository, an organization that needs SSO) is shown as a partial error (`gh !`), keeps the jobs of its last good read, and never blanks the queue of the other runners; its runners' detail says `Idle, queue not read.` and `QUEUE  not read: gh: HTTP 404: Not Found` instead of `QUEUE  empty`, and no job of that repository is called NOT PICKING UP until it is read again.

A typical duration is the median of the job's (or step's) latest successful runs, at most 10; with fewer than 3 samples crowsnest shows the elapsed time only and never calls the job slow.

| Verdict | Rule |
| --- | --- |
| `◐ moving` | Busy, and none of the below. |
| `○ idle` | Nothing running. |
| `▲ SLOW` | Running longer than `--runner-overdue-factor` times its typical duration, and not stalled. |
| `✗ STALLED` | Busy, its step output (`_diag/pages`, or the worker log when there is none) has not moved for `--runner-silent-minutes`, and the job's processes used less than `--runner-idle-cpu-seconds` of CPU over that time. Or GitHub says a job is in progress on it and no `Runner.Worker` runs. |
| `✗ NOT PICKING UP` | A job has been queued for it past `--runner-pickup-minutes` while it sat idle, counted from when it went idle. |
| `✗ DOWN` | No `Runner.Listener` runs from its directory, or GitHub reports it offline. |

Silence alone is not enough to call a job stalled: a test suite or a long build can print nothing for many minutes while it works, so a silent job whose processes are busy is shown as `quiet 14m, cpu busy` and is not counted.
Two limits follow from reading CPU:

- A job stuck in a busy loop keeps using CPU, so it is never STALLED; it shows as SLOW once it passes the overdue factor.
- A job whose steps run in a container (`docker` or `podman` under the worker) does its work outside the worker's process tree, where crowsnest cannot see its CPU; for those, silence alone decides, as it does when the process table cannot be read.

Stalled runners are not counted in the roster's `! stale` yet.

Enter on a runner opens its detail: the verdict in a sentence, the run and job with every step (the running one against its typical time), the queue with the estimated start and drain, recent jobs on that runner with their duration and result plus its busy share and queue waits, and its health: the listener and its uptime, whether GitHub lists it online, its version and labels, its systemd service with restarts, and what the listener last wrote to its console (`Listening for Jobs`, `Running job: ...`).
Crowsnest follows the runner's newest worker and runner logs in `_diag`: a log is first read from its end, searching back up to 2 MiB for the line that tells the state, and after that only the bytes it grew by are read (never the whole file, and nothing when it did not change), so a line that scrolled past 64 KiB is not forgotten. From the worker log the detail names the step the worker started and whether the process it started is still running (`worker log: step "Run actions/setup-node@v4" since 14:18, process running`); the lane shows that step when GitHub has not been read. From the runner log, a console error such as `Runner connect error: Error: Conflict. Retrying until reconnected.` is shown in yellow in the health section and on the runner's lane as `console error since 13:26: Error: Conflict.` (the listener's own framing is dropped, and a long reason wraps). The listener prints its console error once per outage and says nothing when it reconnects, so the error is judged by the clock: it is shown while the newest failing line after it (an `ERR` line, `Attempt N of ... failed`, `Back off ...`, `Sleeping for N seconds before retrying`) is under 5 minutes old, and ends at the next ordinary console line or once no failing line has been written for 5 minutes. When the log is first read mid-outage, with no console line in view at all, failing lines read `listener retrying since 13:26` once they span 2 minutes; after an ordinary console line, failing lines without a console error are not shown. A request that times out, or an attempt or two that the next one fixes, is routine (the listener writes about seven lines for one timed-out request) and is not shown. With no trouble, the detail shows the listener's last console line with the time it was written and, apart from it, how old the log file is: `Listening for Jobs since 22:36 · log 37m ago`. A lasting state (`Listening for Jobs`, `Running job: ...`) reads `since`, and an event such as `Job Unit completed with result: Succeeded at 14:30` reads `at`.
GitHub's runner list needs repository admin read; without it the detail says `online ?` and the rest still works.
The service line and the lane's restart count (`2 restarts`, or `↺2` in a narrow panel) need the runner's systemd unit; [Finding runners](#finding-runners) says where it comes from.

### Finding runners

Crowsnest finds runners and their units without being told, and the `[runners]` section of `config.toml` (also in the options menu, under `runners`) adds to that or narrows it. It only reads.

A runner folder is a directory that holds the `.runner` file `config.sh` writes. They are collected from these places, in this order, each folder once:

1. Folders under `runners.roots` (default: your home directory, or the `--runner-root` folders) whose name matches `runners.names` (default `actions-runner*`).
2. Folders named in `runners.units`.
3. The folders of running `Runner.Listener` processes, found from the process table when `runners.processes` is on (the default): the nearest folder above the listener's executable that holds `.runner`, so a runner installed anywhere is found without configuration.
4. Folders whose listener ran earlier in this crowsnest run. A runner that stops stays on screen as `DOWN` and keeps its unit instead of vanishing.

A runner's systemd unit is the first of these that has one:

1. `--runner-unit DIR=UNIT`, then `runners.units`.
2. The unit in the cgroup of its running listener (`/proc/<pid>/cgroup`, Linux only). Hand-written units, `svc.sh` units and user units all show up this way, with no setup. A listener started from a terminal is under no runner unit and has none.
3. The `.service` file `svc.sh install` writes in the runner folder.
4. The unit its listener was last seen in during this run.

A unit is read with `systemctl [--user] show`, in your user's systemd first and then the system's.
The limits: a runner whose listener is not running is found only by steps 1 and 2 (a folder under `roots`, or a `units` entry); a runner registered to an organization shows no GitHub queue, because the queue is read per repository; and on a system without `/proc` (macOS), folders still come from the process table but no unit is read from a cgroup, so give those a `units` entry.

When nothing is found, the RUNNERS panel says so and names what it looked at, for example `listeners: none running` and `~ for actions-runner*`, and points at the options menu.

## Remote second mates

A second mate can live on another machine: its registry entry in the home's `data/secondmates.md` names an SSH alias, a firstmate code root and a home there (`host: ...; root: ...; home: ...`).
The watched home's own roster has one row for it; crowsnest also reads what it is running and how its machine is doing.

```text
├─ ▣ fm-office · 3 workers ────────────────────────────────────────────────────────────────────────────────────────────┤
│   ~ UNKNOWN  office                                         2nd mate                            -                  - │
│              2 workers: 1 working, 1 waiting                                                                         │
│   WORKING 1                                                                                                          │
│   ◐ WORKING  glpi-audit                                     glpi                scout           -                 4m │
│              reading the audit log schema                                                                            │
│   WAITING 1                                                                                                          │
│   ◆ GATE     app-reschedule-fix                             app                 nm parked       #122 ◐ 3/4       20m │
│              validating the reschedule fix                                                                           │
├─ ▣ build-lab-01 · 3 workers ─────────────────────────────────────────────────────────────────────────────────────────┤
│   ~ UNKNOWN  lab                                            2nd mate                            -                  - │
│              2 workers: 1 needs you, 1 working                                                                       │
│   NEEDS YOU 1                                                                                                        │
│   ✗ BLOCKED  lab-flaky-retry                                lab                                 -                15m │
│              needs a token                                                                                           │
│   WORKING 1                                                                                                          │
│   ◐ WORKING  lab-nightly-soak                               lab                                 -                 1m │
│              soak run 3 of 5                                                                                         │
├─ ▣ fm-garage · 1 worker ─────────────────────────────────────────────────────────────────────────────────────────────┤
│   ~ UNKNOWN  garage                                         2nd mate                            -                  - │
│              no workers                                                                                              │
│                                                                                                                      │
│   HELD CALLS 8  answer these in chat with firstmate                                                                  │
│    ⚑ webshop-shop-price-ids-2                                                                                held 8d │
│    ⚑ webshop-release-dev-to-main                                                                             held 5d │
│    ⚑ webshop-vps-shared-deploy                                                                               held 4d │
│    ⚑ bookshop-vps-shared-deploy                                                                              held 4d │
│    +4 more                                                                                                           │
├──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┤
│ next pantry-release-0-4-0 - Next: pantry release 0 4 0                                                               │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ ³HOST deckhand ──────────────────────────────╮╭ HOST fm-office ─────────────────────── ↻ 20s ╮╭ ⁴USAGE ──────────────╮
│ load ·▂▂▂▃▄▄▃▂▂▃▄▄▄ 3.42 2.95 2.71  16 cpu   ││ load ·▄▃▃▂▂▂▃▃▃▃▂▂▃ 1.25 0.98 0.71  8 cpu    ││ copilot… ━━━━━━ 100% │
│ mem  ━━━━━━━━━━────  72% 9.0G avail  ▆▅▅▆▆▆▆ ││ mem  ━━━━━╸────────  38% 19.5G avail  ▄▄▄▄▄▄ ││ claude … ━━───│  41% │
│ swap ━━━╸──────────  25% 6.0G free           ││ swap ╸─────────────   5% 7.6G free           ││ claude … ━━──│─  35% │
│ disk / 61%  /home 78%                        ││ disk / 40%  /srv 75%                         ││ claude … ━───│─  11% │
│ psi  mem 0.4%  cpu 6.1%                      ││ psi  mem 0.1%  cpu 3.5%                      ││ copilot… ━─────   9% │
╰──────────────────────────────────────────────╯╰──────────────────────────────────────────────╯│ copilot… ──────   0% │
╭ HOST build-lab-01 ──────────────────── ↻ 35s ╮╭ HOST fm-garage ─────────────────────── ↻ 35s ╮│                      │
│ load ·▅▄▄▃▂▃▄▄▄▃▃▂▄ 2.85 2.56 2.28  12 cpu   ││ load ·▂▁▁▁▁▁▁▁▁▁▁▁▁ 0.12 0.11 0.10  4 cpu    ││                      │
│ mem  ━━━━━━━━━━━━╸─  91% 6.0G avail  ▇▇▇▇▇▇▇ ││ mem  ━━━━━━━━━━━━━━  98% 1.0G avail  ███████ ││                      │
│ disk / 88%                                   ││ disk / 22%                                   ││                      │
╰──────────────────────────────────────────────╯╰──────────────────────────────────────────────╯╰──────────────────────╯
```

- **Its workers** are read from its own home with `bin/fm-on.sh <id> fm-fleet-snapshot.sh --json`, the watched home's documented route to a remote second mate, and shown after its row in its machine's section of the roster, by title or task id, grouped like any other rows, with the same state, PR and age columns as local rows. What its summary listed as active children is replaced by them.
  A remote worker's pipeline runs on its own machine, so crowsnest does not read its steps: the PIPELINE column has no strip of steps and shows what that home's firstmate reads of it (`nm working`, `nm parked`, `nm done`). Its PR's checks are read here like any other's. Its subagents' transcripts are on that machine too, so none are shown under it.
  A remote worker that home reads as working from its run step is not marked stale however old its last status line is, as a local worker with a live run is not. A remote parked gate stays a GATE row: how long it has been parked is not read here, so it never turns STALE for waiting too long.
- **Its machine** gets a section of the roster, under a rule with the SSH alias and how many workers it runs (`! last read failed` when its last read did), holding the second mate's own row and its workers, and its own host box, labelled with the SSH alias, from one `ssh -o BatchMode=yes <alias>` read of `/proc/loadavg`, `/proc/meminfo`, `/proc/pressure/{memory,cpu}`, `nproc` and `df -P -k` of `/` and the second mate's home and code root (a path with a space, quote or other shell character is left out of `df`, not the box). Second mates on one machine share its section and its box. The box's title says how old its reading is; a name too long to fit beside it drops the `HOST` word before it is cut.
- **Usage** is shared between the machines, so the USAGE panel stays this machine's and is never read remotely.

Everything comes from the registry: crowsnest names no host, address, path or project. It takes the registry as the fleet snapshot reports it (`secondmate_current.registry`), so a second mate added or removed shows up on the next fleet read; an entry whose id, alias or paths are not ones `fm-on.sh` would accept is left out.

Each remote is read on its own thread with a timeout (`ssh` gives up connecting after 5 seconds; the fleet read after 45), so a machine that does not answer never slows the local panels or the other remotes.
A remote that cannot be reached keeps its last good rows and reading. The footer then says `remote !`, and the reason is at the top of its host box (`! host: exit 255: ssh: connect to host ... timed out`, `! office: fleet: ...`), with the age of the last good reading in its title.
`--remote-interval` (or `refresh.remote_seconds`) sets how often they are read, 60 s by default; `r` reads them at once, and `--no-remote` turns remote reading off.

`ssh` runs with your own `~/.ssh/config` and keys, in batch mode (it never prompts), with agent, X11 and port forwarding off and no environment sent.

## Is it updating?

A quiet fleet should look up to date, not frozen:

- The top right of the roster reads `↻ read 4s ago · changed 41m ago` (`↻ 4s · Δ41m` when the title has less room): when the fleet snapshot was last read, and when anything in it last changed.
  A fleet read older than three fleet intervals (at least 3 minutes) turns yellow with a `▲`, unless refresh is paused; the footer shows the other sources' ages.
- A row whose state, pipeline, PR checks or status line changes while you watch ends its second line with `changed 0s ago`, drawn as a block of reverse video, for 10 seconds, then settles; the header's `changed` is when any row last did.
  For a row crowsnest has only just met, that is its last status line, the start of its pipeline's active step, or the moment its gate parked, whichever is latest.
- The AGE column and every step time keep counting between reads instead of freezing at the last one.
- Each host box's load sparkline gains a cell with every reading of that machine (every few seconds here, every remote interval for a remote one); cells not read yet since crowsnest started are dots.

## Where the data comes from

Crowsnest reads documented, stable interfaces only, and never firstmate's internal files.
The one exception is outside firstmate: subagents are read from Claude Code's own session files, until firstmate's snapshot carries them (see `docs/upstream.md`).

| Panel | Source | Default cadence |
| --- | --- | --- |
| Workers, Fleet screen, held calls | `bin/fm-fleet-snapshot.sh --json`, schema `fm-fleet-snapshot.v1` (its tasks, backlog records and scout reports) | 60 s (`--fleet-interval`), or at once on `r`; crowsnest never reads firstmate's state files, so nothing else speeds it up |
| Pipeline strip and steps | `no-mistakes axi status`, inside each no-mistakes task's worktree | 15 s |
| PR checks | one `gh api graphql` read query for every PR on screen | 60 s (`--github-interval`) while anything is active, otherwise 5 min |
| Runners | `.runner` files in runner folders; a local process scan for `Runner.Listener`, `Runner.Worker` and the CPU time of the processes under the worker (not the worker itself); the modification times of the newest `_diag` logs and step output pages, and the newest worker and runner logs, followed from where they were last read (first read from the end, searching back up to 2 MiB) when they changed | 5 s (folders re-listed every 60 s, and when a listener starts or stops) |
| Runner units | `/proc/<pid>/cgroup` of each running `Runner.Listener` (Linux), and the `.service` file `svc.sh install` writes | when folders are listed |
| Runner services | `systemctl [--user] show --property=LoadState,ActiveState,SubState,NRestarts` for a runner with a known unit | 30 s |
| Runner queue | `gh api --method GET repos/<owner>/<repo>/actions/runs?status=queued\|in_progress&per_page=100` of every repository together (8 reads at a time) and each run's `.../jobs?per_page=100`; GitHub lists newest first, so when a state has more than 100 runs its last page, the oldest runs that have waited longest, is read too (GitHub lists at most 1000 runs of one status, so past that it is page 10), and the runs between are counted as `+N runs unread`; jobs past the first 100 of a run are counted as `+N jobs unread` | with PR checks, which a queued job keeps on their active cadence |
| Runner history | `gh api --method GET repos/<owner>/<repo>/actions/runs?status=completed&per_page=10`, and the jobs of each run not read before (a finished run never changes, so it is read once, and kept in `$XDG_CACHE_HOME/crowsnest/history` so that a restart does not read them again) | 10 min, or when a watched run finishes |
| Runner registration | `gh api --method GET repos/<owner>/<repo>/actions/runners` (needs admin read) | 5 min |
| Subagents | for each Claude worker, the newest session in `$CLAUDE_CONFIG_DIR/projects/<worktree slug>/` (else `~/.claude/projects/...`): each `subagents/agent-*.meta.json`, each transcript's size and time, its first line once, and its last 64 KiB (up to 1 MiB) when it grew; prompts and output are never read into crowsnest | 10 s, and at once when the workers change |
| Host | load, memory, swap, disks, and Linux pressure stall information | 2 s |
| Usage | `quota-axi --no-credential-refresh --json --full` | 5 min |
| Remote second mates' workers | `bin/fm-on.sh <id> fm-fleet-snapshot.sh --json`, for each remote entry in the snapshot's registry | 60 s (`--remote-interval`), or at once on `r` |
| Remote machines' health | `ssh -o BatchMode=yes <alias>` reading `/proc/loadavg`, `/proc/meminfo`, `/proc/pressure/{memory,cpu}`, `nproc` and `df -P -k` | with the remote workers |

Each source runs on its own thread, with a timeout, and never overlaps itself.

GitHub is read through your `gh` login, whose 5000 requests an hour (REST and GraphQL separately) are shared with everything else using it.
Every `gh api` read asks for the response headers, so crowsnest knows how much of each budget is left. A list asked for again carries the ETag of its last answer; when nothing changed GitHub answers 304, which does not count against the budget, and the last answer is reused.
When fewer requests are left than would last until the budget resets at the current pace (keeping half for other programs), GitHub reads slow down; under a tenth of the REST budget the footer says `gh 7% left 4m`, with the age of the GitHub data beside it, and while the wait between reads is longer than the cadence the settings give (the budget stretched it, up to the time to the reset) the RUNNERS panel says `GitHub reads slowed: next 14:48, data 12m old`.
When GitHub refuses for rate limit, crowsnest stops asking until the reset time GitHub gives: the last data stays, the footer says `gh limit → 14:48`, and the RUNNERS panel says when reads resume and how old its queue is. A rate-limit refusal is not counted as a failure.
A source that fails keeps its last good data and is marked with `!` in the footer (`host !`, `runners !`, `subagents !`, `nm !`, `gh !`, `quota !`, `remote !`); the fleet snapshot's error is spelled out under the summary line, and the host and runner errors at the top of their panels.
The host fails outright only when load, memory and disks all failed; the runners fail outright when a root cannot be listed and no runner was found. An unreadable root, an unreadable or malformed `.runner` file, or a process table that cannot be scanned is otherwise a partial failure: the runners that were read stay.
When its read fails outright, it is retried less often, doubling up to 5 minutes, until it recovers; a read where only some items failed, such as one unresolvable PR or one worktree, is still marked but keeps its normal cadence.
The fleet snapshot is the expensive one (a few CPU-seconds per run), which is why it runs once a minute; everything else is close to free.
Crowsnest itself, not counting the commands it runs, measured about 1% of one core and 7 MB of memory over two minutes against a six-worker fleet.

`gh`, `no-mistakes`, `quota-axi` and `ssh` are optional.
When one is missing, its source is marked with `!` and the rest keeps working.

## Read-only by construction

- `src/exec.rs` is the only place crowsnest starts a program, and it can only start the read commands listed above, with fixed arguments.
- GraphQL mutations and any REST method other than GET are refused before anything runs; the only header crowsnest sends is `If-None-Match` with an ETag GitHub gave it, checked against the ETag format first.
- quota-axi always gets `--no-credential-refresh`, so a read can never renew a vendor login.
- A remote second mate is read only through the watched home's `bin/fm-on.sh`, which runs only tracked `bin/fm-*.sh` commands on its machine, and only with `fm-fleet-snapshot.sh --json`; its machine only through `ssh` with one fixed command that reads `/proc` and runs `nproc` and `df`. The id, alias and paths are checked as `fm-on.sh` checks them before anything runs. Nothing is steered or written there by crowsnest; the remote fleet snapshot is firstmate's own read command, and like the local one it may refresh firstmate's own caches in that home.
- quota-axi is asked with `--full`, which carries each window's projected run-out time and, as quota-axi documents, ignores `QUOTA_AXI_MAX_AGE`: every read (every 5 minutes) asks the vendor.
- The fleet snapshot's optional summary cache is pointed at crowsnest's own cache directory (`$XDG_CACHE_HOME/crowsnest`), never at the firstmate home.
- Crowsnest takes no firstmate locks, moves no inbox files, and never runs the `steer` or `watch` commands the snapshot lists.
- `tests/readonly.rs` runs the real binary against a scratch firstmate home with logging shims for every command, and a scratch Claude projects folder, and fails if any file under either changes or any command was not a read.
- The only files crowsnest writes are its own `config.toml`, and only when you change a setting, and its cache directory: the finished runs it has read (`history/<owner>+<repo>.json`, which can be deleted at any time) and the fleet snapshot's summary cache; a config path inside the firstmate home is refused, and `--once` never writes it.
- Runner folders and units in `config.toml` that lie inside the firstmate home are refused and reported, and a search by folder name never enters it, so crowsnest never reads there on a config file's say-so.

There is no telemetry, and crowsnest makes no network calls of its own; the only connections it causes are the `gh` reads and, for remote second mates, the `ssh` connections described above.

## Development

```sh
cargo test                  # unit, render snapshot and read-only tests
cargo clippy --all-targets -- -D warnings
cargo insta review          # after an intentional UI change
```

To contribute, see [CONTRIBUTING.md](CONTRIBUTING.md).

The code is split so the data layer can be reused without the UI:

- `sources/` turns each command's output into the types in `model.rs`, and knows nothing about the screen.
- `collector.rs` schedules the sources.
- `app.rs` holds UI state and key handling, with no I/O, including noticing which rows changed.
- `config.rs` reads and writes the settings file, `options.rs` lists what the options menu shows, and `keys.rs` maps keys to actions.
- `ui/` draws a `Snapshot`.

The fixtures in `tests/fixtures` are real outputs with names, paths and accounts replaced.
`docs/upstream.md` explains how crowsnest relates to firstmate upstream, and `GLOSSARY.md` names the things crowsnest shows (worker, subagent, fleet, and the two screens).

### Releasing

Pushing to `main` releases the version in `Cargo.toml` unless a release with exactly that version already exists (tags have no `v` prefix).
Only plain `X.Y.Z` versions are released; a pre-release version such as `0.2.0-rc.1` fails the workflow.

1. Bump `version` in `Cargo.toml` (and `Cargo.lock`) through a pull request to `dev`, since `dev` is protected.
2. Open a `dev` to `main` pull request titled "Release X.Y.Z". Its body becomes the release notes, so write them there.
3. Squash-merge it. The Release workflow runs the CI checks, builds the three archives and their checksums, attests their provenance, tags the commit, publishes the release and checks that every asset is attached.
4. Open a `main` to `dev` pull request and merge it (not squash), so the squash commit is in `dev`'s history; `dev` is protected, so this back-merge also goes through a pull request.

Running the Release workflow by hand is a dry run that builds everything but tags and publishes nothing.
If a run fails after tagging, delete the orphan tag and re-run it.
`scripts/test-release-decision.sh` tests the "already released" check.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
Unless you explicitly state otherwise, any contribution you submit for inclusion in this work, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

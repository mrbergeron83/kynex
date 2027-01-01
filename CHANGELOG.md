# Changelog

Notable changes to Kynex. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed

- The **Claude CLI** pane no longer jumps whole screens per mouse wheel notch in long sessions: Claude's own wheel acceleration, which Kynex's smooth scrolling set off, is turned off there (#617).

## [0.0.56] - 2027-01-01

### Fixed

- The **Claude CLI** pane glides line by line with the mouse wheel instead of jumping about 21 lines per notch. A scroll speed you set yourself (`/scroll-speed`) still applies (#613).

## [0.0.55] - 2026-12-31

### Added

- **Claude CLI** terminal provider next to the native **Claude Code** chat: the real `claude` TUI in a pane, with hook-based status, session history and resume. As in every terminal pane, Ctrl+click (Cmd+click on macOS) a file path to open it, and hover an image path to preview it (#610).

### Security

- Updated `zbus` and `zvariant` (Linux keychain access) past RUSTSEC-2026-0724, 0740, 0741 and 0752 (#608).

## [0.0.54] - 2026-12-14

### Added

- The Agents pane groups native Codex subagents under their parent chat. Expand a branch to see tasks, status and elapsed time, or select a child to inspect its read-only transcript (#600).

### Fixed

- Codex now keeps the main turn running when a subagent finishes. Child replies no longer appear as the final answer or trigger queued messages early. Reopened chats show saved turn durations when available (#600).

## [0.0.53] - 2026-12-12

### Fixed

- Codex and Claude now show a single-line preview of multiline commands and tool summaries so they no longer overlap nearby messages. Expand a tool to see its full input (#598).

## [0.0.52] - 2026-12-12

### Fixed

- Codex now shows nonblocking questions above the composer. Pick an option, type a reply, or dismiss the card while Codex keeps working. If the turn ends before Codex accepts a reply, the card stays available for retry (#596).
- Codex masks answers marked secret, keeps commas inside single answers, and restores missing text when a streamed reply finishes (#596).

## [0.0.51] - 2026-12-12

### Added

- Prominent bordered usage-limit pills integrated directly into each provider's pane header (**Claude Code**, **Codex**, and **Codex CLI**) as well as the bottom status footer, with clearer progress bars, medium-weight percentages, and amber/red cap highlights (#594).

### Fixed

- Codex usage limits now map `primary`/`secondary` windows by `windowDurationMins` (so weekly-only plans like `prolite` show `7d` instead of `5h`), persist to `codex_usage.json` across restarts, probe on startup (zero tokens), and refresh automatically after both native `Codex` and terminal `Codex CLI` turns (#594).

## [0.0.50] - 2026-12-12

### Fixed

- Chat transcript Markdown links pointing to local files (relative paths like `[Checklist](docs/checklist.md)`, bare OS paths like `C:/...` or `/C:/...`, and two-slash `file://C:/...` URLs) now open in Kynex's file viewer when clicked instead of being silently ignored as external URLs (#592).

## [0.0.49] - 2026-12-12

### Added

- **Codex CLI** terminal provider option alongside **Codex** native chat in the provider picker and command palette so you can launch either Kynex's native Codex chat pane or the pure interactive `codex` terminal TUI (with full session history & notify hook support for both) (#590).
- Codex native pane (`CodexPane`): compact top options bar with Reasoning Summary (`auto`/`concise`/`detailed`/`none`), built-in `/review` (`review/start` for uncommitted changes, base branch, commit, or custom instructions), live Turn Diff pill (`turn/diff/updated`, click to inspect changed files), and one-click MCP server reload (`config/mcpServer/reload`) (#590).
- Codex composer & live session upgrades: responsive centered composer with Model, Effort, Fast toggle (`serviceTier: "fast"`), and Sandbox & Approvals mode (`Read-only · Plan` / `Workspace · Guardian` / `Workspace · Ask` / `Workspace · Accept edits` / `Full access · Bypass`), prompt prediction ghost text (`thread/prediction/updated`, `Tab` to accept), `$skill` inline autocomplete + live `skills/changed` refresh, Guardian auto-review status & denial approval banner (`item/autoApprovalReview/*`, `thread/approveGuardianDeniedAction`), live streaming `Bash` output (`item/commandExecution/outputDelta`) and inline MCP tool progress (`item/mcpToolCall/progress`), automatic Codex thread title updates (`thread/name/updated`), and server notices (`model/rerouted`, `warning`, `configWarning`, `deprecationNotice`) (#590).

## [0.0.48] - 2026-12-11

### Added

- Dedicated native Codex chat & composer pane (`CodexPane`, backed by `CodexSession` over `codex app-server --stdio` JSON-RPC 2.0, cleanly decoupled from `ClaudePane` with shared `chat_ui` utilities): streaming replies and collapsible reasoning, interactive approval prompts (commands with session / execpolicy / network-policy amendments, unified multi-file `Patch` diffs, permissions, MCP elicitations) and multi-question `requestUserInput` forms, clipboard image paste + drag-and-drop + `@file` image linking (with preview chips and lightbox zoom) + inline `imageView`/`imageGeneration` thumbnails, live model & reasoning-effort pickers (persisted per project or pinned per session), Codex skills `/` popup, `#` memory notes to `AGENTS.md`/`AGENTS.override.md`/`~/.codex/AGENTS.md`, `!` shell runs, mid-turn steering (`turn/steer`), queued messages, `thread/compact/start`, `thread/fork`, `thread/revert` rewind (`Esc Esc`), `thread/name/set` rename sync, live plan/todo strip, context meter, MCP status, and separate Codex usage-limit meters in the footer (#588).

## [0.0.47] - 2026-12-11

### Added

- First-class OpenAI Codex CLI (`codex`) support in interactive `agent_cli` terminal panes: built-in provider picker entry with one-click non-interactive install, `Settings → Providers` status / sign-in / sign-out / in-place updates (`codex update` with npm & GitHub Releases version monitoring), fast incrementally-cached native session discovery and deletion from `~/.codex/sessions` + `session_index.jsonl` (handling reverted rollouts, compressed `.jsonl.zst` files, and filtering out subagent/guardian rollouts), zero-trust turn-completion notifications via `-c notify=[...]` alongside zero-allocation screen-pattern and native `hooks.json` tracking (#586).

## [0.0.46] - 2026-12-10

### Added

- Git pane: inline hover Undo / Delete buttons with two-click confirmation on every changed file and folder (including staged changes), a Discard all action and Collapse / Expand all toggle in the file tree bar, and right-click actions to undo staged changes, discard unstaged or all changes, delete files from disk, open in editor, reveal in file manager, and copy relative paths (#578).

### Changed

- Git pane: replace 3-second polling loops with filtered OS working-tree file signals (`WorktreeWatch`), add FIFO queueing and optimistic stage/unstage updates so rapid clicks respond immediately without dropping, batch multi-file discard/delete into single git calls, parallelize and load the Branches tab in two phases (local branches immediately, GitHub PR/ruleset metadata asynchronously without per-branch API calls when no active rulesets exist), share status between `GitPane` and `GitView`, cache folder tree metadata, and move diff syntax/word-diff preparation off the UI thread (#582).

### Fixed

- Session renaming: restore double-click inline rename and custom title display in Claude chat's session header, add double-click rename and a right-click "Rename session" action to agent pane headers, allow renaming live/fresh sessions in the Sessions and Agents panels (and via F2), and sync renamed titles immediately across headers, sidebar, and `knx session rename` (#580).
- Antigravity (`agy`) `/swarm` sessions: parked swarm workers and daemon monitor ticks no longer leave the session stuck as `Working`, stopping or deleting a live CLI session terminates its process tree immediately (and retries brief Windows `.db` file locks on delete), exited mounted CLIs clear their `Working` state, and live sessions in the Sessions panel now expose a hover Stop button (#574).

## [0.0.45] - 2026-12-09

### Fixed

- Claude chat: unwrap Bash `NAME=$(...)` command substitutions, PowerShell `$var = (...)` subexpressions, and quoted assignments when extracting auto-mode allow rules, and suppress duplicate `Task failed` notices for foreground tool calls (#570).

## [0.0.44] - 2026-12-08

### Added

- Claude chat: when Auto mode blocks a tool call without asking, Kynex now prompts you to add the extracted allow rule(s) (including prefix rules for long, piped, or multi-line `PowerShell`/`Bash` commands and `WebFetch` domains) to the project's permissions and retry (#563).

### Fixed

- Keep awake (`WhileWorking`) now also holds off idle sleep while an agent is waiting on you (`NeedsYou`) or running background tasks (#561).
- Project settings saves (`workspaces.json`, `groups.json`, etc.): serialize per-file writes with unique temp filenames, retry transient Windows rename locks, and coalesce overlapping background workspace saves to prevent intermittent "Couldn't save" errors (#559).

## [0.0.43] - 2026-12-06

### Changed

- Git diff viewer: Histogram diffs with Zed-style intra-line word-diff highlights, an always-visible colour-coded overview scrollbar showing added and removed regions with click-to-jump and active-change markers, a clearly visible horizontal scrollbar, clearer Prev / Next navigation, and a Full / Changes-only toggle in the file diff modal (#556).

## [0.0.42] - 2026-11-24

### Changed

- Claude Code and Claude Code (OpenRouter) panes are the Claude chat of 0.0.36 again: its transcript, tool rows, composer, model and effort pickers, permission and plan prompts, question forms, timeline, find and rewind, driven by its own session engine; Settings has Bypass permissions, Transcript width and Sleep idle sessions again, the footer shows the account's usage-limit meters, background tasks that end out of sight raise a toast, and `knx pane read` / `wait` on a Claude pane include what it last said (#545).

## [0.0.41] - 2026-11-23

### Changed

- Claude chat brings back the old transcript's feel: consecutive tool calls fold under one summary row ("Edited app.rs ×3, ran 2 commands"); text selects and copies across rows (Ctrl+C); the view glides with a streaming reply and goes to the end when a turn finishes; tool rows sit tight and may widen for output and diffs; each turn ends with a recap line (time, tools, cost, edited-file chips); answered permission prompts leave a one-line note; a status line under the transcript counts the turn's time.
- Claude chat composer: ↑ / ↓ recall earlier messages (queued ones first), Ctrl+R searches them, Ctrl+S stashes a draft, Esc Esc clears one, and unsent drafts survive a restart. Queued messages go out together when the turn ends; Ctrl+Enter sends them now and Alt+Enter steers them into the turn; click a queued message to take it back.
- Claude chat has the timeline back (Ctrl+Shift+T): one entry per message with its recap and the edits, commands, subagents, prompts and errors under it; clicking one glides the transcript there and flashes it, and Alt+↑ / Alt+↓ glide between turns the same way.
- Claude chat looks and reads as before 0.0.37: replies use the old markdown renderer, tool calls are flat disclosure lines, rows ease open and shut, Ctrl+F washes matches inside the text, and Page Up / Down, Home / End and Ctrl+Shift+O (expand every tool call) are back.
- Claude chat composer modes are back: `!` runs a command in the workspace (its output goes with your next message), `#` adds a note to a memory file, `?` lists the keys; Alt+T switches thinking, `ultrathink` is highlighted, Ctrl+G edits the draft in your editor, and Esc Esc on an empty message box rewinds to an earlier message (conversation, files or both).

## [0.0.40] - 2026-11-23

### Changed

- Claude chat: prompt suggestions show as gray ghost text inside the empty composer (Tab accepts) instead of a pill above it.
- Claude chat panes start in Auto permission mode when the model supports it (a `defaultMode` from your Claude settings still wins).

### Fixed

- Claude chat: the subagent strip now shows only while subagents run (finished ones open from their transcript row's Peek button), finished plans and interrupted subagents no longer linger, and transcript scrolling and the subagent peek do less work per frame.

## [0.0.39] - 2026-11-23

### Added

- Native Claude Code chat and composer pane (`ClaudeChat`) for Claude Code and Claude Code (OpenRouter), replacing Claude Code's terminal pane with a centered reading column, rich markdown and syntax-highlighted code blocks with copy and one-click terminal execution, image paste/drag-drop/attach with lightbox zoom, collapsible inline file-edit diffs, interactive permission/question/plan cards, live model/effort/mode controls, `/` slash commands and `@` file mentions, prompt suggestions, subagent live peek, session cost and context meters, `/fork`, and instant `.jsonl` history replay.

## [0.0.38] - 2026-11-21

### Added

- Native terminal support for the Kitty keyboard protocol (`CSI u` / `Shift+Enter`, `Ctrl+Enter`, `Ctrl+Alt`, `F1`–`F4` modifiers), focus reporting (`DECSET 1004`), alternate-screen mouse & wheel forwarding, and `Ctrl+Click` (`Cmd+Click` on macOS) for URLs, OSC 8 hyperlinks, and local file paths (opening in Kynex's file viewer at the line).
- Sticky keyboard navigate mode (`prefix n`, `Ctrl+B` then `N`): move focus (`h j k l` / arrows, `Tab` / `Shift+Tab`), swap (`Shift+H/J/K/L`), split (`v` / `-`), zoom (`z`), close (`x`), switch project tabs (`[` / `]` / `1`–`9`), switch workspaces (`{` / `}` or `p` / `n`), or enter resize mode (`r`) on single keys until `Esc`, with a toolbar mode pill (#451).
- Terminal image support: paste clipboard screenshots/images (saved under `<data dir>/pasted/` and inserted as paths) and drag-and-drop files or images onto any terminal pane, `Ctrl+Hover` (`Cmd+Hover` on macOS) floating thumbnail previews for image paths in terminal output, and inline terminal images via the Kitty graphics protocol (#453).

### Changed

- Improved terminal rendering performance under heavy TUI output with O(1) snapshot run accounting, 125 Hz burst pacing, per-row shaped-line caching, and real cell pixel dimensions on resize.
- Reduced idle CPU, polling, and per-frame work: looping animations pause completely while unfocused/minimized, the resources footer and git/worktree pollers park when hidden or unfocused, the toast timer stops when nothing is aging (and only ticks at 60 Hz while animating out), the sessions tree caches indexed sections instead of rebuilding every frame, and startup probes only the bundled label font instead of enumerating all system fonts (#333).

### Fixed

- Antigravity (`agy`) subagents no longer hijack the parent pane's session ID or add separate entries to session history, while keeping the parent agent marked as working in the Agents pane until its subagents and background tasks finish (#528).

## [0.0.37] - 2026-11-21

### Added

- Unified CLI update monitoring and in-place updates for **Grok Build** (`grok update`) and **Antigravity CLI** (`agy update`) alongside **Claude Code**, surfaced in the footer `Update` pill, About Kynex, the Kynex menu, Command Palette, and Settings → Providers.

### Changed

- Replaced the stream-json / ACP protocol wrappers and custom conversation UI with first-class `agent_cli` GPU terminal panes: every provider (`claude`, `agy`, `grok`, plus `agent_rules` CLIs like `codex`, `copilot`, `cursor`, `opencode`) now runs its native interactive CLI directly with its own TUI, permissions, and auto-updates intact.
- Starting a new session (`+`, `Ctrl+N`, or palette) replaces the current main `agent_cli` pane with an inline keyboard-first provider picker while keeping previously running CLI instances alive in the background so you can cycle through them from the Sessions list, Agents pane, or `Ctrl+PageUp`/`Ctrl+PageDown` without cluttering the layout. OpenRouter overrides are supported for **Claude Code (OpenRouter)** and **Antigravity (OpenRouter)** with model selection and OS keychain storage.
- Kynex now tracks agent status (Working, Needs You, Done) and session IDs via native CLI hooks for both Claude Code (`--settings`) and Antigravity (`~/.gemini/config/hooks.json`, guarded so standalone runs are untouched), with tightened `agent_rules` screen-pattern tracking as a fallback.
- Simplified notifications to in-UI status lamps plus a single optional background OS notification toggle (`Settings → General → Background notifications`), removing sounds, notification rules matrix, Dock/taskbar badges, and close-to-tray.
- Removed the Chat tab and non-standard session features (forking, child sessions/lineage, approval cards, rewind, timeline, subagent delegation, Claude project settings/extensions modals, scratch explorer, and AI auto-naming) in favor of pure project tabs, workspaces, tiling panes, Git, and terminal CLIs.
- Slimmed the `knx` control socket to `project`, `workspace`, `pane`, `session` (`list`, `new`, `open`, `rename`, `archive`, `pin`), `events`, `api schema`, and internal `hook` callbacks.

## [0.0.36] - 2026-11-20

### Fixed

- Antigravity sessions no longer prompt for read-only PowerShell script blocks (`ForEach-Object { ... }`, `Where-Object { ... }`), chained commands combining read-only and allowed rules, `fetch` tools, or in `Auto` mode; chained commands now also offer "Allow for session" suggestions.

## [0.0.35] - 2026-11-20

### Fixed

- Sessions that ran on OpenRouter or Antigravity reopen on it after an update or restart, instead of falling back to Anthropic for good.
- Antigravity sessions no longer prompt for read-only shell commands with `2>&1` / `2>$null`, quoted `|` patterns (like `git grep "a\|b"`), read-only `gh` commands, or `read` / `search` tools.
- Suppress "Go to session" and background task completion toasts when the Agents pane is open in the current workspace (#511).
- Permission prompts no longer duplicate a `Bash` command in the description or overflow the bottom of the pane on long descriptions.
- Refresh OpenRouter credit balance after Antigravity turns as well.

## [0.0.34] - 2026-11-19

### Added

- File links in a session (paths, and `file://` links agents write) open in Kynex's file viewer at the linked line, with a button to open them in your editor.
- Antigravity as a provider: Google's `agy` agent with its tools, on your OpenRouter key, so Gemini works without a Google subscription (Settings → Providers).
- Antigravity sessions follow the project's permission rules: read-only commands (`Get-ChildItem`, `git status`…) run without asking, and a prompt can allow a command for the session or always in the project.

### Changed

- The browser sessions use runs as one shared Playwright server instead of one per session, about 130 MB less memory for each open session. Each session still gets its own browser window.

## [0.0.33] - 2026-11-18

### Added

- The Git pane's file viewer is a read-only viewer you can read and copy from: a caret moved with the arrows, Home / End, Page Up / Down and Ctrl+Home / End (Shift to select), mouse selection (drag, double-click a word, triple-click a line), Ctrl+A, Ctrl+C and right-click → Copy, copying the text without the +/- signs. Images show before and after (click to zoom), SVGs as static pictures, PDFs as pages with zoom, and other binaries as a placeholder with Open / Show in folder. Nothing in a file is ever run, big files get a placeholder, and PDFs are drawn in a separate process so a bad one can't take Kynex down.
- A session that creates a git worktree (`git worktree add`) moves into it when that turn ends: it resumes with the worktree as its folder (name, pin and model kept), listed under that workspace; messages queued meanwhile go to it there.
- Settings > General > Notifications: for "a session finishes" and "a session needs you" separately, choose where the note goes (off, a toast, a system notification, or both) (#448).
- Your own sound for each of those events: pick a sound file (WAV on Windows), or keep the system's, or none; a provider or an agent can have its own (#447).
- Named layouts: the layouts menu saves the shown workspace's panes under a name ("Save layout as…"), applies a saved one to any workspace or project (new sessions in its session slots, fresh shells in its terminals; undoable), and exports or imports a layout as a JSON file to share.
- Find in a terminal's scrollback: Ctrl+Shift+F (Cmd+F on macOS) opens a bar over the terminal that tints every match, with "3 of 12", Enter / Shift+Enter to step through them (wrapping round) and Esc to close.
- Copy mode in terminals (`prefix y`, Ctrl+B then Y): a cursor you move over the scrollback with `h j k l`, `w b e`, `0 ^ $`, `g` / `G`, Ctrl+U / Ctrl+D, select with `v` (cells) or `V` (lines), and copy with `y` or Enter. `/` opens the find bar, `n` / `N` step through its matches, Esc leaves; a COPY badge shows while it's on.

### Changed

- Notifications settings are now per event; your old on/off notification and sound choices carry over.

### Fixed

- A `knx` wait (`--wait`, `pane wait`, `session wait`) is dropped as soon as its client goes away (Ctrl+C), instead of staying in Kynex until what it waited for ended.
- A session's cost carries over when it's closed and reopened, instead of starting again from $0.

## [0.0.32] - 2026-11-17

### Added

- `knx notify <title> [body…] [--pane <id> | --session <s>]` shows a toast in Kynex, or an OS notification while it's in the background; clicking it goes to that pane or session. It needs no OK.
- `knx api schema` prints the control protocol's requests, answers and events as JSON, generated from the protocol's own types, so scripts and agents can read it without Kynex running.
- `knx pane move <id> left|right|up|down|new-tab|tab <n>`, `swap`, `resize <id> <dir> [--by <px>]` and `zoom <id> [--off]` rearrange the shown workspace's panes the way the keyboard and mouse do, without asking for your OK.
- Choose where new worktrees go: a folder for all projects in Settings → General, or one per project under its Setup settings. The default is unchanged, and existing worktrees stay where they are.
- A workspace stays bound to its branch: when a session switches the branch of the folder it runs in, the workspace row's branch turns amber and a note offers to keep the new branch there. Claude is told to make a worktree for issue or release work instead.
- Claude's todo list shows above the composer while Claude works, with the item in hand marked. When the turn is over it folds to one line, and goes away once everything is done.
- `/fork` (or `/branch`) copies a session into a pane beside it. Sending to the copy continues the conversation as a new session (`--fork-session`); the original stays as it was.
- Steer a running turn: Alt+Enter, or Steer on the queue, sends the queued messages and the draft into the turn without stopping it, and Claude reads them at its next step. Ctrl+Enter still stops the turn first.
- `knx session new | fork | open | close | rename | archive | pin` and `knx workspace create <branch> --session [--prompt …]` let a session (or a script) start and arrange sessions. A session can be named by its number or by its session id.
- Sessions started or forked by another session, or with `/fork`, are its children: the sessions tree nests them under it (a parent folds them away, and its lamp shows theirs), the session header links to the parent and counts the children, and the Agents pane nests running ones. Deleting a parent moves its children up a level; archiving it archives them too. The links survive a restart.
- A session started at another session's request sends its answer back to it when its turn ends, shown there as a notice, as does the outcome of a `knx` request that answered `pending`. `knx session new --why <reason>` says in the child's first message why it was started, and `knx events` adds `session.created` and `session.closed`.

### Changed

- The sessions panel always shows a project's workspaces as rows, even when there's only one, and its sessions sit under them. New sessions are made with the `+` on a workspace's row (Ctrl+N still makes one in the shown workspace); the header's single "Add workspace" button makes a worktree on a branch or adds a folder.
- Every `knx` request that changes something (making or removing projects, workspaces and sessions, splitting or closing panes, running a command, sending a message) now waits for your OK on a card in Kynex, whoever asks, since a session's shell can run `knx` without a permission prompt. Not answered within 30 seconds, it says `pending` with a request id for `knx request wait`.
- Less work on every redraw: the sessions tree, the session header and the strips over the composer no longer rescan a session's history or the saved sessions each frame. With animations set to Reduced, the transcript jumps to a new reply instead of gliding and the scrollbar hides without fading.

### Fixed

- The sessions list and Ctrl+K no longer start with a "New session" row for every empty session a pane keeps ready; a session gets its row once something is sent to it.
- Deleting a session or removing a workspace no longer hides the other workspaces for a moment or freezes the window, and a deleted session no longer flashes back in the list.

## [0.0.31] - 2026-11-16

### Added

- The composer takes the CLI's input modes: `!` runs a shell command in the session's folder (shown in the transcript, sent to Claude with your next message, and back on resume), `#` adds a line to CLAUDE.md, CLAUDE.local.md or ~/.claude/CLAUDE.md, and `?` in an empty composer shows its shortcuts. Backspace or Esc in the empty field leaves a mode.
- Long pastes (10 lines or 1,000 characters) fold into a `[Pasted text #1 +120 lines]` chip that sends in full; click it to put the text back.
- A Thinking switch beside effort (Alt+T), per project and live on running sessions. `ultrathink` is coloured while the CLI says it raises the turn's effort.
- Bypass permissions, when turned on in Settings → General, joins the mode list and Shift+Tab, with the composer in the error colour while it's on.
- `knx` drives terminal and agent-CLI panes: `knx pane read <id> [--lines N]` returns what a pane shows, `knx pane run <id|new> <command> [--wait]` types a command into a shell pane (or a new one) and with `--wait` answers with its exit code and what it printed, and `knx pane prompt <id> <message> [--wait]` / `knx pane wait <id>` send a message to an agent pane (codex, opencode…) and wait until it's done or blocked. Panes in other workspaces and tabs work too (one never shown is started), `knx pane list --all` lists them, every wait takes `--timeout <seconds>`, and `knx events` tells when an agent pane finishes or wants you.
- Terminals start PowerShell and bash with small hooks that tell Kynex when a command ends, how, and what it printed; nothing shows in the terminal. `KYNEX_NO_SHELL_HOOKS=1` turns them off.
- An agent rule can say which key sends a message (`submit`), how long after typing it's pressed, and how long the agent may take to start.

## [0.0.30] - 2026-11-14

### Changed

- The sessions tree drops its Pinned / Recent / Older / Archived headers: under each workspace, pinned sessions come first and the rest newest first, with older ones behind a "Show N more" row. Archived sessions are hidden unless "Show archived" is on in the panel's menu; then they're last, dimmed. Workspace rows have a line between them and, folded, how many sessions they hold.

### Fixed

- The session header's "working in" chip no longer follows a command that only looks into another worktree (`cd` there to read its log, `ls`, `cat`…): only edits and commands that change something move it.
- One pane layout for every project and workspace: switching keeps the panes, their sizes and the tool panes where they are, and only swaps in that workspace's sessions.

## [0.0.29] - 2026-11-14

### Added

- A session knows it runs in Kynex: Claude is told so, and its shell has a `knx` for the Kynex it runs in (whatever is installed, a dev build included) with `KYNEX_SESSION`, `KYNEX_WORKSPACE_DIR` and the app's address set, so `knx session list` and the rest work from inside a session and say which session asks.
- Removing a workspace keeps its sessions: the confirmation offers "Also delete its N sessions", and the ones kept stay under a folded "Removed workspaces" section, to read, to continue in the project's own folder, or to forget (which deletes them).
- Panes move with the mouse: drag one by its header or bar (sessions, the tree, Git, timeline, terminals, agent panes) onto another pane; near an edge it goes to that side, in the middle the two swap, and the target shows where it will land. The pane menu has Move left / right / up / down too, and the arrangement is saved with the layout.
- The Agents pane: everything running or wanting you, in every open project, in one list. Sessions waiting on you come first, then finished ones you haven't seen, then working ones (sessions with only background tasks too), each with its workspace and what it's doing; the other agent CLIs in terminal panes are listed with them. Click a row to go there; its menu stops a session, opens it to the side, or goes to its prompt. Open it from a pane's menu ("Agents beside"), the palette ("Toggle Agents pane") or Ctrl+Shift+J (⌘⇧J).

### Changed

- The other agent CLIs in terminal panes are listed in the Agents pane rather than under their workspace in the tree; the workspace's lamp still counts them.
- The sidebar is one tree: each workspace is a row that folds, with its sessions under it as full session rows (menu, rename, pin, archive, delete, drag, picking, the list keys), so every session is listed once, under the workspace it runs in. The selected workspace is open, others open by hand; a folded one's lamp counts what has news, and clicking a lamp that wants you goes to that session. A project with one workspace, and chat, show just the sessions.
- Under a workspace: Pinned, Recent (open sessions and those used in the last week, at least the newest five; a new session at the top), the groups, Older (folded) and Archived. The date sections are gone. "Archive sessions older than…" and "Purge archived" are on the workspace's menu.
- The title filter looks through every workspace and opens what holds a match: folded workspaces, groups, Older and the archive.
- The Sessions and Workspaces panes are one pane now, the tree. "Sessions beside" opens it, Ctrl+B b and the toolbar button toggle it, and layouts saved with either (or both) open with it.

### Fixed

- Open sessions of another workspace no longer show as rows that can't be closed in the sessions list.
- A session dragged and let go outside a target no longer leaves its group, the pinned ones or the archive; drop it on Recent to make it loose again.
- Empty new sessions no longer pile up as "New session" rows: one you leave without sending anything closes (unless it holds a draft or a pane shows it), "+" doesn't open a second while the shown one is still new, closing a pane tidies the sessions it let go, and open rows not on show have a close button.
- Sessions deleted outside Kynex (by hand, or by `claude`'s own clean-up) no longer stay in a workspace's saved pins, names, groups and archive.
- "Move to" a group and "Remove from group" keep a session pinned; dragging it onto a group or Recent still takes it out of the pinned ones.

## [0.0.28] - 2026-11-12

### Added

- The Git pane: a worktree list and the selected worktree's changed files as a folder tree beside the session. Click a file for its whole diff in a modal, with previous / next change buttons (N / P, F7, Alt+Up / Down); the session header's branch chip opens the pane.
- The Git pane has a toolbar button, a key (Ctrl+Shift+G, ⌘⇧G on macOS) and a palette entry ("Toggle Git pane"), and a close button of its own. It opens where it was last, beside the same panes at the same size, so the other panes get their sizes back; the first time it opens on the right of the focused session.
- Stage, unstage, discard and commit from the Git pane: each file and folder has a box (ticked when staged, a dash when partly staged) that stages it or unstages it, with Stage all / Unstage all above the tree; a row's right-click menu stages, unstages, opens the diff or discards (asking once more on the row); the commit box with Amend sits at the foot, for the worktree picked in the pane.
- Fetch, pull, push and the branch picker (switch or create a branch) in the Git pane's bar, with how many commits there are to push and pull, for the worktree picked in the pane. In a narrow pane the buttons fold to icons.
- A History tab in the Git pane: the branch's commits (subject, author, age), more loading as you scroll. Clicking one opens its message, files and diff in a modal over the window; Esc or a click outside closes it. Each workspace remembers which tab its pane shows.
- A Branches tab in the Git pane, with what the Git view's had: switch, new branch from here, rename, publish, open the pull request, compare with the default branch (in a modal), delete with undo, delete on the remote, and the worktrees.
- "Purge…" in the sessions panel's Archived section deletes the archived sessions, all or those older than 30 days, 90 days or a year, after asking. Open sessions are kept and the toast says so.

### Changed

- Git is done from the Git pane beside the session: the toolbar's Code / Git tabs and the full-window Git view are gone, and the Git pane's button takes their place. A project left on its Git view opens on its conversation with the Git pane open. File links in the transcript open the file's whole diff in a modal (with All / Staged / Unstaged for a file partly staged); chat, which has no panes, keeps the Git modal.

### Fixed

- Windows: the taskbar, Start menu and desktop show Kynex's new icon after an update, not the old one the shell had cached; Kynex tells the shell once per version, and `install.ps1` does too.
- Right-clicking a workspace, a session or a group in a pane opens its own menu again, not the pane's, so "Remove workspace" can be reached; right-click in a terminal pane no longer pops the pane menu over the copy / paste.

## [0.0.27] - 2026-11-11

### Changed

- A new icon: a K whose stem is a text caret and whose arms are a prompt chevron. In the title bar the caret is the lamp: it takes the shown session's state colour and pulses while Claude works.

### Added

- The sessions list and the workspaces can be panes: "Sessions beside" and "Workspaces beside" on a pane's right-click menu, or the command palette. The sidebar shows whatever isn't a pane in the tab, and steps aside when both are.
- Your own themes: JSON files in the themes folder of the data dir set the palette, syntax colours and the pane tile look (gap, border, corner radius, active and inactive border colours) over a built-in theme. They show in Settings → Appearance, change live when the file does, and a file that doesn't read is reported and left out.
- Less idle CPU: spinners slow down while Kynex is in the background, the CPU and memory readout is only sampled when the footer is shown and the window is in front, toasts that aren't ageing wake up less, and the session header no longer scans tool history every frame in a project without linked worktrees.
- A control socket and `knx` subcommands for scripts: `knx project | workspace | pane | session | events …` talk to the running Kynex (open a project, make a workspace, split panes, send a prompt and wait for the turn to end), and `knx <folder>` opens the folder in the running Kynex instead of starting a second one. See the README.
- Layout history: Ctrl+B U / Shift+U undo and redo a change to the panes, Ctrl+B Shift+R reopens the pane closed last beside the focused one (changes made since stay), and Ctrl+B S lists older layouts (one kept every 15 minutes, 48 of them, so yesterday's is still there after a restart) to bring back. The palette has them too.
- When the window is too narrow for the panes of a tab, one shows at a time with a strip to switch between them; the split returns when the window grows.
- Settings → Keyboard lists every shortcut with the keys it has now (your `keymap.json` included), with a search box. Its key (Ctrl+B ?) and the palette's Appearance, Keyboard and Storage entries opened the wrong Settings section; they open the right one now.
- The terminal is a pane: it splits, moves between tabs and zooms like a session, and two can sit side by side.
  Ctrl+` shows one below the workspace, focuses it, or hides it; an open dock comes back as a pane where it was.
- A terminal pane shows what was on it before a restart, above a fresh shell (Settings → Terminal scrollback turns it
  off). What's kept goes when the pane, or its workspace or project, closes.
- Agent panes: Codex, Copilot, Cursor or opencode in a pane next to Claude (a pane's menu or the palette). Kynex reads
  what each is doing off its screen, so its lamp, the tab's and the workspace's, Go To's filters, toasts and sounds
  work as for a session, and one that printed how to resume is resumed after a restart. The rules are JSON files;
  add or change an agent in Kynex's `agents` folder.
- A pane's header dragged onto a pane tab moves the pane there (onto + it gets a tab of its own), splitting that tab's
  focused pane along its longer side; the palette has Move pane to tab too. A terminal's menu offers one in another
  workspace, since terminals and sessions stay with their folder.
- Custom commands: list programs in `commands.json` (in Kynex's data folder, or a project's settings folder) with a
  name, an argv, where they show (a popup that closes when the program exits, a pane, or in the background) and an
  optional key, e.g. one key for lazygit. They run in the selected workspace's folder with `KYNEX_WORKSPACE_DIR`,
  `KYNEX_BRANCH` and `KYNEX_SESSION_ID` set, and are in the palette.
- The Git view and the timeline are panes too: "Changes beside" and "Timeline beside" on a pane's menu put a
  workspace's changes or a session's timeline next to it, and the timeline can be resized. Ctrl+Shift+T toggles it.
- With notifications on, a session you aren't looking at that finishes or needs you shows a toast that takes you
  there, and an optional sound (Settings → Notifications) plays.
- The palette (Ctrl+K) groups sessions by project and workspace, with Needs you / Working / Idle / Done
  filters (Tab cycles them), and Ctrl+Shift+A (Cmd+Shift+A on macOS) jumps to the next session that needs you.
- Herdr-style keys: Ctrl+B then a key splits, moves between, swaps, zooms and resizes panes, and
  works pane tabs, workspaces and projects; Ctrl+B B toggles the sessions column.
  Changed: the sessions column moved from Ctrl+B (Cmd+B on macOS) to Ctrl+B then B, and in a
  terminal a single Ctrl+B now reaches the shell after a 1 s pause, or as Ctrl+B Ctrl+B.
- Each workspace's panes and tabs are saved, and every session in them comes back after a
  restart (a session's process starts when you focus or use its pane).
- Panes: split a workspace into several sessions side by side (Split pane right / down in the
  palette, Ctrl+K), each a tile with its own conversation, message box and prompts. Drag the gap
  between tiles to resize them, both ways at once where a row and a column meet; double-click a
  gap to even it out. The focused tile's border is in the project's colour. Settings →
  Appearance → Pane tiles sets the gap (0 for flush panes), border and corner radius.
- Pane tabs: a workspace can hold several layouts of panes, each in a tab above them with a lamp
  for its sessions. New pane tab (palette) or the + opens one with a new session; click a tab to
  show it, double-click to rename it, drag to reorder, × or middle-click to close. With one tab
  the row is hidden.
- Panes from the sidebar and by hand: right-click a past session → "Open to the side" or "Open
  below" puts it in a pane of its own, and dragging a session onto a pane's edge splits there
  (onto its middle, it opens in that pane). Right-click a pane's header to split it, zoom it to
  fill the tab, move it to another tab or close it; each tile's header has its lamp, model, and
  zoom and close buttons. Right-click a pane tab to rename or close it.
- Workspaces: the sidebar lists a project's workspaces (its main tree, git worktrees and added
  folders), each with its branch, a lamp for the sessions working in it, its changes on hover and
  the sessions open in it, each with a lamp of its own. Pick a workspace to switch to it, or a
  session to focus its pane; step through workspaces with Ctrl+Alt+PageDown / PageUp (Next /
  Previous workspace in the palette, where they're also listed); right-click one to open it in
  your editor, file manager or terminal. The selected workspace's past sessions are listed below.
- New workspace: the + beside Workspaces makes a git worktree on a branch, new (off the default
  branch) or existing, and opens it with a new session. Right-click a workspace to remove its
  worktree (the branch stays); Kynex asks first when it has changes or a session still working.
  KNX Ops workers' worktrees show as workspaces, marked "worker".
- Folders as workspaces: the folder button beside Workspaces adds any folder (scripts, notes,
  tools) as a workspace of the project, with its own sessions and terminal. It's marked "folder",
  and right-click → "Remove folder from workspaces" takes it out of the list without touching the
  disk. A project that isn't a git repository can add folders too. Right-click a workspace →
  "Open in a new tab" makes it a project tab of its own, which stays one.

### Changed

- Less CPU while Kynex is busy or in the background (#333): the Git view stops polling when it isn't on screen,
  streaming replies are re-parsed a few times a second, the sessions panel builds only the rows it shows, and session
  titles are read again only for logs that changed.
- Everything follows the workspace you're in: switching workspace switches the sessions, the
  terminal (each checkout keeps its own shells), the Git view, the path and open-in buttons and
  the session header together, and switching back finds each as you left it. The header's
  "working in <worktree>" chip now switches to that workspace.
- A git worktree is a workspace of its project, no longer a project tab of its own: "Open as tab"
  in a worktree's Git view switches to that workspace, and worktrees open as tabs by an earlier
  version fold into their project when Kynex starts.
- Worktrees refresh faster and quieter: Kynex watches each repository's git folder (a worktree
  made or removed, a commit, a branch switch) instead of polling every 10 seconds, with a
  60-second fallback, so a new or removed workspace shows at once and an idle Kynex starts no `git`
  processes. The list appears first and each worktree's changes fill in after, read in parallel.
  On Windows, read-only `git` calls run Git for Windows' real `git.exe` directly instead of its
  `cmd\git.exe` wrapper, which halves the process starts.
- Git reads without a process: the worktree list, each worktree's changed-file count and its
  distance from its upstream and from the default branch are read in-process (with `gix`),
  about ten times faster than running `git status`. Anything that writes (commit, push, pull,
  worktree add / remove) still runs `git`, so hooks and your credential manager work as before,
  and `git` also answers where the in-process read can't (a sparse checkout, submodules, a
  repository owned by someone else, an upstream it can't follow).

### Removed

- KNX Ops (the chief of staff) is gone; run several sessions with workspaces, tabs and panes
  instead. A state saved on its tab opens on your first project. Leftover `<repo>-chief-worker`
  worktrees and `chief-worker` branches can be removed by hand.

### Fixed

- The session cost adds up across a restarted `claude` process (a mode change, a rewind) instead of keeping only the larger leg.

## [0.0.26] - 2026-11-09

### Added

- A `reviewer` agent among the built-in ones: read-only, on Sonnet, it gives a finished change a
  second read against its task and reports only real problems. If you've edited your agents,
  "Restore defaults" in Settings → Agents brings it in.

### Fixed

- The `checker` agent can use PowerShell on Windows, so it runs a project's `.ps1` checks
  directly instead of through Bash.

## [0.0.25] - 2026-11-09

### Added

- "Animations: reduced": transitions stay, while spinners, pulses and the logo tick about 12
  times a second instead of every frame, so you still see Claude working without the CPU cost.
  On a machine without a GPU, "as the system" now picks this instead of turning animations off.

### Fixed

- Switching to another project could leave its sessions list loading for a long while: each
  session starting or replying there threw away the list just read and read it again (#296).

## [0.0.24] - 2026-11-06

### Added

- Tools you install while Kynex runs are usable without restarting it (#290). On Windows, new
  terminals and Claude sessions read the PATH and new variables from the registry when they
  start, and the terminal's new Restart button starts the shell over to pick them up.

### Changed

- Claude's browser is a setting now: Settings → General → Browser picks Edge, Chrome or off,
  and every session gets it without setting up a server. It opens Playwright's own window, with
  a profile kept per folder (sign in there once), instead of driving your browser through the
  Playwright extension, which kept breaking (tabs that reopened when closed, pairing lost on
  restarts). The browser preset in Extensions → Add a server is gone, and a Playwright server
  you set up before says it's no longer needed.

## [0.0.23] - 2026-11-05

### Changed

- On a machine without a GPU (Cloud PCs, VMs, remote desktops), "Animations: as the system"
  now turns animations off: Windows draws there on the CPU, and spinners, pulses and smooth
  scrolling kept it busy. Pick "Animations: on" to keep them (#287).

### Fixed

- Long waits no longer look like a frozen app (#282). Starting Claude, a worker's worktree,
  browser servers, a terminal's shell and big first messages all happen off the UI thread, and
  "Starting Claude…" / "Starting PowerShell…" show meanwhile; a `claude` that won't start is no
  longer retried on every keystroke. A first launch says "Checking Claude Code…" instead of
  showing the workspace and then the setup screen. The sessions panel, command palette, Git
  History, rewind, Storage and the Grok model picker say they're loading instead of "empty";
  restoring files and Ctrl+G editing show a spinner toast until they're done, and text typed
  while the editor is open is kept. Fetch and push can be cancelled, and Git's buttons say
  when another operation is running.

## [0.0.22] - 2026-11-04

### Added

- An Agents button (the robot) in each project's toolbar opens the project's delegation
  settings, now their own section, with what each part does and an example rule. **Ask Claude
  for a rule** and **Ask Claude for new agents** put a request in the message box; Claude
  answers in code blocks to paste back. Claude knows where these settings are and points you
  there (#278).
- The README has a short "Set up a project" checklist.

### Fixed

- A long message in the composer scrolls to the end: the box follows the cursor as you paste,
  type or move through it (#276).

## [0.0.21] - 2026-11-04

### Added

- Delegating to subagents: sessions on Sonnet or Opus get cheaper subagents (a Haiku worker
  for contained, clear work, a checker that runs builds and tests and reports only failures,
  a web researcher, and a Sonnet worker for the middle ground), each with a short report, and
  keep design and debugging to themselves, so the expensive model spends fewer tokens on
  routine work. On by default. Settings → Agents turns it off, and adds, edits or removes
  agents; they're Kynex's own and never written to your `.claude` folders. A project can
  turn delegating or single agents off and write its own rule in its Claude settings. The
  session header counts the subagents a session used (#272).
- While a turn runs, a strip over the composer lists its subagents, each Working, Done or
  Failed, with the agent, its task and how long it has run.

## [0.0.20] - 2026-11-03

### Fixed

- The browser (Playwright extension) stays connected: a browser server that dies starts
  again on its port and the session reconnects to it (#267), and while a session uses the
  browser Kynex keeps the connection busy so the extension doesn't drop it when idle (#268).
  Chats and title helpers no longer start your MCP servers.

## [0.0.19] - 2026-11-02

### Changed

- The sessions panel has no Active section any more: a working session stays in its place,
  so one moved into a group shows there right away instead of only once it was done (#263).
  A folded group shows a lamp on its header for its sessions with news, with how many when
  there's more than one.

## [0.0.18] - 2026-11-02

### Added

- `/mcp`, `/plugin`, `/agents`, `/hooks` and `/skills` open the matching Extensions section,
  `/mcp reconnect <server>` restarts a server, and `/permissions` opens the project's rules.
  Before, these went to Claude as text and did nothing (#259).

### Fixed

- When auto mode blocks a tool call without asking (a browser click, a command), the call
  now says so and why, with buttons to allow that action or the whole MCP server in the
  project. The rule applies to running sessions right away and Claude tries again (#259).

- Fewer browser connections when sessions use your own browser (the Playwright extension): a
  session that starts before its browser server is ready now waits for it instead of opening a
  connection of its own, no spare server is kept running, and a server's leftover processes
  end with it. Each session keeps its own tab group (#258).

## [0.0.17] - 2026-11-02

### Fixed

- Grok's model picker is no longer empty until you've sent a message: Kynex asks Grok for its
  models once it's enabled and installed, and again a minute later if that failed (before
  signing in, say) (#252).

### Security

- pulldown-cmark 0.13.6, for RUSTSEC-2026-0433 (quadratic parsing of nested wikilinks, an option
  Kynex doesn't enable) (#256).

## [0.0.16] - 2026-11-02

### Added

- Grok as a provider, opt-in under Settings → Providers, which also installs Grok Build and signs
  in to it in the browser, no terminal needed. A session runs Grok Build in the project
  folder, on its own login, with its tools, over the Agent Client Protocol: one process per
  session that stays up between messages and sleeps when idle, like Claude's. Grok asks before
  edits and commands in Kynex's own permission prompts; Accept edits and Auto let edits through,
  and the mode switches live. Messages written while Grok works wait for the turn to end. The
  context meter, each turn's cost and the session's token totals come from what Grok reports. Grok
  sessions started in Kynex stay in the sessions list and reopen with their transcript, read
  from Grok's own records.

- OpenRouter's daily cap on free models in sight: on a `:free` model the footer shows today's free
  requests left beside the credit, the tooltip says when the count resets (midnight UTC), and a
  session that hits the cap says what it is (50 a day, 1000 once $10 of credits are bought), when
  it resets, and to switch to a paid model meanwhile.

## [0.0.15] - 2026-11-01

### Added

- OpenRouter sessions pick Work or Chat in the composer. Work is Claude Code, as before; Chat only
  talks, so any OpenRouter model works, including ones without tool calling that Claude Code can't
  use. Those are marked "No tools" and switch a new session to Chat; a Work session that hits one
  offers to continue in Chat. Chat has its own model per project; replies stream in, sessions list,
  reopen and rewind like the rest, and show OpenRouter's real cost (#243).

## [0.0.14] - 2026-11-01

### Added

- A permission prompt says why it appeared under its title: which settings file holds the ask
  rule that matched, or that Auto mode's safety check, a hook or the permission mode asked (#233).
- Claude settings → Rules in effect: every permission rule that applies to the project, from your
  user settings, the repo's `.claude/settings.json` and `settings.local.json` and Kynex's own, with
  a box to try a command (allowed, asks or denied, and by which rule, judged part by part of a `&&`
  chain) and a note where an ask or deny rule cuts into an allow (#233).
- Claude settings → Setup, which a folder opens on the first time you open it (from Open project, the
  Git view or the sessions list; not a worktree): whether Claude Code
  trusts the folder (with a Trust button), the mode new sessions start in, the ask rules that will
  prompt even in Auto mode, and starter rules for what's in the folder (git, Cargo, npm, Python,
  Go, .NET) to allow in one click, for both Bash and PowerShell. Never a push (#233).
- KNX Ops workers can ask you multiple-choice questions, through an `ask_user` tool Kynex gives
  them (it doesn't depend on the CLI's own question tool). They stack up (oldest first, each with
  its project), the box under the conversation answers the first one, and you can pick another
  from the list above it. Your answer goes straight back to the worker, which carries on; the
  chief hears when a question is asked and answered, and isn't blocked otherwise (#235).
- KNX Ops workers run on Haiku (Anthropic) instead of their project's model: in benchmarks it did
  clear tasks as correctly as Opus at a thirtieth of the cost. Claude settings → Model has a Careful
  mode switch per project that adds a read-only Opus planner and reviewer for larger or riskier tasks,
  and a choice of Haiku, Sonnet or Opus for the project's workers. The reporter shows each worker's
  cost, and how much of it Opus took, and lists the subagents running under it (#237).
- Prices per million tokens show on the model picker, in the worker-model choice and on the KNX Ops
  start screen, for the 5.5 models (Haiku $0.10 in / $0.50 out, Sonnet $2 / $10, Opus $4 / $20),
  so the cost of a choice is in front of you (#237).

### Changed

- The chief of staff is now **KNX Ops**, a tab of its own in the title bar after Chat (it was a
  switch inside Chat). Ctrl+1 is Chat, Ctrl+2 KNX Ops, and the projects start at Ctrl+3 (#230).
- The reporter splits a worker's cost by model when more than one took part, for example
  "$0.16 (Opus $0.14 · Haiku $0.02)", instead of only how much was Opus.

## [0.0.13] - 2026-10-31

### Added

- Settings → Providers: your Anthropic sign-in (sign in or out), and OpenRouter: a key kept in the
  OS keychain and checked against OpenRouter (credit left, or what's wrong: a bad key, no credits,
  rate limits, an unknown model), the output cap, and My models, picked from OpenRouter's catalogue
  with prices and free models marked.
- OpenRouter without a terminal: on launch Kynex picks up a setup made by hand (`OPENROUTER_API_KEY` /
  `OR_MODEL`, or `ANTHROPIC_*` variables or a `~/.claude/settings.json` env block pointing at
  OpenRouter), moves the key into the keychain and checks it. The sign-in screen offers OpenRouter
  next to Anthropic, and with an OpenRouter key Kynex opens without an Anthropic sign-in, new
  sessions running on OpenRouter.
- A provider picker beside the model picker on a new session, when both are set up: the model list
  follows it (Claude's models, or My models), effort hides on OpenRouter, and the project remembers
  the pick. A session keeps its provider once it starts and reopens on it; OpenRouter sessions
  carry an OR mark in the sessions panel (whose menu can group sessions by provider) and are named
  from their first words. The footer shows what's left on the OpenRouter key beside the usage
  limits; OpenRouter sessions show no Claude-priced cost.
- Kynex asks to trust a project folder Claude Code hasn't trusted yet, instead of the CLI
  quietly ignoring its `.claude/settings.json` and `.mcp.json`.

### Fixed

- A new session no longer gets stuck on "No conversation found with session ID" when its
  process restarts before the first message (#224).
- Drag-selecting chat text no longer misses the first or last letter (#226).

### Changed

- The composer's model and effort pickers are two separate chips instead of one.

### Removed

- Projects inside WSL (`\\wsl.localhost\…`) no longer run Claude, git or editors inside the
  distro; WSL isn't supported.

## [0.0.12] - 2026-10-31

### Added

- A chief of staff in the Chat tab (Chat → Chief): give it a goal and it sends the work to a
  chief worker in each project, relays their questions, and reports back as each one finishes.
  The chief runs on Haiku and can open or create projects. Workers run on their project's model
  with no permission prompts (a warning says so before it turns on), each in its own git worktree
  (branch `chief-worker`), and can use subagents; pushes, deletions and publishing are flagged.
  A reporter above the conversation shows every worker, what it's doing, its question and the
  tokens it has used, with Stop and Stop all.

### Changed

- The model is per project (and chats have their own), with no pick for every tab any more.
  "This session" at the top of the composer's model menu pins a model to the open session
  instead, which the chip shows with a bubble; the pin is kept with the session, so it still
  applies when the session is resumed.

## [0.0.11] - 2026-10-30

### Added

- Idle sessions go to sleep: after 30 minutes with nothing happening (Settings → Sleep idle
  sessions: 15 minutes, an hour or never), a session's `claude` process and its MCP servers
  stop to free memory. Its transcript stays, and it starts again when you open it or type.
  Sessions that are working, waiting on you, have queued messages or background tasks, or
  use the browser stay awake.
- Permission prompts have a plain "No" choice that refuses without a reason, as Esc does,
  above "Tell Claude what to do differently".
- Select several sessions in the sessions panel (the Select button, Ctrl+click or Shift+click)
  and archive or delete them together, with one confirmation that says how many. Sessions
  still working are kept.
- The sessions panel is organised in sections: Active (working, waiting for you, or finished
  and unseen) at the top, then Pinned in your order, the date headers, groups, and Archived.
  Headers only show when there's more than one section. Sessions from another worktree or
  branch show it after their title.
  - Right-click picked sessions to archive, group or delete them all; drag them together.
  - Delete archives the picked sessions, and Shift+Delete deletes them after asking. In the
    list, ↑ / ↓, Enter and F2 move, open and rename.
  - "Archive sessions older than 30 days / 90 days / a year" in the panel's menu and in
    Ctrl+K. Pinned and grouped sessions stay.
  - Drag pinned sessions and group headers to reorder them. Deleting a group asks whether to
    keep its sessions or archive them.
  - Ctrl+Shift+] / [ move between sessions too.
- Drag project tabs along the title bar to reorder them; the order is kept across restarts.
  Ctrl+Shift+PageUp / PageDown move the shown tab one place without the mouse.
- A Branches tab in the Git view: every branch with its upstream, pull request and checks
  (through `gh`), whether it's merged or squash merged, and a shield on protected ones.
  Switch, branch from, rename, publish, compare with the default branch, open its pull
  request, or delete it (and its remote branch). "Clean up merged…" deletes every finished
  branch at once after one confirmation, and Undo brings them back. Worktrees can be added,
  opened as a project and removed there too.
- The Extensions page does more:
  - MCP servers show their tools and, when they fail, what they last logged.
  - Servers can be restarted in the open session, and signed in to (OAuth) without a terminal.
  - Browser servers have a Test that has Claude open a page with them.
  - Plugins say what they add (skills, commands, agents, hooks, MCP servers) and can be turned
    on or off, updated and uninstalled.
  - Browse the added marketplaces, install from them, and add another marketplace. An install
    that runs a marketplace's command shows that command and asks first.
  - New read-only tabs for Skills & commands, Agents and Hooks, each grouped by where it's
    defined.

### Changed

- The UI follows its design spec throughout:
  - Sessions panel: date, Pinned, group and Archived headers are section labels that fold
    with a count.
  - Transcript: your messages have no border, and a session's name isn't bold. Tool runs drop
    the terminal icon on every row and spin only on the step that's running. Text is 820 px
    wide in the Readable column, and code blocks and tables in replies widen into the tool
    column when their lines are long.
  - Code blocks show the language top right, with Copy and Run beside it on hover. Edit diffs
    are numbered with the file's line numbers.
  - The composer shows model and effort as one chip. The command palette groups results under
    Sessions, Projects and Actions.
  - The palette, find bar, toasts and terminal strip take their specified sizes, and terminal
    shell names are monospaced.
  - Every dialog dims the window the same way, and every colour comes from the theme.
- Changing a project's effort, or adding rules or extra folders, reaches its running sessions
  at once instead of restarting them; they keep their browser tab and "this session" rules.
  Only taking a rule or folder away (or effort back to the default) still restarts a session,
  once it's idle, and only the sessions it affects.
- Effort has its own picker beside the model's instead of sitting under the model list. The
  model picker lists the newest of each family first, most capable first (Fable, Opus,
  Sonnet, Haiku), then older versions as a compact line per family.
- Replies no longer show a "Copy message" button on hover, which looked like a stray copy
  button beside code blocks; select the text to copy it.

### Fixed

- Toasts stay in the conversation's corner instead of drawing over the timeline or sessions
  panel.
- Opening an old session no longer moves it to Today in the sessions panel: sessions are
  dated by their last message, not by when their log file was last touched.
- The composer's session-files button and its count of new scratch files no longer vanish
  when you send the next message; the count stays until you open the files.
- The Git view's diff scrolls sideways to the end of long lines instead of cutting them off,
  and the line numbers stay in place while it does.
- A session using your own browser (the Playwright extension) keeps its pairing and tabs when
  its `claude` process restarts, instead of pairing again with a new connect tab. Kynex runs
  that browser server itself for each session and hands it to every process.

## [0.0.10] - 2026-10-30

### Added

- Zoom: Ctrl+= / Ctrl+- / Ctrl+0 (Cmd on macOS; rebindable in `keymap.json`) make the whole
  window bigger or smaller, text, icons and spacing together, from 67% to 250%. It's also
  in Settings → Appearance, and Kynex remembers it.
- A "System" theme that follows the OS's light / dark setting as it changes (Kynex Light or
  Kynex Dark).
- Settings → Appearance → Status footer: hide the footer if you don't want it.
- `@file` mentions: typing `@` in a project session lists the project's files and folders,
  fuzzy-matched as you type (matched letters in bold). Tab or Enter puts `@path` in the
  message; picking a folder lists what's inside it.
- Command palette (Ctrl+K / Cmd+K, rebindable as `command_palette`): search every open
  project's sessions, the tabs, and actions (settings pages, themes, panels, zoom…) with
  their shortcuts, and jump or run with Enter. With nothing typed it shows recent sessions
  and the actions you used last.
- Find in the conversation (Ctrl+F / Cmd+F, rebindable as `find`): matches are highlighted
  in messages, replies, thinking and tool output, "3 of 12" with Enter / Shift+Enter to
  move between them; a match inside a folded tool run opens it.
- Session files: "Files" in the session header, or the files button beside the composer,
  opens an explorer of everything a session left: its scratch folder (Claude's scripts,
  notes, downloads), the project files it edited (marked while git still has changes for
  them, with Show changes), the images in the conversation and its background tasks'
  output. A file opens in a preview (highlighted code, rendered markdown, pictures) with
  Go to file, which shows it in your file manager, Open in editor and Open. The lists
  follow changes as Claude works, and the composer's button counts new scratch files since
  you last looked. The toolbar's files button opens the project's scratch folders, every
  session's together. Also in Ctrl+K.
- Settings → Storage: how much disk Claude Code's sessions take (logs, scratchpads, file
  checkpoints), by project and biggest session first. Clear a session's scratchpad or
  checkpoints, delete it, delete sessions not used in 30 / 90 / 365 days, or clear what's
  left from deleted sessions; each asks first and says what it frees, and pinned or open
  sessions are kept. Filter and sort the sessions, go to one, or open the folder of its log,
  scratchpad or checkpoints. A session's right-click menu shows its size on disk.

### Changed

- The "Starting Claude…" / "Waiting for Claude…" line stays for the whole turn: between
  steps (after thinking, after a tool's result) it says "Working…" with the seconds, so the
  transcript never sits there looking stuck.
- A tool call shows as soon as Claude starts writing it, with its file or command once that
  much is in, instead of only once its whole input arrived (a long `Write` showed nothing).
- The last two sessions you left stay open, with their Claude still running, so switching
  back is instant. Changing the model before the first message restarts the early-started
  Claude on it.
- A session that has used the browser stays open when you switch away, so it keeps its
  browser tab and doesn't ask Edge or Chrome to connect again.
- Setting up the browser on your own Edge or Chrome takes the Playwright extension's token
  (Extensions → Add a server; "Open token page" shows it), so the extension connects without
  asking you each time.
- "Thinking… 4s" keeps counting even when nothing else changes, and no longer repaints the
  window every frame to do it.
- A status footer along the bottom of the window shows what Kynex and the processes it
  started use (CPU and memory, with a breakdown on hover). The usage-limit meters and the
  update pill moved there from the title bar.
- Toasts sit in a corner of the window you pick (Settings → Appearance → Notification
  position; bottom right by default), the same in every view, clear of the title bar, the
  footer and the message box instead of over the conversation.
- The model and effort pickers under the message box are one chip, "Fable 5.1 · max"; effort
  is a section of the model menu.

## [0.0.9] - 2026-10-29

### Added

- Closing the window keeps Kynex running, so turns and background tasks carry on: on
  Windows it goes to the notification area (click the icon to come back; its menu has
  Quit), on macOS the Dock brings it back. Turn it off in Settings → General. Ctrl+Q
  (Cmd+Q) quits. Linux closes as before.
- Keep awake (Settings → General): the computer doesn't idle-sleep while Claude works or
  background tasks run, or, if you pick it, whenever Kynex is open. The screen still
  turns off and locks.
- Sending a message shows "Starting Claude…" / "Waiting for Claude…" with the seconds
  until the first reply comes. Claude starts when you focus the message box or open a
  session, so sending no longer waits for it.
- Notifications (Settings → General, off by default): while Kynex is in the background, an
  OS notification says which session finished or needs your answer; clicking it opens
  that session. Kynex's icon shows a dot while any session needs you (taskbar on
  Windows, Dock on macOS). On Windows, `install.ps1` gives Kynex's shortcuts its app ID,
  and Kynex does it once for shortcuts from an older install; if Kynex is pinned to the
  taskbar from before, pin it again once.
- A running command with a time limit shows how long it has been going, "1m 12s / max 2m",
  counting up once a second; once it's done, how long it took.
- Syntax highlighting in code blocks, the diffs under edits, and the Git view, in every theme
  (Rust, TypeScript / JavaScript, Python, Go, C-family, shell, PowerShell, JSON, TOML, YAML,
  CSS, HTML and SQL).
- Scrollbars on the transcript, sessions list, timeline, settings, menus, prompts and the Git
  view. They stay out of the way: a thin bar that shows while you scroll or point at it.
  Drag one to scroll, or click the track to page.
- File paths in Claude's replies, like `src/app/mod.rs:123`, are links when the file exists:
  click to open it in VS Code at that line (or in the default app). Tool calls on a file
  open it from a button on hover.
- A turn now ends with a quiet rule giving its time and cost, and a chip for each file it
  edited; click one to see that file's changes in the Git view.
- Background tasks can be stopped: each one in the strip over the composer has Stop next
  to Watch.

### Changed

- Code blocks have a header row with the language, Copy and Run, so the buttons no longer
  cover the code. Long lines stay on one line and the block scrolls sideways: drag its
  scrollbar, use Shift+wheel, or drag a selection past its edge to select a whole line.

### Fixed

- Selected text in the transcript is easier to see, and the selection no longer has gaps
  over inline code.
- The "Claude is waiting for you in the browser" banner no longer shows when Claude only
  mentions a login or ends with "let me know when…", or after a background task's turn
  proposed something else. Its Continue message now only says the browser step is done,
  so it can't be read as a yes to another proposal.
- Opening a project or a past session no longer freezes the window. Session titles come
  from the ends of each transcript, read in the background, and a session's history loads
  off the UI thread: its newest turns show at once and older ones follow above them. A
  message sent while it loads waits in the queue.
- Open sessions no longer hold every screenshot in their history in memory. They stay
  in the session log and are read, as small thumbnails, when they scroll into view; the
  viewer reads the full image when one is opened.

## [0.0.8] - 2026-10-28

### Added

- Shortcuts for a new session (Ctrl+N / Cmd+N), the next and previous session in the
  project (Ctrl+PageDown / PageUp; Cmd+Shift+] / [ on macOS), and closing the project
  tab (Ctrl+W / Cmd+W; if Claude is working there, press it twice). All rebindable in
  `keymap.json`.
- A project can have its own model: "This project" at the top of the composer's model
  menu pins one, "Everywhere" goes back to the one for every tab. The chip shows a folder
  when the project's own model applies.
- Sessions can be renamed (Rename in a session's right-click menu, or double-click its
  name above the conversation) and pinned above the date groups (Pin to top). A blank
  name goes back to the generated one.

### Changed

- Only the session you open is named by Claude Haiku, so opening a project no longer
  spends quota naming old sessions. Naming the 10 most recent too is a setting (General
  → Session names).
- On wide windows, tool calls, diffs and their output grow to the right, up to 1040 px,
  lined up with the text, which keeps its readable width. A Transcript width setting
  (Appearance) offers Wide and Full width for big screens.

### Fixed

- Screenshots and other images in tool results no longer flash and disappear when Claude
  takes several in a turn.
- Clicking a menu item, toast or popup no longer also clicks what's underneath it.

## [0.0.7] - 2026-10-28

### Added

- Ungrouped sessions sit under date headers: Today, Yesterday, Previous 7 and 30 days,
  then months and years. Older ones start folded; a click folds or opens a header, and
  it's remembered per project.
- A search button in the sessions panel filters sessions by title.
- Thinking shows how long it took: it counts up while it runs, then reads "Thought for
  6s", and opens to the thinking text when Claude Code shares it.
- The usage meter in the title bar shows Fable's own weekly limit next to the 5-hour and
  weekly ones, once a Fable turn has reported it.

### Changed

- Notifications are one compact stack at the bottom right, above the composer, instead of
  toasts over the top-right controls. They close on their own (errors wait for you), pause
  while you point at them or are away, show three at a time, and several background tasks
  ending in one session merge into one.
- The sessions panel is quieter: rows show just their title (the time is in the tooltip)
  and a lamp only when a session is working, waiting or just finished. Claude settings
  moved to a shield in the toolbar.
- The session header shows the session's name, or its first few words (muted) until the
  name comes, instead of repeating the whole first message; the shown session is named
  first. Its context chip is just the percentage, with the tokens in the tooltip.
- Quieter while Claude works: the "Working…" strip above the composer and the stop square
  in the Stop button are gone; the lamps, Stop's spinner and the running step say it.
- A terminal whose shell exited shrinks to a one-line strip instead of keeping its full
  height; Enter or a click on it restarts the shell at the dock's saved height.
- The theme picker left the title bar: theme, fonts and motion are under Appearance in the
  Kynex menu, and in Settings.

### Fixed

- Scrolling the transcript while Claude runs commands no longer jitters or jumps back near
  the end, and new output is followed again once you scroll back down. A wheel turned over
  a code block scrolls the conversation instead of the code sideways.
- Smoother scrolling and streaming: no frame reads files or searches PATH any more (the
  composer's effort label, task output buttons, the CLI path in Settings), and the timeline
  only goes over the messages that changed instead of the whole session every frame.
- Finished turns no longer say "Thinking…" forever.
- Starting a new session or picking one in the sessions panel puts the cursor in the
  composer, or in the session's waiting prompt, so you can type right away.

## [0.0.6] - 2026-10-28

### Added

- Your Claude usage limits in the title bar: a small meter each for the 5-hour and weekly (7d)
  windows, amber from 80%, and "Limited · 2h 10m" once a limit is hit. The tooltip says when
  they reset. They're account-wide, update with every turn and are kept for the next start.
- An "Update" pill in the title bar while a Kynex or Claude Code update waits, until it's
  installed, even after the toast is closed. It opens About Kynex. It replaces the dot by the
  Kynex menu.
- An Extensions page (Kynex menu, or click the MCP dot in the session header) listing the
  folder's MCP servers with where each is configured (user, local, project, plugin, claude.ai),
  what it runs or connects to, and how it's doing, with a hint when one failed, needs signing in
  or waits for approval. A Plugins tab shows installed plugins and whether they're on.
- Add and remove MCP servers from the Extensions page, without a terminal: a one-click browser
  server for Edge or Chrome (your own profile through the Playwright extension, or a fresh
  browser), or any command or URL for this folder, the repo or every folder. "Check status"
  starts every server to show how it's doing when no session is open.

### Changed

- When Claude finishes a turn, the transcript glides to the end of it, even if you'd scrolled
  up mid-turn.
- Menus, modals, the image viewer, the sessions and terminal panels, the slash-command list and
  a closing prompt animate out as they close, as they did coming in. They take no clicks on the
  way out, and Animations off still removes them at once.
- Hover and selection backgrounds on buttons, menu items, session, commit and file rows fade
  instead of flipping.
- Opening a tool block or result, growing the composer, and folding a timeline turn ease to
  the new height instead of shoving everything below in one frame.

### Fixed

- The transcript no longer jumps back to the start of a reply (or an earlier message) on its
  own while a reply streams or the session's rows are rebuilt.
- Screenshots and images Claude reads show in the transcript even when their tool calls are
  folded into a run ("Ran 2 commands, read 2 files"); they were hidden until you opened it.

## [0.0.5] - 2026-10-27

### Added

- **Settings** (the gear in the title bar, Ctrl+, / Cmd+,), apart from a project's Claude
  settings: the `claude` CLI to use (found automatically, or one you pick, with the version it
  reports), the shell a new terminal opens, theme, fonts and animations, and a shortcut to
  `keymap.json`.
- **Comments on a yes**: Tab on a permission prompt's Yes opens a field in place, and what you
  type goes to Claude with the answer ("yes, but use the staging config"); Esc closes it.
- **Browser and MCP tools in words**: MCP calls read as what they do (`Edge · Click "Sign in"`,
  `Edge · Open https://…`) instead of `mcp__playwright-edge__browser_click {…}`, and a run of
  them folds to `Edge: 14 actions (3 screenshots)`. Their permission prompts ask the same way
  (`Click "Delete repository" in Edge?`) and offer **allow all Edge actions this session**.
- When Claude drives a browser and stops to ask you to log in, pass MFA or accept something, a
  banner above the message box says it's waiting for you, with the latest screenshot and a
  **Continue** button.
- An **MCP** dot in the session header: green when the session's MCP servers connected, amber
  while one connects or needs auth, red when one failed; hover to see each server's status.
- **Image viewer**: click an image in the transcript or an attachment in the message box to see
  it over the window, fitted; zoom with the wheel or + / − about the pointer, drag to pan, 0 to
  fit again and 1 for actual size, Esc or a click beside it to close. Removing an attachment is
  now the × that shows on hover.
- Images Claude gets from tools (a `Read` of a picture, a browser screenshot from an MCP server)
  show as thumbnails under the call instead of as text, and reopened sessions show the images
  you sent instead of "[N image(s)]".
- **Background tasks** (`run_in_background` commands, background agents, Monitors): the ones
  still running show over the message box with how long they've run, and **Watch** streams a
  task's output live in the terminal panel. When one ends, the transcript gets a row with its
  status, summary, run time and an **Output** button, the session lights up and the taskbar
  flashes as when a turn ends, and a toast says so if the session isn't shown (click it to go
  there). Reopened sessions show these rows too.
- **Jump to latest**: a button over the transcript when it's scrolled up, and in the timeline's
  header, glides back to the end and follows new output again.
- Timeline turns fold: a chevron opens or closes a turn's steps, and **Collapse all** /
  **Expand all** in the header does every turn. Until you choose, only the latest turn and the
  one in view are open.
- Scroll the conversation from the keyboard: Page Up / Page Down a page at a time, even while
  typing; Ctrl+Home / Ctrl+End (Cmd on macOS) to the start or the end, which follows new output
  again; and Home / End and ↑ / ↓ when the message box isn't focused. Rebind them with
  `page_up`, `page_down`, `scroll_top` and `scroll_bottom` in `keymap.json`. In the terminal
  these keys still go to the shell.
- A **New group** button in the Sessions header, beside **+**: it adds an empty group with its
  name open for editing; drag sessions into it or move them with the right-click menu.

### Changed

- The Kynex logo has one look, the dark mark, under every theme and in the README.
- Mouse-wheel scrolling glides everywhere, not just in the conversation: the sessions panel,
  timeline, Git view, settings, menus and terminal too. A notch also goes about twice as far,
  like a browser. Touchpads still scroll 1:1, and with animations off a notch moves at once.
- A streaming reply glides down as it grows instead of jumping a line at a time.
- Scrolling and animating a long conversation is lighter: a message's markdown is parsed once
  per change rather than on every frame.

### Fixed

- At 125% or 175% display scaling, the message box's caret and the terminal's cursor no longer
  change width as they move, and terminal lines are evenly spaced.

- macOS: Kynex opened from Finder or the Dock finds a `claude`, `pwsh` or `code` installed with
  Homebrew or npm; it takes PATH from your login shell, as editors do.
- macOS: Cmd+C / Cmd+V copy and paste in the terminal; Ctrl+C and Ctrl+V go to the shell.
- Shortcut hints in tooltips show the keys actually bound: ⌘ on macOS, and your `keymap.json`
  rebinds.
- Enter in an empty commit message no longer stages every change before failing.
- Closing a terminal tab keeps showing the same shell, and focuses it, instead of jumping to
  another; closing a project ends its shells.
- A permission prompt reads as cancelled once Claude stops or drops the request, instead of
  staying open with nothing to answer it.
- When `claude` exits with an error, the reason it gives is shown, not just "claude process exited".
- Session titles and the model list are saved safely: a crash mid-save no longer loses them.
- **Watch** / **Output** find a background task's output when its path contains ". "
  (e.g. a user folder named `J. Doe`).
- Switching away from a session, or changing a project's rules, no longer closes a session
  whose background tasks are still running (which stopped them).
- A reopened session no longer shows the CLI's background-task notices
  (`<task-notification>…`) as messages you sent.
- The transcript follows new output again after you glide back down to the end, instead of
  letting a growing reply run off the bottom.
- The timeline runs the full height of the window beside the transcript, with the message box
  under the transcript only.
- The Git view no longer crashes Kynex on unusual git output: file names with accented or other
  non-ASCII characters in certain places, very short status entries, or huge line counts and
  hunk numbers. Found by the new fuzz tests.

## [0.0.4] - 2026-10-27

### Added

- Queue messages while Claude works, with Claude Code's keys: Enter queues them above the
  composer, and they all go out together when the turn ends, or when you stop it with Esc.
  **Send now** (Ctrl+Enter) stops Claude and sends them right away; ↑ from the first line
  takes them back to edit, and clicking one edits just that one.
- Shift+Tab on a permission prompt allows the action for the rest of the session, as in
  Claude Code.
- More of Claude Code's keys in the message box: ↑ / ↓ go through what you've sent in the
  project, Ctrl+R searches it, Ctrl+S stashes the draft (again on an empty box brings it
  back), Esc Esc clears it, Ctrl+G writes it in your editor (`$VISUAL` / `$EDITOR`, else
  Notepad / TextEdit), Ctrl+J adds a line, and Alt+P opens the model picker. Ctrl+Shift+O
  (Ctrl+O on macOS) opens every tool call in the transcript. All of them can be rebound in
  `keymap.json`.
- Rewind, as in Claude Code: Esc Esc on an empty message box (or `/rewind`) lists what you've
  sent, newest first; pick one to go back to just before it. Restore the conversation, the
  files Claude changed since, or both; the message comes back into the box to edit and send
  again. Sessions now keep file checkpoints so their files can be restored. Rebind it with
  `rewind` in `keymap.json`.
- Each project has a colour, so you can tell at a glance which one you're in: it tints the title
  bar (with a line of it along the bottom), colours the project's tab icon, edges the message
  box, and names the project on a new conversation. It's picked from the folder automatically;
  choose another or turn it off by right-clicking the project's tab, or under Claude settings →
  Appearance.
- The branch chips above a conversation show what's changed there (`3 files +42 −7`) and how
  far the branch is ahead of / behind its upstream, refreshed as each tool call and turn ends
  and when you come back to Kynex. Clicking one opens that worktree's Git view in a modal over
  the conversation, with **Open as tab** to keep it.
- Things move instead of popping in: menus, modals, tooltips, the slash-command popup and
  prompts fade and settle into place, the sessions panel slides open, and switching sessions
  or to the Git view fades the new one in. The mouse wheel scrolls the conversation smoothly
  (touchpads stay 1:1), and sending a message glides down to the end. Short and time-based, so
  it looks the same at 60 and 240 Hz. Follows the system's "reduce motion" setting, or pick
  Animations on / off in the Appearance menu.
- A timeline beside the conversation (Ctrl+Shift+T, or the button in the toolbar): each message
  you sent, with its recap and the steps worth finding again — files edited, commands run,
  agents, plans, prompts and errors. Click one to glide there; the part you're reading is
  marked as you scroll, Alt+↑ / Alt+↓ go to the previous / next message, and **Rewind to
  here** on a message opens rewind on it.

### Changed

- The slash-command popup is full on the first `/`, right after a restart too: each project's
  list is saved, and sessions refresh it as they start instead of Kynex running an extra
  `claude` process (and again every minute). The model picker's list is saved the same way.
- A quieter transcript: each tool result folds into its call (open the call to see it, and a
  failed call is marked), edits no longer echo "updated successfully", and a run of tool calls
  collapses to one summary row, e.g. "Edited app.rs ×3, read 2 files  +22 −6". While Claude
  works, the latest call shows under it.
- Prompts work like Claude Code's: a cursor over numbered choices instead of outlined rows.
  Several questions get a tab each (←→ or Tab) and a Submit tab that sums up the answers;
  picking an answer moves on by itself, multi-select has checkboxes (Space toggles), and
  "Type something" / "No, and tell Claude what to do differently" open their field in place.
- Releases are gated: the Release workflow publishes only if the tag is on `main`, CI passes
  on every OS for the tagged commit, and cargo-deny finds no advisories at release time.

### Fixed

- Restart after an update opens the new version on Windows instead of just closing Kynex.
- Question prompts show which option you picked: its row is highlighted, with a check mark
  for single-choice questions and a ticked box for multi-select.
- The Code / Git switch no longer jumps sideways when you change views: the sessions panel
  stays in the Git view, and picking a session there goes back to the conversation.

## [0.0.3] - 2026-10-27

### Added

- Slash commands in the composer: typing `/` lists the session's commands (skills, plugin and
  project commands, built-ins) to pick with the keyboard. `/clear`, `/model`, `/effort` and
  `/resume` run in Kynex; commands show as a chip in the transcript.
- Session groups and an archive in the sessions panel: group sessions from their right-click
  menu or by dragging, collapse and rename groups, and archive sessions without deleting them.
- Check for Claude Code updates on demand, from the Kynex menu or the About modal, even a
  version you skipped; failed checks are shown, and the installed version can be copied.
- Tool calls with a time limit show it, e.g. "max 2m".
- The Kynex mark is lit and comes alive while Claude works.
- Security checks on every change and weekly: cargo-deny (RustSec advisories, licenses, sources),
  CodeQL, zizmor for the workflows, and OpenSSF Scorecard.
- Build provenance attestations for release archives.
- Contributing guide, security policy, code of conduct, and this changelog.

### Changed

- Licensed under GPL-3.0-or-later.

### Fixed

- Each session keeps its own unsent message; switching sessions no longer carries the draft
  along, and drafts survive a restart.
- Text on macOS: 0.0.2 drew its window but no glyphs, because gpui only installs a text
  system when its `font-kit` feature is enabled. Tab labels, the setup card and button
  captions are visible again.

## [0.0.2] - 2026-10-26

### Added

- Show how full the context is, and compact it in one click.
- `knx` command on Windows; `install.sh` for macOS and Linux.
- Kynex updates move out of the chat: a toast, a Kynex menu on the logo, and an About modal.

### Changed

- Child processes end with Kynex (a job object on Windows, `PR_SET_PDEATHSIG` on Linux).

## [0.0.1] - 2026-10-26

First public version.

### Added

- Claude Code sessions per project, driven over the CLI's stream-json protocol: streaming
  transcripts, tool calls, edits as diffs, selectable text, turn recaps and unread markers.
- Permission, plan and question prompts docked in the composer; permission mode, effort and
  extra directories per project.
- Git view: stage and commit, diffs, history, branches, fetch / pull / push, worktrees.
- Built-in terminal under the conversation, with play buttons on suggested shell commands.
- Install, sign in to and update Claude Code from inside Kynex.
- Self-update from GitHub releases; one-line Windows installer.
- Kynex brand: Instrument · Petrol themes, bundled fonts, app icon.
- Release workflow building Windows, macOS and Linux archives with third-party licenses.

[Unreleased]: https://github.com/mrbergeron83/kynex/compare/v0.0.56...HEAD
[0.0.56]: https://github.com/mrbergeron83/kynex/compare/v0.0.55...v0.0.56
[0.0.55]: https://github.com/mrbergeron83/kynex/compare/v0.0.54...v0.0.55
[0.0.54]: https://github.com/mrbergeron83/kynex/compare/v0.0.53...v0.0.54
[0.0.53]: https://github.com/mrbergeron83/kynex/compare/v0.0.52...v0.0.53
[0.0.52]: https://github.com/mrbergeron83/kynex/compare/v0.0.51...v0.0.52
[0.0.51]: https://github.com/mrbergeron83/kynex/compare/v0.0.50...v0.0.51
[0.0.50]: https://github.com/mrbergeron83/kynex/compare/v0.0.49...v0.0.50
[0.0.49]: https://github.com/mrbergeron83/kynex/compare/v0.0.48...v0.0.49
[0.0.48]: https://github.com/mrbergeron83/kynex/compare/v0.0.47...v0.0.48
[0.0.47]: https://github.com/mrbergeron83/kynex/compare/v0.0.46...v0.0.47
[0.0.46]: https://github.com/mrbergeron83/kynex/compare/v0.0.45...v0.0.46
[0.0.45]: https://github.com/mrbergeron83/kynex/compare/v0.0.44...v0.0.45
[0.0.44]: https://github.com/mrbergeron83/kynex/compare/v0.0.43...v0.0.44
[0.0.43]: https://github.com/mrbergeron83/kynex/compare/v0.0.42...v0.0.43
[0.0.42]: https://github.com/mrbergeron83/kynex/compare/v0.0.41...v0.0.42
[0.0.41]: https://github.com/mrbergeron83/kynex/compare/v0.0.40...v0.0.41
[0.0.40]: https://github.com/mrbergeron83/kynex/compare/v0.0.39...v0.0.40
[0.0.39]: https://github.com/mrbergeron83/kynex/compare/v0.0.38...v0.0.39
[0.0.38]: https://github.com/mrbergeron83/kynex/compare/v0.0.37...v0.0.38
[0.0.37]: https://github.com/mrbergeron83/kynex/compare/v0.0.36...v0.0.37
[0.0.36]: https://github.com/mrbergeron83/kynex/compare/v0.0.35...v0.0.36
[0.0.35]: https://github.com/mrbergeron83/kynex/compare/v0.0.34...v0.0.35
[0.0.34]: https://github.com/mrbergeron83/kynex/compare/v0.0.33...v0.0.34
[0.0.33]: https://github.com/mrbergeron83/kynex/compare/v0.0.32...v0.0.33
[0.0.32]: https://github.com/mrbergeron83/kynex/compare/v0.0.31...v0.0.32
[0.0.31]: https://github.com/mrbergeron83/kynex/compare/v0.0.30...v0.0.31
[0.0.30]: https://github.com/mrbergeron83/kynex/compare/v0.0.29...v0.0.30
[0.0.29]: https://github.com/mrbergeron83/kynex/compare/v0.0.28...v0.0.29
[0.0.28]: https://github.com/mrbergeron83/kynex/compare/v0.0.27...v0.0.28
[0.0.27]: https://github.com/mrbergeron83/kynex/compare/v0.0.26...v0.0.27
[0.0.26]: https://github.com/mrbergeron83/kynex/compare/v0.0.25...v0.0.26
[0.0.25]: https://github.com/mrbergeron83/kynex/compare/v0.0.24...v0.0.25
[0.0.24]: https://github.com/mrbergeron83/kynex/compare/v0.0.23...v0.0.24
[0.0.23]: https://github.com/mrbergeron83/kynex/compare/v0.0.22...v0.0.23
[0.0.22]: https://github.com/mrbergeron83/kynex/compare/v0.0.21...v0.0.22
[0.0.21]: https://github.com/mrbergeron83/kynex/compare/v0.0.20...v0.0.21
[0.0.20]: https://github.com/mrbergeron83/kynex/compare/v0.0.19...v0.0.20
[0.0.19]: https://github.com/mrbergeron83/kynex/compare/v0.0.18...v0.0.19
[0.0.18]: https://github.com/mrbergeron83/kynex/compare/v0.0.17...v0.0.18
[0.0.17]: https://github.com/mrbergeron83/kynex/compare/v0.0.16...v0.0.17
[0.0.16]: https://github.com/mrbergeron83/kynex/compare/v0.0.15...v0.0.16
[0.0.15]: https://github.com/mrbergeron83/kynex/compare/v0.0.14...v0.0.15
[0.0.14]: https://github.com/mrbergeron83/kynex/compare/v0.0.13...v0.0.14
[0.0.13]: https://github.com/mrbergeron83/kynex/compare/v0.0.12...v0.0.13
[0.0.12]: https://github.com/mrbergeron83/kynex/compare/v0.0.11...v0.0.12
[0.0.11]: https://github.com/mrbergeron83/kynex/compare/v0.0.10...v0.0.11
[0.0.10]: https://github.com/mrbergeron83/kynex/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/mrbergeron83/kynex/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/mrbergeron83/kynex/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/mrbergeron83/kynex/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/mrbergeron83/kynex/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/mrbergeron83/kynex/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/mrbergeron83/kynex/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/mrbergeron83/kynex/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/mrbergeron83/kynex/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/mrbergeron83/kynex/releases/tag/v0.0.1

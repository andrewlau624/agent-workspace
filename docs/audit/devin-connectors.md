# Connectors: how the reference does them, and the build spec for this app

Date: 2026-12-07. Scope: a design and product audit ending in a build spec. No product code was changed to write it.

This extends `docs/audit/devin-adoption.md` (the approved spec). It replaces that document's Connectors wireframe in §2.3 and widens WS5; everything else there stands. "The reference" means Devin's desktop UI and docs. Its name, logo and artwork never appear in our UI.

How this was checked:

- The seven owner screenshots `docs/design-refs/devin/7.png` to `13.png` were read again, this time for connectors only.
- `https://devin.ai` was rendered in headless Chrome at 1440 wide and at 3x for crops. The hero mock-ups on that page are live HTML, so sizes below marked "DOM" were read from the page's markup, not estimated from pixels.
- `https://docs.devin.ai/llms.txt` and its three English indexes were fetched, then 42 `.md` pages. Eleven docs screenshots were downloaded; nine were read.
- Comparable tools were checked by a delegate from public help pages (text only, no screenshots). One of its claims was re-checked here (the Cursor docs redirect).
- This repo: `devin-adoption.md`, `docs/audit/memory.md`, the connectors contract on branch `worktree-agent-a5adf36bc0517ce23` (`app/WIRING.md`, "Profiles, connectors, children"), `app/src/types.ts`, `app/src/api.ts`, and the Agent SDK types in `sidecar/claude/node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts`.

Not seen, stated once: the logged-in app. Nothing below describes the real Customize → MCPs page, a plugin details sheet, a Bot's Connections page, the MCP card inside a cloud session, the trigger picker or the automation editor's Connections section from sight. Those are described from the docs' words only, and are marked "docs text". Pages on API keys and service users were not read (not relevant to a local one-person tool). Teams, GitLab, Jira, Pylon and Incident.io were skimmed by search, not read in full.

URL shorthand: `D/` is `https://docs.devin.ai/`. `RN` is `D/release-notes/2026.md`; items are cited by their heading or first words.

---

## (a) Reference inventory

Scratch folder: `/private/tmp/claude-501/s/518373981225/scratchpad/devin-connectors/` (called `S/` below; it is temporary).

### Owner screenshots

| Image | What it shows about connectors |
|---|---|
| `docs/design-refs/devin/7.png`, `8.png` | Session breadcrumb: agent avatar and name, chevron, child-tree glyph, title, size tag "XL", then a stack of four 16 px round marks: Slack, Linear, a clock, a purple PR glyph. A PR card with "View PR". The PR panel |
| `docs/design-refs/devin/10.png` | Three things: a session list with counted PR and branch glyphs and a clock; a Slack thread where a person mentions the agent and it answers in the thread; an event message from PagerDuty (green square mark, name, time, severity text), a rule, then the agent's reply, a folded "Worked for 1 min +13 −1" line and a PR card |
| `docs/design-refs/devin/11.png` | Three repo cards (host mark, owner, repo, "Synced just now" / "12s ago") joined by lines into the wiki below |
| `docs/design-refs/devin/12.png` | A user message whose avatar (a letter in a circle) carries a small Slack badge at its bottom-right corner; PR card with "View pull request" |
| `docs/design-refs/devin/13.png` | Trigger builder: a clock row "[Every day] at [9:00am]", then a Linear row "[Issue] in team [engineering]" with an elbow line to "and [status] [is] [todo]"; an Action box |
| `docs/design-refs/devin/9.png` | Test recording. Nothing about connectors |

### Captured here

| Path | Source URL | What it shows |
|---|---|---|
| `S/shots/landing.png`, `landing-1.png` … `landing-4.png` | `https://devin.ai` | Full page at 1440 and four tiles |
| `S/shots/landing-hero-3x.png` | `https://devin.ai` | Hero at 3x |
| `S/shots/crop-breadcrumb-connectors.png` | `https://devin.ai` | The breadcrumb mark stack at 3x |
| `S/landing.html` | `https://devin.ai` | Page markup, source of the DOM sizes |
| `S/img/devin-tools.png` | `D/integrations/overview.md` | A logo wall (marketing art, not UI) |
| `S/img/slackconnect.png` | `D/integrations/slack.md` | Integration page before connecting: mark and name, one grey line, a bordered card "Connection / Integrate … with Slack" with a dark "Connect ↗" button |
| `S/img/slackuser.png` | `D/integrations/slack.md` | Same page after connecting: workspace name, connected date, a "Manage ▾" menu, and a grey footer strip "Slack is connected. Link your user profile" with a dark button |
| `S/img/GitHub-Connected.png` | `D/integrations/gh.md` | "GitHub Connections" card: account, host, "Add connection ↗", "Add repos", "Disconnect" |
| `S/img/Connect-Bitbucket-Cloud.png` | `D/integrations/bitbucket.md` | Header card (mark, name, one line, "Connect ▾" with two variants) and an "Overview" card with a Documentation link |
| `S/img/snyk.png` | `D/work-with-devin/mcp.md` | A custom server form: "Enabled" switch, "Delete configuration", Secrets list, Command, Arguments (one field per argument), Environment variables as name and `$SECRET` pairs |
| `S/img/devin-local-mcp-permissions.png` | `D/desktop/devin-local/permissions.md` | Tool approval menu: allow once, allow this tool for the session, always allow this tool, allow all of the server's tools for the session, always allow the server |
| `S/img/Org-Repositories-List.png`, `Index-In-Progress.png` | `D/onboard-devin/index-repo.md` | Repo list with search, a refresh icon and "Add"; each row is repo, owner, and a right-aligned state: "✓ 2 branches indexed" or a spinner and "Indexing…" |
| `S/img/Add-GitHub-Connection.png`, `secrets1.png` | `D/integrations/gh.md`, `D/product-guides/secrets.md` | Downloaded, not read |
| `S/md/*.md` | the 42 pages | Page text |

---

## (b) How connectors act in the reference

### Three kinds of connection

The reference separates them, and the split matters for us (`D/integrations/overview.md`):

| Kind | What it is for | Where it is set up |
|---|---|---|
| Native integration (GitHub, GitLab, Bitbucket, Slack, Teams, Jira, Linear, PagerDuty, Incident.io, Pylon) | Repo access, and starting work from the other tool | Settings → Connections, one page each |
| Plugin or MCP server (Sentry, Datadog, Notion, Confluence, databases, "hundreds" more) | Tools the agent can call during a session | Customize → Plugins and Customize → MCPs |
| Secret | Keys for command-line tools | Secrets page |

The lesson: "can start work" and "can be called as a tool" are different properties of a connection. Linear has both; Sentry has only the second.

### Lifecycle

**1. Discover.**
- Customize has tabs Plugins, Skills, MCPs, Hooks, Rules (and Memory). The Plugins tab lists what is installed, grouped by scope, with the Marketplace list underneath and search (`D/product-guides/plugins.md`).
- The MCPs tab lists installed servers under "Installed" above "Available", as plugin-style rows, with search in the header (RN, "In Settings > Customize > MCPs, the MCP catalog now uses plugin-style rows").
- A menu in the page title picks the scope: Myself, the organization, Enterprise. Each scope shows what actually applies there (`D/product-guides/plugins.md`).
- The desktop app's local agent has the same page with an "Install MCPs for" selector, for example "This computer": that list shows the servers the local agent loads for the open folders, each with an on/off toggle, a link to its config file and a refresh; "Available" lists registry servers with "Install" (`D/desktop/devin-local/customizations.md`).
- The marketplace hides servers that a native integration already covers, such as Slack and Linear (RN, "Marketplace hides MCPs replaced by native integrations").
- Suggestions come from context: the automation editor's Connections section "shows which MCP servers are recommended and their connection status" for the chosen template (`D/product-guides/automations.md`).

**2. Connect and authorise.**
- Installing and authorising are two steps, and the docs repeat it: "Plugin installation alone does not authorize access to the external service" (`D/work-with-devin/mcp.md`).
- After install a toast offers "Connect MCP". A server that needs a key opens a Connect sheet with its secrets ready to fill; an OAuth server opens the provider's flow in the browser and the app waits for the callback; a server that needs neither is ready at once (`D/product-guides/plugins.md`).
- A first install shows a security notice: the plugin's rules, hooks and skills will run and its servers reach outside data (`D/product-guides/plugins.md`).
- Native integrations: a "Connect" button, a redirect to the provider to review permissions and pick repos or teams, then back to the settings page, which confirms it (`D/integrations/gh.md`, `D/integrations/linear.md`). Slack adds a second, per-person step, "Link user profile" (`D/integrations/slack.md`).
- Custom server: "+ → New MCP", then name, short description, transport (STDIO, SSE, HTTP), then command, arguments and environment variables, or URL and headers. HTTP is recommended over SSE. Verify with "Test tools" (remote servers only: it connects and lists tools) or "Use MCP" (starts a session that exercises it; the only way for STDIO) (`D/work-with-devin/mcp.md`).
- The CLI equivalent is `devin mcp add | list | get | remove | login | logout | enable | disable` with scopes local, project and user (`D/cli/extensibility/mcp/configuration.md`). This is nearly the same shape as `claude mcp`.

**3. Scope and permissions.**
- Scope is where it is installed: personal, organization, enterprise; locally: project, local override, user (`D/product-guides/plugins.md`, `D/desktop/devin-local/customizations.md`). Rows say which level a server is installed at (RN, "plugins and MCPs that come from your organization or enterprise now say which level").
- An "Access" setting on an OAuth server decides whether one sign-in is shared or each person signs in, with a warning to use a service account when shared (`D/work-with-devin/mcp.md`).
- Per-tool permission: "Set each MCP tool to Allow, Needs approval or Block from Customize" (RN, "MCP tool permissions").
- In a session, an approval card names the tool and offers allow once, allow for this session, and always allow, for the tool or for the whole server; the resolved row reads "Always allowed" with a "Change" link (RN, "Allow an MCP tool for the whole session"; `D/desktop/devin-local/customizations.md`; `S/img/devin-local-mcp-permissions.png`).
- Provider-side scopes are listed as a table of permission, description and rationale (Slack: `D/integrations/slack.md`, "Permissions Details").
- Per-agent: a Bot has its own connection set. An organization-wide server can be turned off for one Bot from the connection's menu; the installation and other sign-ins stay, and "the Bot's sessions, including ones that are running, stop using that server" (`D/work-with-devin/bots/connections.md`).

**4. Health and re-auth.**
- Vocabulary on a Bot's connections: "Sign-in required", "Sign-in expired", "Not working", "Off for" this Bot (`D/work-with-devin/bots/connections.md`).
- Local: when stored OAuth credentials expire the server shows "Needs authentication" in the installed list, on the Available card and on the detail page, with an "Authenticate" button that clears credentials and reruns the browser flow (`D/desktop/devin-local/customizations.md`).
- A signed-in but switched-off server reads "Disabled" with no green dot and is left out of "N connected" summaries (RN, "Switched-off MCP installations show as Disabled"). So: a green dot means connected, and summaries count connected servers.
- A 401 from an OAuth server during a tool call starts the sign-in flow instead of failing the call (RN, "MCP sign-in prompts after authorization failures").
- Failed setup says what failed: the token endpoint, HTTP status and error code (RN, "When an MCP's OAuth client-credentials token request fails"). "Test tools" maps failures to four plain messages: URL unreachable, credentials, timeout, validation failed (`D/work-with-devin/mcp.md`).
- A connection shows which account it is signed in as (RN, "MCP connections signed in with a Google account show the address").
- Native: the PagerDuty page shows the webhook subscription's status with "Retry webhook setup"; Linear shows a "Label sync permissions required" warning (`D/integrations/pagerduty.md`, `D/integrations/linear.md`).

**5. Use inside a session.**
- Changes apply to the next session; "Running sessions keep what they loaded at start" (`D/product-guides/plugins.md`). The one exception is the Bot off-switch above.
- The breadcrumb shows a stack of small marks beside the title (owner screenshots 7 and 8). From the landing page markup the four are a Slack mark, a Linear mark, a clock and a PR glyph, so the stack is "what this session is tied to" (sources, a schedule, a PR), not only "tools it may call". How the real app decides which marks appear was not seen.
- "MCP cards in the session" exist (RN, same Google-account item) and show the signed-in account. Their look was not seen.
- Slack has a per-session toggle in the composer: "The icon is colored when synced and greyed out when not" (`D/integrations/slack.md`). That is the only documented case of a connector mark changing state inside a session.
- Automations can grant extra Slack channels to their sessions in a "Slack tools" section (`D/product-guides/automations.md`).
- Per-playbook tool selection: the playbooks page says nothing about connectors or tools (`D/product-guides/creating-playbooks.md`, searched). Selection is per scope and per Bot, not per playbook.

**6. Provenance.**
- A message that arrived through Slack carries a Slack badge on the sender's avatar (owner screenshot 12; DOM below).
- An alert that started the work is shown as the first message, from the source itself: source mark as avatar, source name, time, text; then a rule; then the agent's reply (owner screenshot 10).
- In multi-person sessions each message shows the participant's name (`D/desktop/devin.md`).
- The automation's Events tab lists invocations with time, succeeded or skipped, a link to the session, and the error (`D/product-guides/automations.md`).
- Results go back to the source: the final answer is posted in the Teams thread or as a Jira comment (`D/product-guides/automations.md`, `D/integrations/jira.md`).

**7. Triggers that start work.**
- Sources: Slack, Teams, GitHub, GitLab, Linear, Jira, Pylon, Incident.io, PagerDuty, Schedule, Webhook. "Non-schedule sources appear in the trigger picker once the corresponding integration is connected" (`D/product-guides/automations.md`).
- Several triggers on one automation act as OR. Conditions narrow a trigger. A GitHub trigger must name a repo; a Linear trigger must name a team.
- A preflight check runs between the match and the action: an LLM filter (one event at a time, no memory) or a script with saved state. The docs are explicit that "Is there anything new since last time?" needs saved state, and that on a schedule only the script can skip a run with nothing new (`D/product-guides/automations.md`, "Preflight checks").
- Safeguards: spend limit per session, rate limit (default 50 runs an hour), queueing with a concurrency cap, a network policy, and a trigger policy that locks a source in the picker with the tooltip "Blocked by a trigger policy" (`D/product-guides/automations.md`).
- All event triggers arrive by webhook from the provider to the reference's servers (for example one account-wide PagerDuty webhook subscription, `D/integrations/pagerduty.md`). None of them poll.

**8. Disconnect.**
- A server that a plugin declares offers "Disconnect MCP", with a tooltip and dialog explaining it "only drops saved credentials and settings while the entry stays listed" (RN). Standalone servers offer both Disconnect and Uninstall, each with a short explanation (RN, "Multiple installations per MCP in Customize").
- GitHub: "Disconnect" on the connection row; unlinking a user revokes the OAuth token with GitHub (`D/integrations/gh.md`). PagerDuty: disconnecting deletes the webhook subscription and leaves the app registration (`D/integrations/pagerduty.md`).
- The pattern: say exactly what is removed and what stays.

---

## (c) How connectors look in the reference

Tokens are from `devin-adoption.md` §1. "DOM" means read from `S/landing.html`.

**Directory.** A list, not a logo grid: plugin-style rows, "Installed" above "Available", search in the header, a scope menu in the title (docs text; not seen). The integration pages in the docs screenshots confirm the row-and-card style: mark 28 to 40, name at title weight, one grey line, one button at the right.

**Integration row / card** (`S/img/slackconnect.png`, `Connect-Bitbucket-Cloud.png`, `GitHub-Connected.png`).
- Bordered card, about 12 radius, 16 to 24 padding, `--raised` on `--chrome`.
- Left: label at `--text-lg` medium ("Connection"), second line at `--text-md` `--ink-3` (what it does, or the account once connected).
- Right: one primary button in `--button` with an up-right arrow when it leaves the app ("Connect ↗"). After connecting it becomes a quiet "Manage ▾" menu, or two quiet buttons ("Add repos", "Disconnect").
- A grey footer strip joined to the card carries the one next step ("Slack is connected. Link your user profile" plus a dark button).

**Status marks.** Green dot for connected; no dot and the word "Disabled" when off; words for the problem states ("Sign-in required", "Sign-in expired", "Not working", "Needs authentication"). Repo rows use a check and a phrase ("✓ 2 branches indexed") or a small spinner and "Indexing…", right-aligned in `--ink-3`.

**Detail.** A "details sheet" opened by clicking a row, holding: what it contains (skills, servers, hooks), its source and version, which scopes it is installed in, its permissions, and actions (connect, uninstall) (`D/product-guides/plugins.md`; not seen). The custom server form (`S/img/snyk.png`) stacks: an "Enabled" switch with "Delete configuration", Secrets, Command, Arguments one per field, Environment variables as pairs.

**Breadcrumb mark stack** (DOM).
- Marks 16 × 16, each in a round holder with 1 px padding in the page background, so overlapping marks get a 1 px ring.
- Overlap 4 (`-mr-1`), z-order descending left to right, 4 px side padding, after the size tag.
- No count and no "+n" in the mock-up; four marks shown.

**Source badge on an avatar** (DOM, owner screenshot 12).
- Avatar 28, round, 1 px border, a letter at 12.
- Badge: a 10 px mark inside a round holder with 2 px padding (14 overall) in the elevated surface colour, offset 2 px beyond the avatar's bottom-right corner, with a 1 px soft shadow.

**Event message** (owner screenshot 10). Source mark as a 28 avatar with 6 radius, source name medium, time in `--ink-3`, body with a bold severity lead and a linked service name; then a 1.5 px rule; then the agent's message in its usual form.

**Trigger row and chips** (DOM, owner screenshot 13).
- Row: `--raised`, 10 radius, 4 padding outside and 6 × 10 inside, soft level-1 shadow. Leading 16 mark in a 24-tall line.
- Chip: 4 radius, 5 horizontal and 2 vertical padding, medium weight, accent text on an accent tint (`--run` on `--run-tint`). Plain words between chips are ink.
- Condition: a second 24-tall line under the first, joined by a 16 × 28 elbow drawn under the mark; it begins with "and".
- The adoption spec already has these as "Trigger chip" and "Trigger row" with slightly rounder values (6 and 12). Keep the adoption spec's values; the difference is within its own tolerance.

**Repo source card** (owner screenshot 11). Already specified in the adoption spec as "Wiki source card". For connectors the useful part is the third line: a freshness phrase ("Synced just now", "12s ago").

---

## Comparable tools, briefly

Fetched from public pages as text by a delegate on 2026-12-07; layout claims are from page text. Ideas kept are marked ►.

| Tool | Fact | URL |
|---|---|---|
| Claude apps | Directory has search, category and type filters, and sort; card is name, a "verified" badge, one line, an add button | `https://claude.com/marketplace/connectors-plugins` |
| | Detail page: metadata rows (categories, maker, sign-in required, added, URL), prose, a flat tool list, a trust warning | `https://claude.com/marketplace/connectors/asana` |
| | ► Custom connector: name and URL, then "review auto-detected auth", then "Sign in now / Sign in when needed / No sign in", plus fixed request headers | `https://support.claude.com/en/articles/11176164` |
| | ► Per chat: "+" → Connectors, a toggle per service; a per-conversation "Tool access" mode (Auto, Always available, On demand) | `https://support.claude.com/en/articles/13730515` |
| | ► Per tool: a Permissions tab; tools grouped read-only versus write/delete, each "Always allow / Needs approval / Blocked" | `https://support.claude.com/en/articles/13345190` |
| Claude Code | `claude mcp add | add-json | list | get | remove | login | logout | reset-project-choices`; scopes local (default), project (`.mcp.json`), user | `https://code.claude.com/docs/en/mcp.md` |
| | ► Status words from the CLI: Connected, Needs authentication, Failed to connect (with an `Issue:` line), Pending approval, Rejected, Disabled for this project, and "cached … · connects on first use · 5 tools" | same |
| | ► `/mcp` panel: tool count per server, flags zero-tool servers, per-server Disable, Reconnect, Clear authentication; warns when one name exists in two scopes | same |
| | Disable without removing is stored per project as `disabledMcpServers` in `~/.claude.json`; `.mcp.json` approval is separate (`enabledMcpjsonServers`, `disabledMcpjsonServers`, `enableAllProjectMcpServers`) | `https://code.claude.com/docs/en/settings-reference.md` |
| | Tool names are `mcp__<server>__<tool>`; `mcp__<server>` covers a whole server in permission rules | `https://code.claude.com/docs/en/permissions.md` |
| | `--mcp-config`, `--strict-mcp-config` (load only those) | `https://code.claude.com/docs/en/cli-reference.md` |
| | Tool search is on by default: "only tool names and server instructions load at session start"; per-server `"alwaysLoad"` | `https://code.claude.com/docs/en/costs.md` |
| Cursor | `cursor.com/docs/context/mcp` now answers 308 to `https://docs.grok.com/build/agents-window/mcp` (re-checked here). One Customize page for plugins, skills, MCPs, rules, hooks; a per-server toggle ("Disabled servers won't load or appear in chat"); project and global `mcp.json`; ► an install deeplink; ► "MCP Logs". Status dot colours, per-tool switches and a tool limit were not found on the current pages | that URL and `…/customize-cursor`, `…/mcp/install-links` |
| ChatGPT | Apps inside Plugins: install, connect, review permissions, provider sign-in; per chat with `@` or "+"; custom MCP by HTTPS endpoint with a risk warning, then "review the discovered tools"; ► admin "Refresh" to detect new or changed tools | `https://help.openai.com/en/articles/11487775`, `…/12584461` |
| Linear | Directory by category sections of about six cards with "Browse all"; card is name, "By maker", one sentence. Detail: headline, three highlights, Overview, Configure | `https://linear.app/integrations`, `https://linear.app/integrations/github` |
| Raycast | Store with search and Featured; detail has tabs Overview, Commands, Version History and an install count | `https://www.raycast.com/store`, `https://www.raycast.com/linear/linear` |

What this adds to the reference for a local tool: the CLI's own status words (use them, do not invent a second vocabulary); a tool list grouped by read versus write; an off switch that is not removal; a name-in-two-scopes warning; "tools changed since you last looked".

---

## (d) The design for this app

### Ground rules

1. **The Claude CLI owns connector state.** Add, remove, sign in and sign out run `claude mcp …`. The app writes no config file. New connectors are project scope unless the owner picks "Everywhere". (Owner decisions; adoption spec open decision 3.)
2. **Conservative autonomy.** Nothing here adds, signs in, or switches on a connector by itself. A feature that needs one shows a preflight card and waits.
3. **Marks, not logos.** The repo has no licensed icon set: `app/package.json` has no icon library, `app/src/components/glyphs.tsx` is hand-drawn glyphs, and the only image assets are the app's own icons under `app/src-tauri/icons`. So every connector gets a text-initial mark (spec below). No third-party logo is drawn or bundled.
4. **Service names are plain text.** "GitHub", "Linear" and so on appear as words, because that is what the connector is called. The app's and the reference's names do not appear.
5. **One vocabulary.** The words are "connector" (the thing), "tool" (what it exposes), "Everywhere / This project" (scope), "sign in". "MCP server" appears once, in the custom form's helper line and in the detail's Address row tooltip.

### What a connector is here

| Kind | Example | How it runs | Can start work | Local cost |
|---|---|---|---|---|
| CLI connector | GitHub through `gh` | No server; the agent and the app call `gh` | Yes, by polling `gh` (already built) | None |
| Remote connector | Linear, Sentry, Notion, Slack, Figma (HTTP) | The `claude` process dials a URL | Only through a scheduled check (below) | No local process |
| Local connector | Playwright, Context7 (stdio) | Each live session starts its own copy | No | About 93 MB a session each, measured (`docs/audit/memory.md`: 44 for the `npm exec` wrapper plus 49 for the server) |

The owner's "~90 MB per MCP server per live session" is the local kind. Remote connectors do not start a local process, so the memory figure applies to stdio servers only. The UI must say which is which, or the number will mislead.

### Connector mark

- A rounded square: 6 radius at 20 and above, 4 radius at 16 and below.
- Fill: one of the eight profile-avatar tints, chosen by a stable hash of the connector name. Text: `--ink` at 70%.
- Content: one letter at 16 and below, two at 20 and above (first letter capital, second lower: "Li", "Se", "Gh", "Pw"). `--w-semibold`, size is 60% of the box.
- Sizes: 16 (breadcrumb, step lines), 20 (rows, trigger rows), 28 (event message avatar), 36 (detail header).
- States: **available** is the mark at 45% opacity; **used** is full opacity; **in flight** adds a 1.5 px `--run` ring that fades over 1.2 s (no animation under reduced motion: the ring stays while the call runs); **problem** adds a 6 px dot at the top-right, `--needs` for sign-in and `--danger` for failed; **off** is the mark at 45% with a diagonal 1 px `--ink-3` stroke.
- One file, next to the glyphs, so every surface shares it.

### Status vocabulary

One mapping from `Connector.health` (existing contract) to what is drawn. The second line of a row shows `status_text` (the CLI's own words) only for the failed state.

| `health` | Mark | Words | Action offered |
|---|---|---|---|
| `connected` | 6 px `--ok` dot | "Connected" (the word is dropped in rows; the dot is enough) | none |
| `needs_auth` | 6 px `--needs` dot | "Needs sign-in" | "Sign in" |
| `failed` | 6 px `--danger` dot | "Not working" and the CLI's reason | "Try again" (refetch), "Details" |
| `pending` | step-pending dashed ring, `--ink-3` | "Waiting for your approval" | "How to approve" (a terminal step) |
| `not_checked` | 4 px hollow ring | "Not checked: this folder is not trusted yet" | "Open in terminal" |
| `disabled` | no dot | "Off" | "Turn on" where the app can |
| `unknown` | no dot | "Unknown" | "Check again" |
| scope `other` | small lock glyph | "Managed outside this app" | none; row is read-only |

GitHub uses `GithubConnector`: installed and authenticated is connected; installed and not authenticated is "Needs sign-in" with `gh auth login`; not installed is "Not installed" with the install hint.

### 1. Connectors screen

More → Connectors. Main column, one heading. The scope menu in the title is the reference's "Myself / organization" menu turned into ours: **Everywhere** (runs the CLI in the cockpit home, shows user-scope connectors) or a project name (runs in that project's folder, shows its project and local connectors as well). It sets `cwd` for every call on the page. Opened from a project, it starts on that project.

Sections:

- **Memory line**, directly under the heading, one sentence, `--text-sm` `--ink-3`: "2 local connectors start with every session: about 190 MB each. 4 sessions are live: 760 MB now." Hidden when there are no local connectors. Click opens Settings → Memory.
- **Connected.** Rows, 56 tall: mark 20, name at `--text-md` medium, meta line at `--text-sm` `--ink-3` built from parts separated by a middle dot: scope ("Everywhere" or "This project"), tool count when known ("23 tools"), kind cost ("93 MB a session" or "no local process"), then the status words when not connected. Right side: the status dot, or the one action button ("Sign in"), and "…" on hover (Turn off for this project, Sign out, Remove). A connector with the same name in two scopes shows a one-line warning under the row: "Also set for Everywhere; this project's copy wins."
- **Available.** A grid of catalogue cards, three across at 240 wide (the adoption spec's wiki source card): mark 20, name medium, one line of what it unlocks (`CatalogEntry.unlocks[0]`), and at the bottom-right "Add". A card whose `verified` is false carries the quiet line "Address from the vendor's docs, not checked here". Installed entries leave this section.
- **Custom…** A text button at the end of the Available header, opening the add form.

Loading: the list takes seconds (the CLI health-checks every server), so rows from the last fetch are drawn at once at 60% with a small working ring beside the heading and "Checking…"; nothing blocks. No polling; a refresh icon in the header refetches.

Empty state, one line: "No connectors yet. Add one below."

### 2. Add flows

**From the catalogue.** Click "Add" on a card. A popover on the card, not a modal: "Add Linear to" with two radio rows, "This project (acme/console)" selected, and "Everywhere"; a note in `--ink-3` showing the exact command that will run (`CatalogEntry.add_command`); buttons "Add" and "Cancel". With no project in the title menu, "This project" is replaced by a project picker. After success the row appears under Connected in state "Needs sign-in" and the detail panel opens on its sign-in step. Installing and signing in are shown as two steps, as in the reference.

**Custom.** A form in the floating panel:
- A paste box first: "Paste a command, a URL or a JSON block". The form fills itself from `npx -y @x/server`, `https://…/mcp`, or an `mcpServers` JSON entry.
- Name. Kind: "Runs on this Mac (command)" or "Remote (URL)". For a command: command, arguments one per field, environment variables as name and value pairs with values masked. For a URL: address, headers as pairs with values masked.
- Where: This project (default) or Everywhere.
- A helper line: "This adds an MCP server through the Claude CLI. The same connector will exist in your terminal sessions."
- "Add" runs `connectorAdd`. A rejection shows the CLI's own message under the button.
- For a command connector, a cost line before adding: "Starts with every session that uses it: about 90 MB each."

**GitHub.** Not added, only signed in: its card says "Sign in with the GitHub CLI" and opens a terminal pane with `gh auth login`.

### 3. Connector detail

Opens in the floating panel when a row is clicked (the reference's "details sheet"). The list stays visible. This replaces the inline detail drawn in the adoption spec's §2.3.

Header: mark 36, name at `--text-xl`, then one status line (dot and words, and "signed in as …" when the CLI reports an account). Tabs: **Overview**, **Tools**, **Use**.

**Overview.**
- A sign-in strip at the top when `needs_auth`: "Sign in happens in a terminal: the CLI opens your browser and waits." Button "Sign in" opens a terminal pane in the panel's Terminal tab with `ConnectorDetail.login_command` typed and run; when the pane's process exits the list refetches. For `pending`: "This project's file lists this connector. Approve it by starting `claude` in the project once." with "Open terminal".
- Rows (label 96 wide, value):
  - Where: "This project (acme/console)" or "Everywhere". Read-only. (Moving scope is remove and add; see skip list.)
  - Address: the masked `target`. Tooltip: "MCP server, HTTP".
  - Runs: "On this Mac, one copy per session: about 93 MB each, 3 running now (279 MB)" or "Remote: no local process".
  - Projects: a line per project that can see it, each with a switch ("On" / "Off for this project").
  - Agents: a checkbox per profile; unchecked means that profile's sessions start without it.
  - Added by: "Claude CLI" or "catalogue".
- Footer actions: "Sign out", "Remove". Remove's confirm text says what goes and what stays: "Removes linear from this project's connector file and deletes its saved sign-in on this Mac. It does not revoke access on Linear's side."

**Tools.**
- Source line: "Seen in a session 2 hours ago" with a refresh icon, or the empty state "Tools appear after the first session that uses this connector." (The tool list comes from a live session; the CLI's list command does not print tools.)
- Two groups, "Reads" and "Changes things", from each tool's `annotations` (`readOnly`, `destructive`); tools with no annotation go under "Changes things" (the cautious default).
- Row, 32 tall: switch at the left, tool name with underscores as spaces at `--text-md`, description truncated to one line in `--ink-3`. A group header switch turns the whole group on or off.
- Off means the tool is removed from new sessions (`disallowedTools: mcp__<server>__<tool>`), for the scope chosen in a small menu above the list: "For every session" / "For this project" / "For agent …".
- A changed-tools note when the set differs from the last one seen: "2 new tools since last week: create_project, delete_comment" with "Review".
- No "always allow" control here. Approval stays where it is today, on the permission card; this screen only removes tools. That keeps the conservative default.

**Use.**
- "Used 14 times in the last 7 days · last used 2 hours ago in Fix invoice rounding".
- A list of the last ten sessions that called it: session title, the tool, time. Click opens the session at that call.
- "By tool": the five most used tools with counts.
- Empty state: "Not used yet."

### 4. Per-project and per-profile selection

Resolution, most specific first: **this session** (live toggle) → **agent profile** (`mcp_servers` list, existing) → **project** (new) → **what the CLI has configured**. A connector reaches a session only if every level that has an opinion allows it. The app's own connector is never removable.

- **Project.** The Project overview gets a "Connectors" row: marks of what its sessions start with, and "Edit". Edit opens a popover: one line per connector visible from the project, a switch, the cost at the right ("93 MB" or "remote"), and a total at the bottom: "Sessions in this project start 1 local connector: about 93 MB each."
- **Profile.** The profile editor's Connectors row (already in the adoption spec as checkboxes) becomes the same list with costs and a total, plus a first option "All configured connectors" (`mcp_servers: null`).
- **New session.** The composer's settings popover gains a "Connectors" line showing the resolved set as marks; click to toggle for this session only before it starts.
- **Turning one off must free the memory**, not only hide the tools. The existing profile mapping (`disallowedTools: mcp__<name>`) hides tools but, as far as the SDK types say, does not stop the server process from starting. See (f) item 4 and open question 1.

### 5. In the session

**Breadcrumb chips.** After the model, context and mode tags: the connectors this session can use, as 16 px marks.
- Deviation from the reference and from the adoption spec's "overlapping by 4": initial marks become unreadable when overlapped, so they sit 2 apart, at most four, then "+n" at `--text-sm` `--ink-3`.
- Order: used ones first (most recent first), then available ones.
- States as in the mark spec: available at 45%, used at full, a `--run` ring while a call is in flight, a dot for sign-in or failure.
- Only connectors are in this strip. The clock and PR glyphs that the reference mixes in already have homes (list row glyph, PR card).
- Click opens the **session connectors popover**: one row per connector with mark, name, "used 3 times · last: list issues" or "not used", cost, and a switch. The switch turns the connector off in this live session (SDK `toggleMcpServer`); for a session the app does not host it reads "applies when the session resumes". A "Needs sign-in" row shows "Sign in". Footer: "about 186 MB for this session's connectors" and "Manage connectors".

**Tool-call rows.** In the folded step line and its expansion:
- A run of calls to one connector folds to one line: chevron, mark 16, a past-tense phrase: "Asked Linear 3 times" or, for a single call, "Linear: listed issues". Reads and changes are worded differently: "Changed Linear: created an issue" for a tool without `readOnly`.
- Expanded, each call is a row: mark 16, tool name with spaces, the main argument in `--ink-3` ("team: ENG, state: Todo"), duration, and a failed dot when it errored. Click shows arguments and the result, as built-in tool rows do today.
- The turn summary line gains connectors after the tests part: "Worked for 4 min · 18 tests passed +13 −1 · Linear, Sentry".
- The permission card for a connector tool leads with the mark and reads "Linear wants to create an issue" (the card payload already carries `mcp_server`).
- A call that fails with an auth error shows a one-line strip under the row: "Linear needs sign-in" with "Sign in". The app does not start the flow by itself.

**Source badges.** For work the owner did not type:
- **Event message.** A session started by an automation or a GitHub event opens with a message from the source, in the reference's form: avatar is the source mark at 28 (GitHub's mark for a GitHub event; the clock glyph in a `--fill-2` square for a schedule), name is the automation's name, time, then one or two lines: "Check failed on acme/console #431: test (ubuntu)" with the PR as a link. A 1 px `--rule` follows, then the agent's turn. The automation's prompt is behind "Show the prompt".
- **Badge on a message avatar.** Any later message injected by an automation (a follow-up event sent to a running session) carries a 14 px badge at the avatar's bottom-right: a 10 px mark in a `--raised` circle with 2 px padding and `--shadow-1`.
- **List pane.** The existing clock glyph stays the row's mark for automation-started sessions. The row's hover title adds "Started by CI fix · GitHub".
- **PR card.** Unchanged; "View pull request" opens the panel's PR tab.

### 6. Connector-aware automation triggers

What is true on a laptop with no public address:

| Source | How the reference does it | What is possible here | Delay | Cost |
|---|---|---|---|---|
| Schedule | Server cron | Built (`every`, `at`). Catch-up once after sleep | none | none |
| GitHub | Webhooks | Built: polling through `gh` (`{ type: "github", kinds, repos, label }`) | the poll interval | none (no model) |
| Linear, Sentry, Slack, Notion | Webhooks | **Scheduled check only.** The app cannot call these servers itself: the sign-in belongs to the Claude CLI and the app must not read it. So a check is a small agent run that asks the connector one question and returns a list of items; the app remembers which ids it has seen and starts the real run for new ones | the check interval (5 min at least, 15 by default) | one small model run per check |
| Webhook, PagerDuty, Teams, Slack mentions | Webhooks to a public URL | **Not possible** without a public server or tunnel. Not offered | | |

The honest limits, to be shown in the UI and not hidden:
- A check is polling. An issue created at 9:01 is seen at the next check. The trigger row always shows the interval as a chip ("checked every 15 min").
- Nothing is checked while the Mac sleeps. One catch-up check runs on wake.
- Each check costs tokens. It runs on the cheapest model, with only that connector's read tools, no file tools, and a hard cap on turns. The builder shows an estimate: "about 96 checks a day".
- "New" means "an id the app has not seen for this automation", stored locally. The first check after creating the trigger records what exists and starts nothing (so a new automation does not fire on fifty old issues), unless "Also run for existing items" is ticked.
- A check that fails (sign-in expired, server down) does not start work. After three failures in a row the automation pauses and shows "Linear needs sign-in" on its row; that is the adoption spec's existing "3 failures in a row" state.
- The reference's own docs make the same split: only something with saved state can answer "anything new since last time?" (`D/product-guides/automations.md`).

Design:
- **Trigger picker.** "Add trigger" opens a menu: Schedule, GitHub, then one entry per connector that can answer questions (remote connectors with at least one read tool). An entry whose connector is not ready is drawn at 45% with a lock and the reason: "Connect Linear first" or "Linear needs sign-in"; choosing it opens the preflight card. This is the reference's "appears in the picker once connected" and its locked-source tooltip.
- **Trigger row.** Mark 20, then the sentence of chips: "[Issues] in [Linear] matching [assigned to me and status is Todo] · checked [every 15 min]". The "matching" chip holds free text (the question handed to the check); it is not a structured filter, and the popover says so: "Describe which items count. The check asks Linear in these words."
- **Test.** A "Test" link at the right of the row runs one check now and lists what it found under the row ("3 items: ENG-412 Rounding error…"), starting nothing.
- **Conditions and schedule** still combine as in the adoption spec (elbow line, "and").
- **Run caps** stay as built. A connector trigger adds "At most [3] new items per check".
- **Runs list.** Each run names its source: "Linear · ENG-412" with the mark; a check that found nothing is not listed (quiet runs do not notify, per the adoption spec), but the automation's row shows "Checked 4 min ago · nothing new".

### 7. Preflight: "connect GitHub / Linear first"

One component, used wherever a feature needs a connector: the wiki and PR features (GitHub), an automation trigger or template, a profile that lists a connector, a skill that names one.

- An inline card, never a modal, in the place where the feature's own control would be: mark 20, "This needs Linear", one line saying why ("to check for new issues"), the current state in words, and one button for the next step: "Add Linear to this project" → "Sign in" → done. When done it collapses to a single line with the `--ok` dot ("Linear is connected") for two seconds and then is replaced by the feature's control.
- For GitHub: "Sign in with the GitHub CLI" opens the terminal pane with `gh auth login`; "GitHub CLI is not installed" shows the install hint as text.
- The card never acts by itself. Starting a session whose profile lists a connector that is missing or signed out is allowed; the composer shows a one-line warning with the same button: "Reviewer expects Linear, which needs sign-in. Start anyway or sign in."

### 8. Memory cost, surfaced

| Where | What it says |
|---|---|
| Connectors screen, under the heading | Total per session for local connectors, and what is running now |
| Each row and catalogue card | "93 MB a session" (measured when a copy is running, else "about 90 MB") or "no local process" |
| Detail → Overview → Runs | Per session, copies running, total |
| Project and profile editors | Cost beside each switch, total at the bottom |
| Session connectors popover | This session's total; switching one off shows "frees about 93 MB" |
| Composer, when the live-session limit from Settings → Memory (`agentLimitSet`) stops a new session | The message gains "2 connectors account for 186 MB of each session" with "Start without them". How the composer shows that limit today was not checked |

Numbers are measured from the process tree the app already walks for the memory audit (`docs/audit/memory.md`), per connector, not a constant. Before any copy has run the figure is "about 90 MB" and is labelled an estimate.

---

## (e) Wireframes

**Connectors screen**

```
┌──┬──────────────────┬───────────────────────────────────────────────────────────────┐
│  │ More             │ Connectors · acme/console ▾                           ⟳   +   │
│  │ Skills           │ 2 local connectors start with every session: about 186 MB     │
│  │ Learnings  ●     │ each. 4 sessions are live: 744 MB now.                        │
│  │ Brag sheet       │                                                               │
│  │ Connectors  ◀    │ Connected                                                     │
│  │ Done             │ [Gh] GitHub                                              ●    │
│  │                  │      Everywhere · signed in · no local process                │
│  │                  │ [Li] linear                                              ●    │
│  │                  │      Everywhere · 23 tools · no local process                 │
│  │                  │ [Pw] playwright                                          ●    │
│  │                  │      This project · 21 tools · 93 MB a session                │
│  │                  │ [Se] sentry                                       [ Sign in ] │
│  │                  │      This project · Needs sign-in · no local process          │
│  │                  │ [C7] context7                                            ●    │
│  │                  │      Everywhere · 2 tools · 93 MB a session                   │
│  │                  │      Also set for this project; this project's copy wins.     │
│  │                  │                                                               │
│  │                  │ Available                                          Custom…    │
│  │                  │ ╭────────────────╮ ╭────────────────╮ ╭────────────────╮      │
│  │                  │ │[Sl] Slack      │ │[No] Notion     │ │[Fi] Figma      │      │
│  │                  │ │Read and post   │ │Read and write  │ │Read designs    │      │
│  │                  │ │messages        │ │pages           │ │Address not     │      │
│  │                  │ │           Add  │ │           Add  │ │checked    Add  │      │
│  │                  │ ╰────────────────╯ ╰────────────────╯ ╰────────────────╯      │
└──┴──────────────────┴───────────────────────────────────────────────────────────────┘
```

**Add from the catalogue (popover on the card)**

```
╭──────────────────────────────────────────────╮
│ Add Notion to                                │
│  ◉ This project (acme/console)               │
│  ○ Everywhere                                │
│                                              │
│ Runs: claude mcp add --transport http        │
│       --scope project notion https://…/mcp   │
│ Then sign in (a terminal step).              │
│                          Cancel   [ Add ]    │
╰──────────────────────────────────────────────╯
```

**Custom connector (floating panel)**

```
╭──────────────────────────────────────────────────╮
│ Add a connector                               ✕  │
│                                                  │
│ ┌──────────────────────────────────────────────┐ │
│ │ Paste a command, a URL or a JSON block       │ │
│ └──────────────────────────────────────────────┘ │
│ Name       [ internal-api                      ] │
│ Kind       ◉ Runs on this Mac    ○ Remote        │
│ Command    [ npx                               ] │
│ Arguments  [ -y                              ] − │
│            [ @acme/mcp-server                ] − │
│            + Add argument                        │
│ Variables  [ API_KEY       ] [ ••••••••      ] − │
│            + Add variable                        │
│ Where      ◉ This project (acme/console)         │
│            ○ Everywhere                          │
│                                                  │
│ Starts with every session that uses it: about    │
│ 90 MB each. This adds an MCP server through the  │
│ Claude CLI; your terminal sessions get it too.   │
│                              Cancel    [ Add ]   │
╰──────────────────────────────────────────────────╯
```

**Detail: Overview**

```
╭──────────────────────────────────────────────────╮
│ [ Overview ]  Tools  Use                      ✕  │
│                                                  │
│ [Se]  sentry                                     │
│       ● Needs sign-in                            │
│ ┌──────────────────────────────────────────────┐ │
│ │ Sign in happens in a terminal: the CLI opens │ │
│ │ your browser and waits.          [ Sign in ] │ │
│ └──────────────────────────────────────────────┘ │
│ Where     This project (acme/console)            │
│ Address   https://mcp.sentry.dev/mcp             │
│ Runs      Remote: no local process               │
│ Projects  acme/console              ● On         │
│ Agents    ☑ Builder  ☐ Reviewer  ☑ Tester        │
│                                                  │
│                         Sign out       Remove    │
╰──────────────────────────────────────────────────╯
```

**Detail: Tools**

```
╭──────────────────────────────────────────────────╮
│  Overview  [ Tools ]  Use                     ✕  │
│ Seen in a session 2 hours ago  ⟳   For: every    │
│ 2 new tools since last week   Review   session ▾ │
│                                                  │
│ Reads                                       ●─   │
│  ●─ list issues     Lists issues by team, sta…   │
│  ●─ get issue       One issue with comments      │
│  ●─ search docs     Searches the workspace       │
│ Changes things                              ─○   │
│  ─○ create issue    Creates an issue in a team   │
│  ●─ update issue    Changes state, labels, as…   │
│  ─○ delete comment  Deletes a comment            │
╰──────────────────────────────────────────────────╯
```

**Detail: Use**

```
╭──────────────────────────────────────────────────╮
│  Overview  Tools  [ Use ]                     ✕  │
│ Used 14 times in the last 7 days                 │
│ Last used 2 hours ago                            │
│                                                  │
│ Fix invoice rounding      list issues     2h     │
│ Weekly triage             update issue    1d     │
│ Review auth changes       get issue       3d     │
│                                                  │
│ By tool                                          │
│ list issues 8 · get issue 4 · update issue 2     │
╰──────────────────────────────────────────────────╯
```

**Project connectors (popover from the Project overview) and the profile editor row**

```
╭─────────────────────────────────────────────╮
│ Connectors for acme/console                 │
│ [Gh] GitHub        ●─   no local process    │
│ [Li] linear        ●─   remote              │
│ [Pw] playwright    ─○   93 MB               │
│ [C7] context7      ●─   93 MB               │
│                                             │
│ Sessions here start 1 local connector:      │
│ about 93 MB each.        Manage connectors  │
╰─────────────────────────────────────────────╯

Connectors   ○ All configured   ◉ Only these:
             ☑ [Gh] GitHub   ☑ [Li] linear   ☐ [Pw] playwright 93 MB
             This agent starts no local connectors.
```

**Breadcrumb chips and the session popover**

```
▣ Builder  ›  Fix invoice rounding   Sonnet · 38% · Auto   [Li][Gh][Pw]░ +1      ⋯  ▯
                                                             │   │   └ available (45%)
                                                             │   └ used
                                                             └ call in flight (blue ring)

╭───────────────────────────────────────────────────╮
│ This session can use                              │
│ [Li] linear      used 3 times · list issues   ●─  │
│ [Gh] GitHub      used once · pr view          ●─  │
│ [Pw] playwright  not used · 93 MB             ●─  │
│ [Se] sentry      Needs sign-in         [ Sign in ]│
│                                                   │
│ About 93 MB for this session's connectors.        │
│                              Manage connectors    │
╰───────────────────────────────────────────────────╯
```

**Tool-call rows**

```
›  Explored billing across 2 repositories
›  [Li] Asked Linear 3 times
⌄  [Li] Changed Linear: created an issue
      [Li] create issue   team: ENG, title: Rounding…      1.2 s
›  Implemented rounding fix   +13 −1
   Worked for 4 min · 18 tests passed +13 −1 · Linear, GitHub

┌──────────────────────────────────────────────────────────┐
│ [Li] Linear wants to create an issue                     │
│      team: ENG · title: Rounding error on invoices       │
│                       Deny   Allow once   Always allow   │
└──────────────────────────────────────────────────────────┘

      [Se] search issues   project: console                 ● failed
      Sentry needs sign-in                              [ Sign in ]
```

**Source badges**

```
[Gh]  CI fix  8:05
      Check failed on acme/console #431: test (ubuntu)
      Show the prompt
─────────────────────────────────────────────────────────────
▣     Builder  8:05
      The failure is a stale snapshot. Updating it and re-running.
   ›  Worked for 1 min  +13 −1

                                     ╭────────────────────────╮
                                 ▣   │ New review comment on  │
                                 └[Gh] #431: "rename this"    │
                                     ╰────────────────────────╯
        (a later injected message: 14 px badge at the avatar's corner)
```

**Trigger rows**

```
Trigger
╭──────────────────────────────────────────────────────────────────╮
│ ◷   [Every weekday] at [8:00am]                                  │
╰──────────────────────────────────────────────────────────────────╯
╭──────────────────────────────────────────────────────────────────╮
│ [Li] [Issues] in [Linear] matching [assigned to me]        Test  │
│  ╰── and [status] [is] [Todo]                                    │
│      checked [every 15 min] · at most [3] new items per check    │
│      About 96 checks a day. Not checked while this Mac sleeps.   │
╰──────────────────────────────────────────────────────────────────╯
╭──────────────────────────────────────────────────────────────────╮
│ [Gh] [Check failed] in [acme/console]                            │
╰──────────────────────────────────────────────────────────────────╯
+ Add trigger
   ╭──────────────────────────────╮
   │ ◷   Schedule                 │
   │ [Gh] GitHub                  │
   │ [Li] Linear                  │
   │ [Se]░ Sentry  needs sign-in 🔒│
   │ [Sl]░ Slack   connect first 🔒│
   ╰──────────────────────────────╯
```

**Preflight card**

```
╭──────────────────────────────────────────────────────────────╮
│ [Li]  This needs Linear                                      │
│       to check for new issues. Linear is not added to        │
│       acme/console.                   [ Add Linear to this   │
│                                         project ]            │
╰──────────────────────────────────────────────────────────────╯
        ↓ after adding
│ [Li]  This needs Linear · Needs sign-in          [ Sign in ] │
        ↓ after signing in
│ ● Linear is connected                                        │
```

---

## (f) Backend additions beyond the existing contract

Existing, unchanged: `connectorsList`, `connectorGet`, `connectorsCatalog`, `connectorAdd`, `connectorAddKnown`, `connectorRemove`, `connectorGithub`, profiles with `mcp_servers`, and `sessionMcpServers(sessionId)` (`app/src/api.ts:177`, tools of an open session).

Verified in `sdk.d.ts`: `Query.mcpServerStatus()` returns per server `name`, `status`, `error`, `scope`, `source` and `tools[]` with `name`, `description`, `annotations { readOnly, destructive, openWorld }` (line 1396); `Query.toggleMcpServer(serverName, enabled)` (line 3608); `Query.reconnectMcpServer(serverName)` (line 3600); option `strictMcpConfig` (line 2549). Not verified: whether a toggled-off or tool-disallowed server's process is stopped, and whether a toggle made through the SDK is persisted by the CLI for the project. Item 4 depends on both.

New commands (TypeScript name → Tauri command):

```ts
// 1. Tools: cached from sessions, because `claude mcp list|get` does not print tools.
connectorTools(name: string, cwd?: string | null): Promise<ConnectorTools | null>          // connector_tools
//   ConnectorTools { name, tools: ConnectorTool[], seen_at, session_id, added: string[], removed: string[] }
//   ConnectorTool  { name, description: string | null, read_only: boolean | null, destructive: boolean | null }
//   Filled whenever a hosted session reports mcpServerStatus(); null until one has. added/removed compare
//   with the previous snapshot.

// 2. Per-tool and per-connector selection, stored in the app database, applied as session options.
connectorPolicyGet(target: PolicyTarget): Promise<ConnectorPolicy>                          // connector_policy_get
connectorPolicySet(target: PolicyTarget, policy: ConnectorPolicy): Promise<ConnectorPolicy> // connector_policy_set
//   PolicyTarget   { kind: "global" } | { kind: "project"; work_item_id: string } | { kind: "profile"; profile_id: string }
//   ConnectorPolicy { off: string[]; tools_off: Record<string, string[]> }   // connector names; connector → tool names
//   A profile's existing mcp_servers list stays the profile's allowlist; this adds off-switches and tool switches.

// 3. What a session will get, and why.
connectorsResolve(request: { cwd?: string | null; work_item_id?: string | null; profile_id?: string | null }):
  Promise<ResolvedConnectors>                                                               // connectors_resolve
//   ResolvedConnectors { items: ResolvedConnector[]; local_mb_per_session: number }
//   ResolvedConnector  { name, catalog_id, kind: "cli" | "remote" | "local", on: boolean,
//                        off_by: "session" | "profile" | "project" | "global" | null,
//                        health, per_session_mb: number | null, estimated: boolean }

// 4. Live session control.
sessionConnectors(sessionId: string): Promise<SessionConnector[]>                           // session_connectors
//   SessionConnector { name, kind, state: "available" | "used" | "off" | "needs_auth" | "failed",
//                      calls: number, last_tool: string | null, last_used_at: string | null, rss_mb: number | null }
sessionConnectorSet(sessionId: string, name: string, enabled: boolean): Promise<SettingChange>   // session_connector_set
//   Same rule as sessionSetModel: applied "live" (toggleMcpServer) when the app hosts the session, else "next_resume".
sessionConnectorReconnect(sessionId: string, name: string): Promise<void>                   // session_connector_reconnect
// sessionStart: request.connectors_off?: string[]   // this session only, from the composer
```

How "off" reaches a session, to be settled by a measured spike before the UI ships its memory claims. In order of preference:
   1. Project-scope connectors: pass `disabledMcpjsonServers: [...]` in the session's inline `settings` option, so nothing is written to disk. (The setting name is documented at `https://code.claude.com/docs/en/settings-reference.md`; that it works through the SDK's inline settings is not verified.)
   2. Any scope: call `toggleMcpServer(name, false)` right after init on the hosted session. If the CLI persists that per project, two sessions in one project with different profiles will fight, so this needs the check above.
   3. Any scope: `strictMcpConfig: true` with the wanted servers passed in `mcpServers`. This certainly prevents the processes, but the app would need each server's full config including secrets, which the owner's rule ("only through the CLI") and the current contract (targets are masked) rule out. Listed so the trade-off is on record; not recommended.
   4. Fallback that exists today: `disallowedTools: mcp__<name>`. Hides the tools, almost certainly leaves the process running. If this is all that works, the UI must say "hidden from this agent" and not "frees 93 MB".

```ts
// 5. Use and provenance.
connectorUsage(name: string, days?: number): Promise<ConnectorUsage>                        // connector_usage
//   ConnectorUsage { calls: number, last_used_at: string | null,
//                    sessions: { session_id, title, tool, at }[],     // newest first, at most 10
//                    by_tool: { tool: string, calls: number }[] }
//   From a new table connector_calls(session_id, server, tool, at, ok), written by the adapter when it shapes a
//   tool_use whose name starts with mcp__, and by the gh wrapper for GitHub.
connectorUsers(name: string): Promise<ConnectorUsers>                                       // connector_users
//   ConnectorUsers { projects: { work_item_id, name, on: boolean }[]; profiles: { profile_id, name, on: boolean }[] }
sessionSource(sessionId: string): Promise<SessionSource | null>                             // session_source
sessionSources(): Promise<Record<string, SessionSource>>                                    // session_sources (list pane, one call)
//   SessionSource { kind: "automation" | "github" | "connector" | "child", workflow: string | null, run_id: string | null,
//                   connector: string | null,                 // "github", "linear", …; null for a plain schedule
//                   summary: string,                          // "Check failed on acme/console #431: test (ubuntu)"
//                   url: string | null, at: string }
//   Derived from WorkflowRun and its DueReason (github event_id exists today). null for sessions the owner started.
//   Injected follow-up messages carry the same object on the stored message as `source`.

// 6. Memory.
connectorsMemory(): Promise<ConnectorMemory[]>                                              // connectors_memory
//   ConnectorMemory { name, kind, per_session_mb: number | null, estimated: boolean, live_copies: number, live_mb: number }
//   From the process tree the memory audit already walks: children of each `claude` process matched to a
//   connector by its command line. estimated: true (90) until one copy has been measured.

// 7. Preflight.
connectorsPreflight(needs: string[], cwd?: string | null): Promise<Preflight>               // connectors_preflight
//   needs are catalogue ids or connector names.
//   Preflight { ready: boolean, items: PreflightItem[] }
//   PreflightItem { need, name: string | null, state: "ready" | "missing" | "needs_auth" | "failed" | "off" | "not_installed",
//                   fix: { kind: "add" | "login" | "gh_login" | "turn_on" | "install_hint", command: string | null } | null }

// 8. Connector triggers (scheduled checks).
// WorkflowTrigger gains:
//   | { type: "connector"; connector: string; what: string; matching: string; every_seconds: number;   // min 300
//       max_new: number; include_existing: boolean }
// DueReason gains:  | { type: "connector"; connector: string; item_id: string; title: string; url: string | null }
triggerSources(cwd?: string | null): Promise<TriggerSource[]>                               // trigger_sources
//   TriggerSource { id: "schedule" | "github" | string, name, ready: boolean, reason: string | null, kind: "push" | "poll" }
triggerCheck(workflow: string, triggerIndex: number, dry_run: boolean): Promise<TriggerCheck>   // trigger_check
//   TriggerCheck { checked_at, items: { id, title, url }[], new_ids: string[], error: string | null, tokens: number | null }
//   dry_run lists and starts nothing ("Test"). The scheduler calls the same code with dry_run false.
//   A check is one agent run: cheapest model, allowedTools limited to that connector's read tools, no file tools,
//   maxTurns 4, and a required JSON answer { items: [{ id, title, url }] }. Seen ids live in a new table
//   trigger_seen(workflow, trigger_index, item_id, first_seen_at).
```

No new command for sign-in: the UI opens a terminal pane with `ConnectorDetail.login_command` (existing) or `gh auth login`, and refetches when the pane's process exits. If the terminal API cannot take an initial command, add `terminalOpenWith(command: string, cwd?: string | null)`; this was not checked.

No new event. `sessionConnectors` is refreshed from the stream the UI already receives: `block_start` with `block: "tool_use"` and a `tool_name` beginning `mcp__` lights the chip, `block_final` clears the ring.

Mock: every command above gets a mock in `src/mock/` in the same commit as its real version, as the existing contract does.

---

## (g) Build list

Order: B1 and B2 first (they unblock most UI); U1 to U3 can start on the existing contract and mock at once.

### Backend

| # | Work | Acceptance check |
|---|---|---|
| B0 | **Spike: what frees memory.** Start a hosted session in a project with one stdio connector under each of the four mechanisms in (f) | A table in `docs/audit/memory.md` with the process list and RSS for each mechanism; one is chosen; the choice names whether it touches the CLI's own per-project state |
| B1 | `connector_tools` cache and `connectorTools` | After one hosted session, `connectorTools("linear")` lists the same tool names as `sessionMcpServers` for that session, with `read_only` filled where the server annotates; a second session with a changed set fills `added` / `removed` |
| B2 | `connectorPolicyGet/Set`, `connectorsResolve`, `sessionStart.connectors_off`, applied at start by the B0 mechanism | A session started with playwright off for the project has no playwright tools in its init tool list, and (if B0 found a way) no playwright process under its `claude` pid; a tool switched off is absent from the init tool list; the cockpit's own server cannot be turned off |
| B3 | `sessionConnectors`, `sessionConnectorSet`, `sessionConnectorReconnect` | Toggling off in a hosted session returns `applied: "live"` and the next `mcpServerStatus()` says `disabled`; in a terminal session it returns `"next_resume"`; counts match the transcript's `mcp__` calls |
| B4 | `connector_calls` table, `connectorUsage`, `connectorUsers` | Three calls to one tool in a test session give `calls: 3` and that session first in `sessions`; `gh` calls made through the app count for GitHub |
| B5 | `sessionSource`, `sessionSources`, `source` on injected messages | A run started by a GitHub check failure yields `kind: "github"`, a summary naming repo, number and check, and the PR URL; a session typed by the owner yields null |
| B6 | `connectorsMemory` | With two live sessions and one stdio connector, `live_copies` is 2 and `live_mb` is within 10% of the sum of those processes' RSS in `ps`; a remote connector reports `per_session_mb: null`, `kind: "remote"` |
| B7 | `connectorsPreflight` | Returns `missing` → `needs_auth` → `ready` across add and sign-in for a catalogue id; GitHub returns `not_installed` when `gh` is absent from PATH |
| B8 | `connector` trigger type, `triggerSources`, `triggerCheck`, `trigger_seen`, scheduler integration | A dry run lists items and starts nothing; the first real check records ids and starts nothing unless `include_existing`; a new item starts exactly one run with `DueReason.type: "connector"`; `max_new` is enforced; three failed checks pause the automation; the check's session has no file tools in its init tool list; a check never runs more often than 300 s |
| B9 | Mocks and CLI: `cockpit sessions connectors tools|policy|resolve|usage|memory|preflight`, `cockpit workflows trigger-check` | Each prints the same JSON as the command; mock and real types are one type |

### UI

| # | Work | Acceptance check |
|---|---|---|
| U1 | Connector mark component and the status mapping | A name always gets the same tint and letters; all five states render in light and dark; contrast of letters on every tint is at least 4.5:1; no image asset is added |
| U2 | Connectors screen: scope menu, memory line, Connected rows, Available cards, loading and empty states | The Connected list equals `claude mcp list` run in the same folder, including pending ones; switching the title menu re-runs with the new folder; last results show immediately and are marked as being checked; no polling (network and process logs show one list call per visit or refresh) |
| U3 | Add flows: catalogue popover, custom form with paste parsing, GitHub sign-in | Adding from the catalogue with no change lands in the project's `.mcp.json` (written by the CLI); "Everywhere" must be chosen on purpose; the command shown equals the command run; pasting `npx -y @x/y`, a URL, or an `mcpServers` JSON entry fills the form; a CLI rejection is shown word for word; secret values never appear after entry |
| U4 | Detail panel: Overview with the sign-in strip, Tools, Use | "Sign in" opens a terminal pane with the login command and the row turns connected after it exits, with no manual refresh; Remove's dialog states what is removed and what is not; Tools groups by read and change, unannotated tools under "Changes things"; switching a tool off and starting a session removes it from that session's tool list |
| U5 | Project connectors popover, profile editor list with costs, composer "Connectors" line | Totals equal `connectorsResolve.local_mb_per_session`; a session's resolved set matches what the popover showed before it started; the "off by" level is named when a connector is off |
| U6 | Breadcrumb chips and the session popover | A chip goes from 45% to full on the first call and shows the ring only while a call is in flight; no animation under reduced motion; the popover's counts match the transcript; the switch is disabled with the reason for sessions the app does not host |
| U7 | Tool-call rows, turn summary, permission card and auth-failure strip | Consecutive calls to one connector fold into one line; a changing call is worded differently from a read; the permission card names the connector and the action in words, not `mcp__a__b`; no raw tool id is on screen outside the expanded row's tooltip |
| U8 | Source badges: event message, avatar badge, list-row title | A GitHub-started session opens with the event message and a working link; an owner-typed session has none; the badge is 14 px and does not shift the avatar's layout |
| U9 | Trigger picker, connector trigger row, Test, run list source | Unready sources are locked with their reason and lead to the preflight card; the interval chip is always visible on a connector trigger; Test lists items and starts nothing; a run row names its connector and item |
| U10 | Preflight card, used by automations, wiki, PR features, profile start warning | The card advances missing → sign-in → connected without a reload; it never runs a command without a click; starting anyway is always possible from the composer warning |
| U11 | Memory surfacing in the six places in (d) §8 | Figures come from `connectorsMemory`; estimates are labelled "about"; remote connectors never show a megabyte figure |

Out of order on purpose: U6 and U7 need B3 and B4 only for reopened sessions; live sessions work from the existing stream, so they can ship first with counts that start at zero on reopen, as long as that limit is fixed before U4's Use tab ships.

---

## (h) What to skip, and why

| Skipped | Why |
|---|---|
| Webhook, PagerDuty, Teams and Slack-mention triggers | They need a public address. A tunnel would put a listening service on the owner's laptop; not worth it for one person |
| "Instant" Linear or Sentry triggers | Only polling is possible. The UI says "checked every N min" instead of pretending |
| A token vault, or calling Linear's or Sentry's API directly with a stored key | It would make checks free and faster, but it means the app holds credentials. The owner's rule is that connector state belongs to the CLI. See open question 2 |
| A marketplace, plugins, ratings, install counts, categories, search filters | The catalogue is eight entries. A grid of cards and a Custom form is enough |
| Third-party logos | No licensed set in the repo, and the owner asked for generic marks |
| Organization, enterprise and "Access: shared or personal" scopes, service accounts, governance lists, trigger policies | One person, one machine |
| Posting results back to the source (a comment on the Linear issue, a Slack reply) as a built-in | The agent can do it with the connector's own tool when the automation's prompt says so, and the permission card then asks. No separate machinery |
| Editing a connector in place, or moving it between scopes | The CLI has no edit; it is remove and add, which loses the saved sign-in and any secrets the app never saw. The detail says "Remove and add again to change this" |
| "Always allow" controls on the Tools tab | Conservative autonomy. Approval choices stay on the permission card, where the owner sees the actual call |
| Approving a pending `.mcp.json` connector from the app | Approval is the CLI's own trust step. The app shows how and opens a terminal |
| A "Test tools" button that connects without a session | The CLI offers no such call. Tools appear after the first session; the health dot covers "does it connect" |
| A per-connector log viewer | The failed row already carries the CLI's reason; the session shows the failing call. Add later if those prove too thin |
| Overlapping marks in the breadcrumb, and the clock and PR glyphs in the same stack | Letters are unreadable when overlapped; the other two glyphs already have places |
| Connector cost in tokens or context percentage per connector | Tool search loads only tool names at start (`https://code.claude.com/docs/en/costs.md`), so the context cost is small and already visible in the Inspector's `mcp_tools` category. Memory is the cost that hurts here |

---

## Open questions for the owner

1. **May "off for this project/agent" change the CLI's own per-project state?** If the B0 spike shows that the only way to stop a local connector's process is the CLI's own disable toggle, then switching Playwright off for a project in the app also switches it off for `claude` in your terminal in that folder. Recommended default: allow it, since it is the CLI changing its own state and it is what actually frees the 93 MB; show "also off in your terminal for this project" beside the switch. The alternative is hiding the tools only, which frees nothing.
2. **Scheduled checks cost a small model run each. Is that acceptable, and at what default interval?** Recommended default: yes, every 15 minutes, cheapest model, capped at 4 turns, paused after three failures. The alternative is to store a personal API key per service in the app and poll without a model, which is free and faster but reverses "the app holds no credentials".
3. **Connector detail in the floating panel, or inline under the list as the adoption spec drew it?** Recommended default: the panel, with Overview, Tools and Use tabs. It keeps the list in view, matches the reference's details sheet, and reuses the panel's Terminal tab for sign-in. The alternative keeps everything in one column but pushes the Available section off screen whenever a connector is open.

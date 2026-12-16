# PLAN: remote-pc-mcp-rs

Single Windows .exe with a real UI that connects a cloud personal AI agent
to full system access on the user's PC. Install the software, copy two
codes, paste them into the agent. Done.

Status: plan written 16 Dec 2026 before GUI/input phases. Build follows
this order; deviations get named in the final report.

## 1. Product definition

- One file: `remote-pc-mcp-rs.exe`. No Python, no installer dependencies,
  no WebView. Double-click opens the window and starts the server.
- The user journey is two codes:
  1. Server address (Tailscale Serve HTTPS address when available).
  2. Token.
  Copy both, paste into the agent (Muse secure form / MCP config), approve
  the agent in Tailscale. That is the whole setup.
- Full parity with raghibrm/remote-pc-mcp: all 15 tools
  (shell_exec, start_process, get_process_output, kill_process, read_file,
  write_file, list_directory, system_info, download_file, take_screenshot,
  click, move_mouse, type_text, press_key, scroll).
- Simple full-access is the default. Hardening (per-client tokens, folder
  jail, tool allowlist) is opt-in per client, never forced, never in the
  way of the two-code path.
- Rust for speed and a single static binary. Startup and per-request
  overhead should be invisible next to network latency.
- Positioning: always-on personal agents are arriving (OpenAI dots,
  section 14) and they all want local computer access through their own
  vendor channel. This product is the neutral, open-source, user-owned
  hands for any agent (Muse, Instinct, Dude, dots via plugin):
  auditable, tailnet-private by default, one token system the user
  controls, no vendor lock-in.

Non-goals for v1: tray icon, auto-update, code signing, multi-PC
management, public-internet exposure of any kind.

## 2. Architecture

One crate, library + binary. Modules and boundaries:

| Module | Job | May depend on |
|---|---|---|
| `config` | Config file, clients, profiles, token hashing, auth | serde, toml, sha2 |
| `jail` | Folder-jail path resolution | config |
| `audit` | Append-only JSON-lines audit log | serde_json |
| `tools` | 9 core tools + process registry | config, jail, sysinfo, ureq |
| `input` | 6 screen/input tools; Windows impl cfg-gated | tools types, enigo, xcap |
| `server` | axum router, MCP JSON-RPC, auth gate, audit+console log | all above |
| `gui` | egui window, controls server, two-code flow | config, server, audit |
| `main` | CLI subcommands, first-run config creation, autostart | lib |

State sharing GUI <-> server:
- Server runs in-process on a tokio runtime in a background thread.
- Shared state: `Arc<ServerHandle>` with start/stop via oneshot shutdown
  signal, current bind/port, and a config snapshot the GUI can replace
  (profile changes apply live by swapping the `Arc<RwLock<Config>>` the
  auth gate reads; in-flight calls finish on the old snapshot).
- Audit log file is the activity feed; GUI tails it read-only. No second
  in-memory event bus to keep in sync.
- GUI never holds tokens beyond what it must display/copy; token comes
  from config (simple mode) or is shown once at client creation (hashed
  clients cannot be re-displayed, by design).

Threading: GUI on main thread (eframe requirement). Tokio multi-thread
runtime on its own thread(s). Blocking work (input tools, download) on
spawn_blocking. Process output collectors are tokio tasks.

## 3. Protocol

Streamable HTTP MCP, stateless (no session id issued; clients that send
one are accepted and it is ignored):

- `GET /health` -> `{"status":"ok","name":"remote-pc-mcp-rs","version":...}`
- `POST /mcp`, JSON-RPC 2.0, `Authorization: Bearer <token>` required.
  Missing/wrong token: HTTP 401, constant-time hash comparison.
- Methods: `initialize` (echoes requested protocolVersion, advertises
  tools capability), `notifications/*` (202, empty), `ping`,
  `tools/list` (only tools the authenticated client may use),
  `tools/call`.
- Batch arrays accepted for compatibility; notifications drop out.
- `GET`/`DELETE /mcp`: 405.
- Tool results: MCP content blocks. JSON payloads as one text block
  (same shape the stock server returns, so existing client helpers that
  parse the text block as JSON keep working). Screenshot: image content
  block (PNG, base64) plus a text block with dimensions.
- Errors:
  - Unknown method: JSON-RPC -32601. Unknown tool: -32602.
  - Allowlist denial: -32001, message names the rule and client.
  - Jail / ownership denial: -32002, message names the rule.
  - Execution failure: tool result with `isError: true`, plain message.
  - Denials are never silent successes.
- Compatibility targets: Muse custom connector helper (streamable HTTP,
  bearer header, parses text block JSON), Claude Code MCP config
  (`http://localhost:8765/mcp` + bearer header). Same port 8765 and same
  tool names/arguments as the stock server so configs carry over.

## 4. Config and profiles

Location: `$REMOTE_PC_RS_CONFIG`, else `config.toml` next to the exe.
Format: TOML. Audit log path in config, default `audit.log` next to exe.

Simple mode (default, first run):
- No config file -> generate random 64-char token (OS entropy), write
  config with `single_token`, bind 127.0.0.1, port 8765, audit log.
- One client named `simple`: all 15 tools, no folder jail.
- Token printed/shown once on first run (console) and available in the
  GUI behind Show/Copy. It lives in the config file in plain text, same
  trust level as the original `.env`; README and UI say protect the file.
- `REMOTE_PC_RS_TOKEN` env var gives the same simple mode with no file.

Per-client mode (opt-in hardening):
- `[[clients]]`: name, `token_sha256` (hex SHA-256; generate with
  `hash-token` or `gen-token`), profile or explicit `allowed_tools`,
  `allowed_folders`. Plain tokens are never stored for these clients.
- Profiles:
  - `full`: all tools, no jail.
  - `standard`: shell, processes, files, download, system_info; jailed
    to the client's folders.
  - `restricted`: read_file, list_directory, system_info; jailed, no
    shell. The only profile where the jail is a hard boundary.
  - Explicit `allowed_tools` overrides the preset; `"*"` means all.
- GUI profile selector applies Full/Standard/Restricted to the simple
  client live and persists the choice in config.

Migration from stock server: same port, same serve rule, so the only
carry-over is the token. Options: paste the old `.env` token as
`single_token` (zero client changes), or generate fresh and update the
agent's vault entry once. GUI/README present fresh-token as default,
carry-over as the no-touch alternative.

## 5. Security model

Three locks, all required:
1. Server binds 127.0.0.1 only by default. Never 0.0.0.0 in any preset
   or first-run config.
2. Reachable from outside only via Tailscale Serve (tailnet-only HTTPS).
   Never Funnel, never a public tunnel, never port-forwarding. GUI and
   README say this in plain words.
3. Bearer token on every /mcp request, constant-time comparison against
   SHA-256 hashes.

Rules:
- Token in UI: masked by default, Show is an explicit toggle, Copy is an
  explicit click. Never in audit log, console log, or activity view.
- Folder jail truth, stated in README and UI: a client with shell_exec
  can escape any folder jail by running commands. Jail is a hard boundary
  only for no-shell clients. The allowlist is the real control; granting
  shell is granting full trust.
- Jail implementation: canonicalize target (existing) or nearest existing
  ancestor + remainder (new files), so `..` and symlink escapes are
  denied. Applies to file tools, download destination, working_dir.
  Relative paths resolve against the first jail root (jailed clients) or
  home (full access), never the server cwd.
- Process ownership: a client can only poll/kill processes it started.
- Audit log: append-only JSON lines, one per tools/call: timestamp,
  client, tool, ok/denied/error, duration_ms, command truncated to 200
  chars. Never tokens, file contents, or command output.
- Caps: read_file 2 MB + binary rejection, download 50 MB, captured
  output 1 MB per stream, shell timeout default 30 s, hard cap 600 s.
- Cut-off paths, all documented: rotate token, `tailscale serve reset`,
  remove agent device in Tailscale admin, stop server / uninstall
  autostart.

## 6. UI plan

egui/eframe, single window, resizable, system light/dark if easy.
Clean and calm: neutral surfaces, one accent, no gradients, no
purple/cyan AI-slop look, readable type sizes, keyboard-reachable
buttons with clear labels, good contrast in both themes.

Sections, top to bottom:
1. Header: product name, status pill (Running/Stopped, port), Start/Stop.
2. Two codes card (the product):
   - Code 1 server address, Copy button. Address detection: shell out to
     `tailscale serve status`, parse the HTTPS tailnet address and
     machine name. If Serve is absent: show local address, one plain
     instruction line, and an "Enable Tailscale Serve" button that runs
     `tailscale serve --bg http://127.0.0.1:8765` and re-checks. If the
     command returns an enable link, show it clickable with the
     same-account warning (browser, laptop, and approvals must be one
     Tailscale account; wrong account = silent failure).
   - Code 2 token, masked, Show toggle, Copy button.
   - "Copy both" button: labeled pairing block (address + token).
3. Two steps, plain language: 1) Approve your agent in Tailscale (same
   account). 2) Paste the two codes into your agent.
4. Access profile selector: Full (default) / Standard / Restricted, one
   plain sentence each, applied live and persisted.
5. Autostart toggle: same logic as CLI install/uninstall (HKCU Run key,
   user-level, no admin).
6. Recent activity: last audit lines (time, client, tool, outcome),
   read-only, auto-refresh.
7. Advanced (collapsed): per-client tokens. List clients, add client
   with profile + folder, copy that client's token at creation time.

CLI stays: no args = GUI + server; `run` headless server; `install`
autostart + run; `uninstall`; `status`; `hash-token`; `gen-token`.
Console mode logs plain lines (time, client, tool, outcome, ms)
mirroring the audit log; Ctrl+C stops cleanly.

## 7. Build and release

- Target: `x86_64-pc-windows-gnu` cross-compiled from this Linux VM with
  mingw-w64, `-C target-feature=+crt-static`, LTO, stripped. Rationale:
  buildable and verifiable here today; msvc target needs the MSVC linker
  (not available on Linux without extra tooling). If gnu cross-build
  fails for a concrete reason, report the blocker and leave one documented
  command to build on Windows (`cargo build --release` with the msvc
  toolchain, crt-static via `.cargo/config.toml`).
- Verify the .exe imports only Windows system DLLs (objdump), report size.
  Size budget: under 25 MB with GUI; egui is the main weight. If it
  balloons past that, trim eframe features before accepting.
- Versioning: semver in Cargo.toml, shown in /health, initialize, GUI,
  `status`. v0.1.0 first.
- Code signing: unsigned in v1. Windows SmartScreen will warn on first
  run ("Windows protected your PC" -> More info -> Run anyway). README
  tells users exactly this and why. Signing is a later, paid step.
- Updates: manual replace the exe in v1. Config and audit log sit next
  to the exe and survive replacement.

## 8. Testing strategy

Verifiable on this Linux VM (must pass before reporting):
- `cargo test`: auth accept/reject, tools/list filtering per client,
  allowlist denial, jail denial (`..` escape, absolute outside, symlink
  escape), profile presets, simple mode, JSON-RPC error shapes, health,
  audit log contents (and no token in it), base64, timestamp format.
- `cargo clippy --all-targets -- -D warnings` clean.
- `cargo build --release` (Linux) + live run on a spare port: curl
  /health, initialize, tools/list, shell_exec, jailed read denial.
  Capture real outputs. Note binary size and /health latency.
- Windows target: `cargo check` and full cross-build of the .exe;
  inspect imports. Compile-checked is not behavior-tested; say so.

Only verifiable on boss's Windows laptop after deploy approval:
- Screen/input tools against a real desktop (screenshot content, click
  coordinates, typing, key combos, scroll direction, DPI scaling).
- GUI window rendering, copy buttons, serve detection on the real
  tailnet, autostart at sign-in, SmartScreen flow.
- Claude Code + Muse connector against the Rust server end to end.

No claiming untested behavior works. Report separates: tested here,
compile-checked only, needs laptop.

## 9. Deploy and rollback

Deploy (only when boss approves; not part of this build):
1. Copy exe to the laptop (own folder, e.g. `C:\remote-pc-mcp-rs\`).
2. Stop stock Python server (frees port 8765).
3. Run exe; first run generates config + token, or paste old `.env`
   token as `single_token` to keep every client config untouched.
4. Existing `tailscale serve` rule already forwards to 127.0.0.1:8765;
   no serve change needed. Verify /health via tailnet address.
5. If token changed: update Muse vault entry + Claude Code config once.
6. Enable autostart from GUI or `install`; disable stock autostart.

Rollback (one step): stop the exe, rerun stock `install.bat`. Same port,
same serve rule, old token still in `.env`. Nothing else to undo.

## 10. Risks and open questions

- enigo/xcap API drift and Windows-only compile errors: pin versions,
  fix against compiler output, keep the input module thin so swapping
  crates is cheap. Fallback: direct SendInput/GDI via windows-sys.
- egui binary size and first-frame polish: accept default eframe look
  with restrained styling; trim features if size budget breaks.
- Antivirus false positives on unsigned exe that does shell + input
  automation: expected risk; mitigation is signing later + plain README
  explanation. Never obfuscate.
- Tailscale CLI parsing fragility: parse defensively, fall back to local
  address + instructions on any parse failure. Serve state is a display
  convenience, never a server dependency.
- MCP spec drift: stateless streamable HTTP subset is small; echo
  protocolVersion; revisit if clients start requiring sessions.
- Screenshot DPI/scaling and multi-monitor: v1 primary display only;
  coordinates are physical pixels as enigo sees them. Verify on laptop.
- ring (ureq rustls) C build under mingw cross-compile: if it blocks
  the exe, switch download_file to a pure-Rust TLS stack or drop HTTPS
  download to a documented limitation. Decide on evidence, not upfront.

## 11. Phases with gates

Build in this order. A phase does not start until the previous gate
passes. Deviations get reported by phase number.

- Phase 0: Plan. Gate: this file written. (Done on write.)
- Phase 1: Server core. Config/profiles/simple mode, jail, audit, 9 core
  tools, MCP protocol, CLI subcommands. Gate: cargo test + clippy clean
  on Linux; live curl verification captured.
- Phase 2: Screen/input tools. enigo + xcap behind cfg(windows), clear
  error elsewhere. Gate: Linux tests still pass; Windows target
  `cargo check` passes or blocker reported exactly.
- Phase 3: GUI. egui window per section 6, server in-process, two-code
  flow, serve detection, profile selector live-apply, autostart toggle,
  activity view, advanced clients. Gate: compiles Linux + Windows check;
  GUI logic that can be unit-tested (address parsing, pairing block,
  profile persistence) is tested.
- Phase 4: Windows exe. Cross-build static single exe, import check,
  size reported. Gate: exe exists, imports system DLLs only, or exact
  blocker + one-command Windows build documented.
- Phase 5: Docs. README in order: exe quickstart (two codes), profiles
  and hardening, jail truth, cut-off, build from source, SmartScreen
  note, deploy/rollback. config.example.toml with profiles.
  Gate: README matches actual binary behavior and CLI help.
- Phase 6: Final verification + report. Full test/clippy/live run,
  results mapped to phases, deviations named, laptop-only verification
  list stated plainly. Gate: report sent; no deploy, no push.

## 12. Freefall integration (analysis only, no code until boss picks)

Boss idea: merge this exe with Freefall so agents (Muse/Juno, Instinct,
Dude, ChatGPT) can be used from the phone directly on the laptop,
flawlessly, with everything we have now.

Licence check (16 Dec 2026): walidboulanouar/freefall is MIT licensed
(GitHub repo listing; Python, created 15 Dec 2026, v0.2.0). MIT permits
use, copy, modification, embedding, and commercial redistribution,
provided the copyright and licence notice travel with any copied code.
An optional Dexter-1 pointer integration is separately Apache-2.0 and
not bundled. Ideas vs code: ideas (accessibility grounding, frame-change
detection, safety gate shape) are free to reimplement in Rust with no
obligation; copying Freefall source code is also permitted under MIT
with attribution. Licence is therefore not a blocker for any option
below. The blockers are product and engineering ones.

### Options

A. Freefall inside our exe (embed its Python brain/client). REJECT.
- Bloats the single exe with a Python runtime and model plumbing;
  breaks the one-file, lightning-speed promise.
- Duplicates the brain: the cloud agent (Muse) already plans and
  decides. A second local brain means two deciders, two prompt stacks,
  two failure modes, and API keys living on the laptop.
- Freefall is macOS-first with a Windows client under test; embedding
  means owning its Windows port inside our release cycle.
- Licence permits it, but permission is not a reason.

B. Our exe inside Freefall (Freefall uses our MCP server as its action
layer). OPTIONAL, not ours to decide.
- Technically clean: Freefall's client speaks to a local brain over
  WebSocket today; pointing its action layer at an MCP server is a
  small, well-bounded change.
- But Freefall is a separate project under test on boss's laptop
  (C:\ff). Changing it is its owners' call. We can offer the server as
  a stable action layer with profiles and audit; we do not fork their
  roadmap into ours.
- Value to us is low: our users reach the exe through their agent,
  not through Freefall.

C. Side-by-side, one product. RECOMMENDED product shape.
- One installer/UI (this exe's window), one token system, one profile
  system, one audit log. Two modes:
  - MCP server mode: cloud agents from the phone drive the laptop
    through the tailnet, per-agent token and profile.
  - Freefall mode: local voice/screen agent on the laptop for
    talk-and-it-clicks use at the desk.
- Shared safety gate: same profiles, same destructive-action rules,
  same audit log lines whichever mode acted. The activity view shows
  both. One place to cut access.
- Freefall stays a separate process/component the UI can start, stop,
  and show status for; it is not embedded in the exe binary. If it is
  absent, MCP mode still works fully.
- Honest cost: two runtimes on the machine (exe + Freefall's Python),
  and Freefall's Windows maturity gates the local mode's quality.

D. Native Rust adoption of Freefall's best ideas. RECOMMENDED roadmap.
- Accessibility-tree grounding as an MCP tool (UI Automation tree:
  element names, roles, bounds) so agents click named elements instead
  of guessing pixels. Biggest reliability win available.
- Frame-change detection: screenshot tool returns changed-region info
  or a cheap "screen changed since last frame" signal, cutting agent
  latency and token burn.
- Destructive-action safety gate: server-side rule list (delete,
  send, pay, install) that requires confirmation or a higher profile,
  enforced identically for every client.
- Voice request endpoint: local mic capture + transcription hook so a
  spoken request on the laptop can be handed to the cloud agent.
- No Python, stays single exe, each idea ships as its own gated phase
  after v1 parity. Reimplemented from the idea, not copied code; MIT
  attribution added if any code is ever ported line-for-line.

Recommendation: C for product shape, D as the roadmap that gradually
makes the local mode native, A rejected, B optional if Freefall's
owners ever want it. No integration code until boss picks an option.

### Phone reachability per agent

- Muse / Juno, Instinct, Dude: each joins the tailnet as its own
  device and uses MCP with its own token and profile. Phone is just
  where the user talks; the agent's cloud machine makes the tailnet
  connection. This works today and is the core product.
- ChatGPT: its cloud cannot join a tailnet. A tailnet-only Serve
  address is unreachable for it. Reaching it would need a public
  tunnel/Funnel, which breaks the Serve-only security rule in
  section 5 and puts the token as the only guard on the public
  internet. Flagged as an open decision for boss. Do not promise
  ChatGPT support. If boss ever wants it, it ships as an explicit,
  off-by-default, separately warned mode, never silently.

### Shared safety

- One audit log and one profile system across MCP mode and any local
  mode. Destructive actions gated the same way in both.
- Per-agent tokens mean cutting one agent off never cuts the others.
- The two-code flow stays the front door; Freefall mode never becomes
  a second setup maze.

### What stays separate

- The Freefall test on boss's laptop (C:\ff, C:\ft) is untouched by
  this product build. No shared folders, no shared processes, no
  deploy from this project into that test.
- This exe ships and proves itself standalone first (Phases 1-6).
  Integration is a post-v1 decision with its own plan amendment.

## 13. Decisions locked (16 Dec 2026, boss delegation)

1. **Freefall integration: Option C + D.** One installer/UI/token/audit,
   MCP mode and Freefall mode side by side; native Rust roadmap
   (accessibility grounding, frame-change detection, safety gate, voice
   endpoint). Option A rejected. Option B optional later. Post-v1, own
   plan amendment, no integration code in Phases 1-6.
2. **Open source: yes, dual licence MIT OR Apache-2.0.** Rust ecosystem
   norm, includes patent grant, maximum adoption. `LICENSE-MIT` and
   `LICENSE-APACHE` in repo, licence note in README. Rationale: a
   full-system-access tool earns trust by being auditable, local-only,
   and tailnet-only. Users can read exactly what runs on their PC.
3. **Distribution, non-technical users first:** GitHub Releases with a
   ready `.exe` plus SHA-256 checksum, plain-language README with
   screenshot placeholders, two-code setup on page one, zero build steps
   for normal users. Winget submission is a later phase. No GitHub push
   or release without boss approval and account choice.
4. **Product name: boss to pick** from candidates below. Working name
   stays `remote-pc-mcp-rs` until then.
5. **ChatGPT reachability: open decision, default skip.** Serve-only
   stands. Public tunnel mode only if boss explicitly orders it later,
   off by default, separately warned.

### Name candidates (boss picks one)

- **TwoCodes** - the whole setup is literally copy two codes, paste, done.
- **PairPC** - pair your agent to your PC; plain, friendly, non-technical.
- **AgentBridge** - bridge between cloud agent and your machine; clear, a bit generic.
- **TailGate** - tailnet is the gate; memorable, but leans on Tailscale branding.
- **Homebase** - your PC as the agent's home base; warm, consumer feel.
- **Keyhole** - one small guarded opening into the PC; security story in the name.
- **DeskLink** - link to your desk machine from anywhere; plain and searchable.
- **OpenDesk** - open source plus your desk, open to your agent; inviting, check collisions.

## 14. ChatGPT dots (researched 16 Dec 2026, analysis only)

What dots are: OpenAI always-on personal agents inside ChatGPT,
launched 29 Sep 2026. Each dot has its own cloud computer and browser,
works between chats, and asks before consequential actions. Available
to Plus and Pro since 2 Dec 2026, one personal dot per user.

Local computer access: dots can optionally access the user's local
computer, off by default, connected from the ChatGPT desktop app on
that computer with Allow access / Revoke access controls. That is
OpenAI's own channel under OpenAI's rules: their agent, their
transport, their permission model, their audit trail.

Custom access route: dots also act through ChatGPT plugins, and a
plugin is an MCP server. This exe could in principle serve a dot as a
plugin MCP server, which fits the neutral-hands positioning: same exe,
same profiles, same audit log, one more client named "dot". The catch
is reachability: OpenAI's cloud must connect to the plugin, which
means a public HTTPS address, which breaks the Serve-only rule in
section 5. Before promising anything, verify plugin auth and
reachability requirements from OpenAI's own docs (endpoint exposure,
OAuth vs bearer token, review requirements). This is the same tunnel
decision already flagged for ChatGPT in sections 12-13, now with a
concrete product reason to revisit it. Decision stays with boss;
default remains skip, Serve-only, no public tunnel.

Positioning read: dots validate the market. Always-on personal agents
wanting local access is now a mainstream product direction, not a
hacker niche. The gap this product fills: vendor channels serve one
vendor's agent under that vendor's rules. This exe is the neutral,
open-source, user-owned hands for any agent, auditable by the user,
tailnet-private by default, with per-agent tokens and one cut-off
switch the user holds.

No code change from this section. If boss approves a plugin mode later,
it enters as its own phase with the tunnel risk stated in the UI, off
by default, never silent.

# remote-pc-mcp-rs v0.1.0

First release. One Windows `.exe` that gives your cloud personal AI agent
hands on your PC. Open source (MIT OR Apache-2.0), auditable, local-only,
tailnet-private by default. No Python, no dependencies.

## Download

- `remote-pc-mcp-rs.exe` (9,344,000 bytes, about 9.0 MB)
- SHA-256: `bb006542de0baa9ac712e1f1808a865847948e32da03dc01e3f5ac53e9d09559`

Verify before running if you want to be careful:
`Get-FileHash .\remote-pc-mcp-rs.exe -Algorithm SHA256` in PowerShell.

## Setup: two codes

1. Double-click the exe. The window opens and the server starts. First
   run creates your token automatically.
2. Make sure Tailscale is signed in on this PC. If the window says
   Tailscale Serve is not set up, click **Enable Tailscale Serve**.
   Serve is tailnet-only. Never use Funnel; Funnel is public.
3. Copy the two codes from the window: server address and token. Or
   click **Copy both codes**.
4. Approve your agent in Tailscale, signed in as the **same account**
   as this PC. A different account fails silently; this is the number
   one setup trap.
5. Paste the two codes into your agent. Done.

## Features

- All 15 MCP tools: `shell_exec`, `start_process`,
  `get_process_output`, `kill_process`, `read_file`, `write_file`,
  `list_directory`, `system_info`, `download_file`,
  `take_screenshot`, `click`, `move_mouse`, `type_text`, `press_key`,
  `scroll`.
- GUI in the same exe: status, start/stop, the two codes with copy
  buttons, profile selector applied live, autostart toggle, recent
  activity, per-client tokens in the advanced section.
- CLI in the same exe: `run`, `install`, `uninstall`, `status`,
  `hash-token`. First run generates config and token, prints next
  steps, token shown once.
- Audit log, JSON lines. Tokens and file contents are never logged.
- Bearer auth, constant-time comparison against SHA-256 hashes.

## Access profiles

- **Full** (default): all 15 tools, no folder jail. Simple full
  access, one token, same ease as handing the whole PC to your agent.
- **Standard**: shell, files, processes, download, system info,
  inside your home folder. No screen or mouse control.
- **Restricted**: read files, list folders, system info. No shell.

Advanced: per-client tokens, one per agent, each with its own profile
and folder jail, stored hashed. Cutting one agent off never cuts the
others.

Honest note on folder jails: a client with shell access can escape any
folder jail by running commands. The jail is a hard boundary only for
no-shell clients like Restricted. The tool allowlist is the real
control; granting shell is granting full trust.

## SmartScreen

The exe is not code-signed yet, so Windows may show a SmartScreen
warning on first run: **More info -> Run anyway**. The source is open;
read it or build it yourself if you prefer.

## Known limits in v0.1.0

- Screen and input tools are compile-checked for Windows; verify on
  your machine and report issues.
- Keep the laptop on and signed in for access. Sleep, shutdown, or
  sign-out stops it. Lock screen stops screenshot and mouse only.

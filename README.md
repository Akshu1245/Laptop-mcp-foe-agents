# remote-pc-mcp-rs

**Install the software. Copy two codes. Paste them into your agent. Done.**

One Windows `.exe` that gives your cloud personal AI agent (Muse, and any
MCP-speaking agent) hands on your PC: shell, files, processes, screen,
mouse, keyboard. Open source, auditable, local-only, tailnet-private by
default. No Python, no installer maze.

<!-- Screenshot placeholder: main window with the two codes. -->
<!-- Screenshot placeholder: profile selector and recent activity. -->

## Quickstart (two codes)

1. Download `remote-pc-mcp-rs.exe` from GitHub Releases. Check the
   SHA-256 against the release checksum if you want to be careful.
2. Double-click it. The window opens and the server starts. First run
   creates your token automatically.
3. Make sure Tailscale is signed in on this PC. If the window says
   Tailscale Serve is not set up, click **Enable Tailscale Serve**.
4. Copy the **two codes** from the window: server address and token.
   Or click **Copy both codes**.
5. Approve your agent in Tailscale, signed in as the **same account** as
   this PC. A different account fails silently; this is the number one
   setup trap.
6. Paste the two codes into your agent (Muse secure form, or your MCP
   client config as a Bearer token header). Done. Your agent can now
   work on this PC from your phone or anywhere.

Windows may show a SmartScreen warning on first run because the exe is
not code-signed yet: **More info -> Run anyway**. The source is open;
read it or build it yourself if you prefer.

## What your agent gets

All 15 tools: `shell_exec`, `start_process`, `get_process_output`,
`kill_process`, `read_file`, `write_file`, `list_directory`,
`system_info`, `download_file`, `take_screenshot`, `click`,
`move_mouse`, `type_text`, `press_key`, `scroll`.

Default access is **Full**: everything, no folder limit. If you want to
hand the whole PC to your agent to build something big, that is the
point. Tightening is one click in the window, never forced.

## Access profiles

- **Full** (default): all tools, no folder jail.
- **Standard**: shell, files, processes, download, system info, inside
  your home folder. No screen or mouse control.
- **Restricted**: read files, list folders, system info. No shell.

Honest note on folder jails: a client with shell access can escape any
folder jail by running commands. The jail is a hard boundary only for
no-shell clients like Restricted. The tool allowlist is the real
control; granting shell is granting full trust.

Advanced: per-client tokens in the window's collapsed section. One token
per agent (Juno, Instinct, Dude...), each with its own profile and
folder, stored hashed. Cutting one agent off never cuts the others.

## Security model

Three locks, all on by default:

1. The server listens on `127.0.0.1` only. Nothing on your network or
   the internet can reach it directly.
2. Outside access goes through **Tailscale Serve** only: an HTTPS
   address that exists inside your tailnet and nowhere else. Never
   Funnel, never a public tunnel, never port-forwarding.
3. Every request needs the bearer token, compared in constant time
   against its SHA-256 hash.

The token is masked in the window, copied only on your click, and never
written to the audit log. Every agent action is recorded in `audit.log`
next to the exe (time, client, tool, ok/denied) and shown in the
window's Recent activity. No tokens, no file contents, no command
output in the log.

Cut off access any time, any one of these:
- Stop the server in the window, or turn off autostart.
- Rotate the token (delete `config.toml`, restart, paste the new codes).
- `tailscale serve reset` closes the cloud path.
- Remove the agent's device in the Tailscale admin console.

## CLI

The same exe works headless:

```text
remote-pc-mcp-rs            open the window and start the server
remote-pc-mcp-rs run        start the server headless
remote-pc-mcp-rs install    autostart at sign-in, then start
remote-pc-mcp-rs uninstall  remove autostart
remote-pc-mcp-rs status     bind address, config path, clients
remote-pc-mcp-rs hash-token read a token from stdin, print its hash
remote-pc-mcp-rs gen-token  print a fresh token and its hash
```

Config lives in `config.toml` next to the exe (or `$REMOTE_PC_RS_CONFIG`).
Simple mode is one line: `single_token = "..."`. Or set
`REMOTE_PC_RS_TOKEN` in the environment for full access with no file.
See `config.example.toml` for per-client setups. Protect the config
file: whoever has the token controls this PC.

Migrating from the original Python remote-pc-mcp: same port 8765, same
tool names, same serve rule. Paste your old `.env` token as
`single_token` and every client config keeps working untouched. Roll
back any time by stopping this exe and rerunning the old installer.

## Build from source

```powershell
cargo build --release
```

On Windows that produces `target\release\remote-pc-mcp-rs.exe`. For a
static CRT (no runtime DLL dependencies), `.cargo/config.toml` in this
repo already sets `+crt-static` for Windows targets. Cross-building
from Linux works with mingw-w64:

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

## Licence

Dual-licensed under MIT OR Apache-2.0, at your option. See
`LICENSE-MIT` and `LICENSE-APACHE`. A full-system-access tool earns
trust by being auditable: read exactly what runs on your PC.

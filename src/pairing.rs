//! Two-code pairing helpers: Tailscale Serve detection and the pairing
//! block. Pure functions, unit-tested on every platform; the GUI is a
//! thin shell over these.

/// Extract the tailnet HTTPS address from `tailscale serve status` output.
/// Typical line: `https://akshay-4.tail813a9e.ts.net (tailnet only)`
/// followed by `|-- / proxy http://127.0.0.1:8765`.
pub fn parse_serve_status(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        let token = token.trim_matches(|c| c == '(' || c == ')' || c == ',');
        if token.starts_with("https://") && token.contains(".ts.net") {
            return Some(token.trim_end_matches('/').to_string());
        }
    }
    None
}

/// Extract an enable-Serve link from `tailscale serve` command output.
pub fn parse_enable_link(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        if token.starts_with("https://login.tailscale.com/") {
            return Some(token.trim_matches(|c| c == '(' || c == ')').to_string());
        }
    }
    None
}

/// Machine name from a tailnet address: akshay-4.tail813a9e.ts.net -> akshay-4.
pub fn machine_name(address: &str) -> Option<String> {
    let host = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))?;
    let host = host.split('/').next()?;
    host.split('.').next().map(str::to_string)
}

/// The block a user pastes into their agent.
pub fn pairing_block(address: &str, token: &str) -> String {
    format!(
        "Connect to my PC with this MCP server:\n\
         Server address: {address}/mcp\n\
         Token: {token}\n\
         Send the token as an Authorization: Bearer header."
    )
}

/// Run `tailscale serve status`; None if tailscale is missing or Serve off.
pub fn detect_serve_address() -> Option<String> {
    let out = std::process::Command::new("tailscale")
        .args(["serve", "status"])
        .output()
        .ok()?;
    parse_serve_status(&String::from_utf8_lossy(&out.stdout))
}

/// Run `tailscale serve --bg http://127.0.0.1:<port>`.
/// Ok(address) when Serve is live afterwards; Err(message) with the raw
/// output (which may contain an enable link) otherwise.
pub fn enable_serve(port: u16) -> Result<String, String> {
    let out = std::process::Command::new("tailscale")
        .args(["serve", "--bg", &format!("http://127.0.0.1:{port}")])
        .output()
        .map_err(|e| format!("could not run tailscale: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if let Some(address) = detect_serve_address() {
        return Ok(address);
    }
    if let Some(link) = parse_enable_link(&text) {
        return Err(format!(
            "Tailscale Serve needs enabling first. Open this link signed in as the \
             same account that owns your tailnet, enable Serve, then try again:\n{link}"
        ));
    }
    Err(format!("tailscale serve did not come up:\n{}", text.trim()))
}

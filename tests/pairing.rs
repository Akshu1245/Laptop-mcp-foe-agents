use remote_pc_mcp_rs::config::Config;
use remote_pc_mcp_rs::pairing::{
    machine_name, pairing_block, parse_enable_link, parse_serve_status,
};

#[test]
fn parse_serve_status_finds_tailnet_address() {
    let output =
        "https://akshay-4.tail813a9e.ts.net (tailnet only)\n|-- / proxy http://127.0.0.1:8765\n";
    assert_eq!(
        parse_serve_status(output).as_deref(),
        Some("https://akshay-4.tail813a9e.ts.net")
    );
    assert_eq!(parse_serve_status("No serve config\n"), None);
    assert_eq!(
        machine_name("https://akshay-4.tail813a9e.ts.net").as_deref(),
        Some("akshay-4")
    );
}

#[test]
fn parse_enable_link_finds_login_url() {
    let output =
        "Serve is not enabled. Visit https://login.tailscale.com/f/serve?node=abc to enable.";
    assert_eq!(
        parse_enable_link(output).as_deref(),
        Some("https://login.tailscale.com/f/serve?node=abc")
    );
    assert_eq!(parse_enable_link("all good"), None);
}

#[test]
fn pairing_block_has_both_codes() {
    let block = pairing_block("https://pc.tail123.ts.net", "sekret");
    assert!(block.contains("https://pc.tail123.ts.net/mcp"));
    assert!(block.contains("sekret"));
    assert!(block.contains("Bearer"));
}

#[test]
fn profile_persistence_roundtrip() {
    let dir = std::env::temp_dir().join(format!("remote-pc-mcp-rs-profile-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let mut config: Config = toml::from_str("single_token = \"abc123\"\nport = 9999\n").unwrap();
    config.prepare().unwrap();
    assert_eq!(config.clients[0].tool_count(), 15);
    assert!(config.clients[0].no_jail);

    config.set_simple_profile("restricted").unwrap();
    assert_eq!(config.clients[0].tool_count(), 3);
    assert!(!config.clients[0].no_jail);
    config.save(&path).unwrap();

    let reloaded = Config::load(&path).unwrap();
    assert_eq!(reloaded.port, 9999);
    assert_eq!(reloaded.profile.as_deref(), Some("restricted"));
    assert_eq!(reloaded.clients[0].tool_count(), 3);
    assert!(reloaded.authenticate("abc123").is_some());
}

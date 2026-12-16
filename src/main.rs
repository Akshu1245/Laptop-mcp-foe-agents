use remote_pc_mcp_rs::audit::AuditLog;
use remote_pc_mcp_rs::config::{generate_token, hash_token_hex, Config};
use remote_pc_mcp_rs::platform;
use remote_pc_mcp_rs::server::build_app;
use remote_pc_mcp_rs::setup::{config_path, load_or_create_config};
use std::io::Read;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let default_cmd = if cfg!(windows) { "gui" } else { "run" };
    let cmd = args.first().map(String::as_str).unwrap_or(default_cmd);
    let result = match cmd {
        "gui" => run_gui(),
        "run" => run_server(),
        "install" => install().and_then(|_| run_server()),
        "uninstall" => uninstall(),
        "status" => status(),
        "hash-token" => hash_token(),
        "gen-token" => {
            let token = generate_token();
            println!("token:        {token}");
            println!("token_sha256: {}", hash_token_hex(&token));
            Ok(())
        }
        "-h" | "--help" | "help" => {
            print_help();
            Ok(())
        }
        other => {
            eprintln!("unknown command '{other}'\n");
            print_help();
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn print_help() {
    println!(
        "remote-pc-mcp-rs {} - MCP server giving an AI control of this PC\n\n\
         Usage:\n  \
         remote-pc-mcp-rs            open the window and start the server (Windows)\n  \
         remote-pc-mcp-rs run        start the server headless (first run creates config + token)\n  \
         remote-pc-mcp-rs install    register autostart at sign-in, then start\n  \
         remote-pc-mcp-rs uninstall  remove the autostart entry\n  \
         remote-pc-mcp-rs status     show bind address, config path, clients\n  \
         remote-pc-mcp-rs hash-token read a token from stdin, print its SHA-256 hash\n  \
         remote-pc-mcp-rs gen-token  print a fresh token and its hash\n\n\
         Config: $REMOTE_PC_RS_CONFIG, else config.toml next to the executable.\n\
         Simple mode: set REMOTE_PC_RS_TOKEN for one full-access client, no config file.",
        env!("CARGO_PKG_VERSION")
    );
}

fn run_server() -> Result<(), String> {
    let (config, path, fresh_token) = load_or_create_config()?;
    let bind = config.bind.clone();
    let port = config.port;
    let audit = AuditLog::open(config.audit_log.as_ref())?;
    let app = build_app(config, audit);

    println!("remote-pc-mcp-rs {}", env!("CARGO_PKG_VERSION"));
    println!("config:  {}", path.display());
    println!("server:  http://{bind}:{port}/mcp");
    println!("health:  http://{bind}:{port}/health");
    if let Some(token) = fresh_token {
        println!();
        println!("First run: a token was generated and saved in the config file above.");
        println!("Token (shown once, paste it into Muse's secure form):");
        println!("  {token}");
        println!();
        println!("Next steps:");
        println!("  1. Make sure Tailscale is signed in on this PC.");
        println!("  2. Run: tailscale serve --bg http://127.0.0.1:{port}");
        println!("  3. Tell Muse to connect; approve its tailnet join under the");
        println!("     same Tailscale account, then paste the token in its secure form.");
        println!();
    }
    println!("Listening. Ctrl+C stops.");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind((bind.as_str(), port))
            .await
            .map_err(|e| format!("bind {bind}:{port}: {e}"))?;
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
                println!("Stopping.");
            })
            .await
            .map_err(|e| e.to_string())
    })
}

fn status() -> Result<(), String> {
    let (config, path, _): (Config, PathBuf, Option<String>) =
        if let Some(cfg) = Config::from_env_token() {
            (cfg, PathBuf::from("(REMOTE_PC_RS_TOKEN env)"), None)
        } else {
            let path = config_path();
            if !path.exists() {
                println!("config:  {} (does not exist yet)", path.display());
                println!("Run the server once to create it, or set REMOTE_PC_RS_TOKEN.");
                return Ok(());
            }
            (Config::load(&path)?, path, None)
        };
    println!("config:  {}", path.display());
    println!("bind:    http://{}:{}/mcp", config.bind, config.port);
    println!(
        "audit:   {}",
        config
            .audit_log
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(disabled)".to_string())
    );
    let reachable = std::net::TcpStream::connect_timeout(
        &format!("{}:{}", config.bind, config.port)
            .parse()
            .map_err(|e| format!("bind address: {e}"))?,
        std::time::Duration::from_millis(500),
    )
    .is_ok();
    println!("running: {}", if reachable { "yes" } else { "no" });
    println!("clients:");
    for client in &config.clients {
        let folders = if client.no_jail {
            "no jail (full access)".to_string()
        } else if client.allowed_folders.is_empty() {
            "no folders".to_string()
        } else {
            client
                .allowed_folders
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!(
            "  {} profile={} tools={} folders={}",
            client.name,
            client.profile.as_deref().unwrap_or("custom"),
            client.tool_count(),
            folders
        );
    }
    Ok(())
}

fn hash_token() -> Result<(), String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())?;
    let token = input.trim();
    if token.is_empty() {
        return Err(
            "no token on stdin (pipe it in: echo -n TOKEN | remote-pc-mcp-rs hash-token)".into(),
        );
    }
    println!("{}", hash_token_hex(token));
    Ok(())
}

fn install() -> Result<(), String> {
    println!("{}", platform::set_autostart(true)?);
    Ok(())
}

fn uninstall() -> Result<(), String> {
    println!("{}", platform::set_autostart(false)?);
    println!(
        "To stop a running server, press Ctrl+C in its console window, or Stop in the app window."
    );
    println!(
        "Config and audit log next to the exe were left in place; delete them by hand if wanted."
    );
    Ok(())
}

#[cfg(windows)]
fn run_gui() -> Result<(), String> {
    remote_pc_mcp_rs::gui::run()
}

#[cfg(not(windows))]
fn run_gui() -> Result<(), String> {
    println!("The window is Windows-only; starting the server headless instead.");
    run_server()
}

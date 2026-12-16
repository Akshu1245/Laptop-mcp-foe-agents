//! The window. Double-click the exe: server starts, two codes are ready
//! to copy. Clean and calm, no gradients, keyboard-reachable buttons.

use crate::audit::AuditLog;
use crate::config::{generate_token, hash_token_hex, Client, Config};
use crate::pairing;
use crate::platform;
use crate::server::build_app_shared;
use crate::setup::load_or_create_config;
use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub fn run() -> Result<(), String> {
    let (config, config_path, _fresh) = load_or_create_config()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([600.0, 780.0])
            .with_min_inner_size([480.0, 560.0])
            .with_title("remote-pc-mcp-rs"),
        ..Default::default()
    };
    eframe::run_native(
        "remote-pc-mcp-rs",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::ThemePreference::System);
            Ok(Box::new(App::new(config, config_path)))
        }),
    )
    .map_err(|e| e.to_string())
}

struct ServerHandle {
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    error: Arc<RwLock<Option<String>>>,
}

impl ServerHandle {
    fn running(&self) -> bool {
        self.thread
            .as_ref()
            .map(|t| !t.is_finished())
            .unwrap_or(false)
    }
}

struct App {
    config: Arc<RwLock<Config>>,
    config_path: PathBuf,
    server: Option<ServerHandle>,
    serve_address: Option<String>,
    serve_checked: bool,
    serve_message: Option<String>,
    show_token: bool,
    copied_note: Option<String>,
    autostart: bool,
    activity: Vec<String>,
    activity_loaded_at: std::time::Instant,
    new_client_name: String,
    new_client_profile: String,
    new_client_folder: String,
    created_client_token: Option<(String, String)>,
    status_note: Option<String>,
}

impl App {
    fn new(config: Config, config_path: PathBuf) -> App {
        let mut app = App {
            config: Arc::new(RwLock::new(config)),
            config_path,
            server: None,
            serve_address: None,
            serve_checked: false,
            serve_message: None,
            show_token: false,
            copied_note: None,
            autostart: platform::autostart_enabled(),
            activity: Vec::new(),
            activity_loaded_at: std::time::Instant::now() - std::time::Duration::from_secs(10),
            new_client_name: String::new(),
            new_client_profile: "standard".to_string(),
            new_client_folder: String::new(),
            created_client_token: None,
            status_note: None,
        };
        app.start_server();
        app.refresh_serve();
        app
    }

    fn port(&self) -> u16 {
        self.config.read().map(|c| c.port).unwrap_or(8765)
    }

    fn bind(&self) -> String {
        self.config
            .read()
            .map(|c| c.bind.clone())
            .unwrap_or_else(|_| "127.0.0.1".to_string())
    }

    fn address(&self) -> String {
        match &self.serve_address {
            Some(addr) => addr.clone(),
            None => format!("http://{}:{}", self.bind(), self.port()),
        }
    }

    fn simple_token(&self) -> Option<String> {
        self.config.read().ok().and_then(|c| c.single_token.clone())
    }

    fn current_profile(&self) -> String {
        self.config
            .read()
            .ok()
            .and_then(|c| c.profile.clone())
            .unwrap_or_else(|| "full".to_string())
    }

    fn start_server(&mut self) {
        if self.server.as_ref().map(|s| s.running()).unwrap_or(false) {
            return;
        }
        let (bind, port, audit_path) = match self.config.read() {
            Ok(c) => (c.bind.clone(), c.port, c.audit_log.clone()),
            Err(_) => return,
        };
        let audit = match AuditLog::open(audit_path.as_ref()) {
            Ok(a) => a,
            Err(e) => {
                self.status_note = Some(e);
                return;
            }
        };
        let app = build_app_shared(self.config.clone(), audit);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let error = Arc::new(RwLock::new(None));
        let error_thread = error.clone();
        let thread = std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    if let Ok(mut slot) = error_thread.write() {
                        *slot = Some(e.to_string());
                    }
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::bind((bind.as_str(), port)).await {
                    Ok(l) => l,
                    Err(e) => {
                        if let Ok(mut slot) = error_thread.write() {
                            *slot = Some(format!("bind {bind}:{port}: {e}"));
                        }
                        return;
                    }
                };
                let _ = axum::serve(listener, app)
                    .with_graceful_shutdown(async {
                        let _ = rx.await;
                    })
                    .await;
            });
        });
        self.server = Some(ServerHandle {
            shutdown: Some(tx),
            thread: Some(thread),
            error,
        });
    }

    fn stop_server(&mut self) {
        if let Some(mut handle) = self.server.take() {
            if let Some(tx) = handle.shutdown.take() {
                let _ = tx.send(());
            }
            if let Some(thread) = handle.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn refresh_serve(&mut self) {
        self.serve_address = pairing::detect_serve_address();
        self.serve_checked = true;
    }

    fn refresh_activity(&mut self) {
        if self.activity_loaded_at.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.activity_loaded_at = std::time::Instant::now();
        let path = self.config.read().ok().and_then(|c| c.audit_log.clone());
        let Some(path) = path else { return };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        self.activity = text
            .lines()
            .rev()
            .take(12)
            .map(|line| {
                let v: serde_json::Value =
                    serde_json::from_str(line).unwrap_or(serde_json::Value::Null);
                format!(
                    "{}  {}  {}  {}",
                    v["ts"].as_str().unwrap_or(""),
                    v["client"].as_str().unwrap_or(""),
                    v["tool"].as_str().unwrap_or(""),
                    v["outcome"].as_str().unwrap_or("")
                )
            })
            .collect();
    }

    fn set_profile(&mut self, profile: &str) {
        let result = self
            .config
            .write()
            .map_err(|_| "config lock".to_string())
            .and_then(|mut cfg| {
                cfg.set_simple_profile(profile)?;
                cfg.save(&self.config_path)
            });
        self.status_note = match result {
            Ok(()) => Some(format!("Access profile: {profile} (applied now)")),
            Err(e) => Some(format!("Could not apply profile: {e}")),
        };
    }

    fn add_client(&mut self) {
        let name = self.new_client_name.trim().to_string();
        if name.is_empty() {
            self.status_note = Some("Give the client a name first.".to_string());
            return;
        }
        let token = generate_token();
        let folder = self.new_client_folder.trim().to_string();
        let mut client = Client {
            name: name.clone(),
            token_sha256: hash_token_hex(&token),
            profile: Some(self.new_client_profile.clone()),
            allowed_folders: if folder.is_empty() {
                Vec::new()
            } else {
                vec![PathBuf::from(&folder)]
            },
            allowed_tools: Vec::new(),
            jail_roots: Vec::new(),
            token_hash: [0u8; 32],
            no_jail: false,
            is_simple: false,
        };
        let result = self
            .config
            .write()
            .map_err(|_| "config lock".to_string())
            .and_then(|mut cfg| {
                if cfg.clients.iter().any(|c| c.name == name) {
                    return Err(format!("client '{name}' already exists"));
                }
                cfg.clients.push(client.clone());
                cfg.prepare()?;
                // prepare() rebuilt jail roots on its copy; mirror back.
                if let Some(added) = cfg.clients.iter().find(|c| c.name == name) {
                    client = added.clone();
                }
                cfg.save(&self.config_path)
            });
        match result {
            Ok(()) => {
                self.created_client_token = Some((name, token));
                self.new_client_name.clear();
                self.status_note = Some("Client added. Copy its token now; it is stored hashed and cannot be shown again.".to_string());
            }
            Err(e) => self.status_note = Some(format!("Could not add client: {e}")),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.refresh_activity();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(2));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.header(ui);
                ui.separator();
                self.two_codes(ui);
                ui.separator();
                self.steps(ui);
                ui.separator();
                self.profile_selector(ui);
                ui.separator();
                self.autostart_toggle(ui);
                ui.separator();
                self.activity_view(ui);
                ui.separator();
                self.advanced_clients(ui);
                if let Some(note) = &self.status_note {
                    ui.separator();
                    ui.label(note);
                }
            });
        });
    }
}

impl App {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("remote-pc-mcp-rs");
            let running = self.server.as_ref().map(|s| s.running()).unwrap_or(false);
            if running {
                ui.label(format!("Running on port {}", self.port()));
                if ui.button("Stop").clicked() {
                    self.stop_server();
                }
            } else {
                ui.label("Stopped");
                if ui.button("Start").clicked() {
                    self.start_server();
                }
            }
        });
        if let Some(handle) = &self.server {
            if let Ok(slot) = handle.error.read() {
                if let Some(err) = &*slot {
                    ui.label(format!("Server error: {err}"));
                }
            }
        }
        ui.label(
            "Your agent's hands on this PC. Copy the two codes, paste them into your agent, done.",
        );
    }

    fn two_codes(&mut self, ui: &mut egui::Ui) {
        ui.heading("Your two codes");
        let address = self.address();
        ui.label("Code 1: server address");
        ui.horizontal(|ui| {
            ui.monospace(&address);
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(format!("{address}/mcp"));
                self.copied_note = Some("Address copied.".to_string());
            }
        });
        if let Some(serve) = &self.serve_address {
            if let Some(machine) = pairing::machine_name(serve) {
                ui.label(format!(
                    "Reachable inside your tailnet only (machine: {machine})."
                ));
            }
        } else if self.serve_checked {
            ui.label(
                "Tailscale Serve is not set up yet, so this address only works on this PC. \
                 Enable Serve to let your agent reach it through your tailnet.",
            );
            if ui.button("Enable Tailscale Serve").clicked() {
                match pairing::enable_serve(self.port()) {
                    Ok(addr) => {
                        self.serve_address = Some(addr);
                        self.serve_message = Some("Serve is on.".to_string());
                    }
                    Err(msg) => self.serve_message = Some(msg),
                }
            }
            if ui.button("Check again").clicked() {
                self.refresh_serve();
            }
            if let Some(msg) = &self.serve_message {
                ui.label(msg);
                if let Some(link) = pairing::parse_enable_link(msg) {
                    ui.hyperlink_to("Open the Serve enable page", link);
                    ui.label(
                        "Open it signed in as the same Tailscale account as this PC. \
                         A different account fails silently.",
                    );
                }
            }
        }

        ui.add_space(8.0);
        ui.label("Code 2: token");
        match self.simple_token() {
            Some(token) => {
                ui.horizontal(|ui| {
                    if self.show_token {
                        ui.monospace(&token);
                    } else {
                        ui.monospace("••••••••••••••••••••••••••••••••");
                    }
                    if ui
                        .button(if self.show_token { "Hide" } else { "Show" })
                        .clicked()
                    {
                        self.show_token = !self.show_token;
                    }
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(token.clone());
                        self.copied_note = Some("Token copied.".to_string());
                    }
                });
                if ui.button("Copy both codes").clicked() {
                    ui.ctx().copy_text(pairing::pairing_block(&address, &token));
                    self.copied_note = Some("Both codes copied.".to_string());
                }
            }
            None => {
                ui.label(
                    "No simple token in config (per-client tokens only). \
                     Use the advanced section below.",
                );
            }
        }
        if let Some(note) = &self.copied_note {
            ui.label(note);
        }
    }

    fn steps(&mut self, ui: &mut egui::Ui) {
        ui.heading("Connect your agent");
        ui.label("1. Approve your agent in Tailscale, signed in as the same account as this PC.");
        ui.label("2. Paste the two codes into your agent (Muse secure form or MCP config).");
    }

    fn profile_selector(&mut self, ui: &mut egui::Ui) {
        ui.heading("Access profile");
        let current = self.current_profile();
        let options = [
            (
                "full",
                "Full",
                "Everything. All tools, no folder limit. Hand the whole PC to your agent.",
            ),
            (
                "standard",
                "Standard",
                "Shell, files and processes inside your home folder. No screen or mouse control.",
            ),
            (
                "restricted",
                "Restricted",
                "Read files and system info only. No shell, so the folder limit is a hard wall.",
            ),
        ];
        for (value, label, blurb) in options {
            ui.horizontal(|ui| {
                if ui.radio(current == value, label).clicked() && current != value {
                    self.set_profile(value);
                }
                ui.label(blurb);
            });
        }
    }

    fn autostart_toggle(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut enabled = self.autostart;
            if ui
                .checkbox(&mut enabled, "Start automatically when I sign in")
                .changed()
            {
                match platform::set_autostart(enabled) {
                    Ok(msg) => {
                        self.autostart = enabled;
                        self.status_note = Some(msg);
                    }
                    Err(e) => self.status_note = Some(e),
                }
            }
        });
    }

    fn activity_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Recent activity");
        if self.activity.is_empty() {
            ui.label("Nothing yet. Agent actions will appear here.");
        } else {
            for line in &self.activity {
                ui.monospace(line);
            }
        }
    }

    fn advanced_clients(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Advanced: per-client tokens")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(
                    "One token per agent, each with its own profile and folder. \
                     Tokens are stored hashed; copy each one when it is created.",
                );
                let clients: Vec<(String, String, usize)> = self
                    .config
                    .read()
                    .map(|cfg| {
                        cfg.clients
                            .iter()
                            .map(|c| {
                                (
                                    c.name.clone(),
                                    c.profile.clone().unwrap_or_else(|| "custom".into()),
                                    c.tool_count(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (name, profile, tools) in clients {
                    ui.label(format!("{name}  profile={profile}  tools={tools}"));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.text_edit_singleline(&mut self.new_client_name);
                });
                ui.horizontal(|ui| {
                    ui.label("Profile:");
                    for profile in ["full", "standard", "restricted"] {
                        if ui
                            .radio(self.new_client_profile == profile, profile)
                            .clicked()
                        {
                            self.new_client_profile = profile.to_string();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Folder (standard/restricted):");
                    ui.text_edit_singleline(&mut self.new_client_folder);
                });
                if ui.button("Add client").clicked() {
                    self.add_client();
                }
                if let Some((name, token)) = self.created_client_token.clone() {
                    ui.label(format!("Token for {name} (shown once):"));
                    ui.horizontal(|ui| {
                        ui.monospace(&token);
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(token.clone());
                            self.copied_note = Some("Client token copied.".to_string());
                        }
                    });
                }
            });
    }
}

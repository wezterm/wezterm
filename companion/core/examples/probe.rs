//! Connects to a wezterm instance the way the Android app does and
//! prints what the app would be told. Useful for developing the
//! attention heuristics against real sessions.
//!
//! ```console
//! $ cargo run -p wezterm-companion-core --example probe -- \
//!     --host my-mac --user me --key ~/.ssh/id_ed25519 [--cert ~/.ssh/id_ed25519-cert.pub]
//! ```
//!
//! While running, type `<pane-id> <text>` and press Enter to send
//! text followed by Enter to a pane, or `<pane-id> !<n>` to pick option
//! `n` (1-based) of that pane's current attention.

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::{Arc, Mutex};
use wezterm_companion_core::*;

struct Printer {
    attention: Arc<Mutex<HashMap<u64, Attention>>>,
    trust: bool,
}

impl CompanionListener for Printer {
    fn on_status(&self, status: ConnectionStatus) {
        println!(
            "[status] {:?} {}",
            status.state,
            status.detail.unwrap_or_default()
        );
    }
    fn verify_host_key(&self, message: String) -> bool {
        println!(
            "[host] {message} -> {}",
            if self.trust {
                "trusting"
            } else {
                "rejecting (pass --trust)"
            }
        );
        self.trust
    }
    fn on_panes(&self, panes: Vec<PaneSummary>) {
        for p in panes {
            println!(
                "[pane {}] {:?} {:?} | {}",
                p.pane_id, p.status, p.title, p.last_line
            );
        }
    }
    fn on_screen(&self, screen: PaneScreen) {
        println!("[screen {}] {} lines", screen.pane_id, screen.lines.len());
    }
    fn on_attention(&self, attention: Attention) {
        println!(
            "[attention {}] {:?}: {}",
            attention.pane_id, attention.kind, attention.prompt
        );
        for line in &attention.context {
            println!("    | {line}");
        }
        for (idx, option) in attention.options.iter().enumerate() {
            println!(
                "    {}{}. {}",
                if option.selected { ">" } else { " " },
                idx + 1,
                option.label
            );
        }
        self.attention
            .lock()
            .unwrap()
            .insert(attention.pane_id, attention);
    }
    fn on_attention_cleared(&self, pane_id: u64) {
        println!("[cleared {pane_id}]");
        self.attention.lock().unwrap().remove(&pane_id);
    }
    fn on_alert(&self, alert: PaneAlert) {
        println!(
            "[alert {}] {:?} {:?} {}",
            alert.pane_id, alert.kind, alert.title, alert.body
        );
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let host = arg(&args, "--host").unwrap_or_else(|| "localhost".into());
    let key_path = arg(&args, "--key").expect("--key is required");
    let work = std::env::temp_dir().join("companion-probe");
    std::fs::create_dir_all(&work)?;

    let config = ConnectionConfig {
        host,
        port: arg(&args, "--port")
            .map(|p| p.parse())
            .transpose()?
            .unwrap_or(22),
        username: arg(&args, "--user").unwrap_or_else(|| std::env::var("USER").unwrap_or_default()),
        private_key: std::fs::read_to_string(&key_path)?,
        passphrase: arg(&args, "--passphrase"),
        certificate: arg(&args, "--cert")
            .map(std::fs::read_to_string)
            .transpose()?,
        password: None,
        known_hosts_path: arg(&args, "--known-hosts")
            .unwrap_or_else(|| work.join("known_hosts").to_string_lossy().into()),
        work_dir: work.to_string_lossy().into(),
        remote_wezterm_path: arg(&args, "--wezterm").unwrap_or_default(),
        prefer_mux: args.iter().any(|a| a == "--prefer-mux"),
        client_name: "companion-probe".into(),
        idle_after_secs: arg(&args, "--idle")
            .map(|p| p.parse())
            .transpose()?
            .unwrap_or(10),
        suppress_when_active_secs: arg(&args, "--suppress")
            .map(|p| p.parse())
            .transpose()?
            .unwrap_or(0),
    };

    let attention = Arc::new(Mutex::new(HashMap::new()));
    let companion = HostConnection::new(
        config,
        Box::new(Printer {
            attention: Arc::clone(&attention),
            trust: args.iter().any(|a| a == "--trust"),
        }),
    );
    companion.start();

    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let Some((pane, rest)) = line.split_once(' ') else {
            continue;
        };
        let pane: u64 = pane.parse()?;
        let result = if let Some(n) = rest.strip_prefix('!') {
            let n: usize = n.trim().parse()?;
            let actions = attention
                .lock()
                .unwrap()
                .get(&pane)
                .and_then(|a| a.options.get(n - 1))
                .map(|o| o.actions.clone());
            match actions {
                Some(actions) => companion.send(pane, actions),
                None => {
                    println!("no option {n} for pane {pane}");
                    Ok(())
                }
            }
        } else {
            companion.send_text(pane, rest.to_string(), true)
        };
        if let Err(err) = result {
            println!("send failed: {err}");
        }
    }
    companion.stop();
    Ok(())
}

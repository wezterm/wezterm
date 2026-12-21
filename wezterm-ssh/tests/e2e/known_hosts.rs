use crate::sshd::*;
use assert_fs::prelude::*;
use std::path::{Path, PathBuf};
use wezterm_ssh::{ConfigMap, Session, SessionEvent};

fn base_config_for_sshd(sshd: &Sshd) -> ConfigMap {
    let mut config = ConfigMap::new();
    config.insert("hostname".to_string(), "localhost".to_string());
    config.insert("port".to_string(), sshd.port.to_string());
    config.insert("wezterm_ssh_verbose".to_string(), "true".to_string());
    config.insert(
        "identityagent".to_string(),
        format!("{}", sshd.tmp.join("agent.sock").display()),
    );
    config.insert("user".to_string(), whoami::username());
    config.insert("identitiesonly".to_string(), "yes".to_string());
    config.insert(
        "pubkeyacceptedtypes".to_string(),
        "ssh-rsa,ssh-ed25519,\
         rsa-sha2-512,rsa-sha2-256,ecdsa-sha2-nistp521,\
         ecdsa-sha2-nistp384,ecdsa-sha2-nistp256"
            .to_string(),
    );
    config.insert(
        "identityfile".to_string(),
        sshd.tmp
            .child("id_rsa")
            .path()
            .to_str()
            .expect("Failed to get string path for id_rsa")
            .to_string(),
    );
    config
}

fn write_known_hosts_entry(dest: &Path, sshd: &Sshd, pubkey_name: &str) {
    let pubkey = std::fs::read_to_string(sshd.tmp.child(pubkey_name).path())
        .expect("Failed to read sshd public key");
    let entry = format!("[localhost]:{} {}\n", sshd.port, pubkey.trim());
    std::fs::write(dest, entry).expect("Failed to write known_hosts entry");
}

#[derive(Debug, PartialEq, Eq)]
enum ConnectOutcome {
    Authenticated,
    HostVerify,
    HostVerificationFailed(Option<PathBuf>),
}

fn connect_outcome(config: ConfigMap) -> ConnectOutcome {
    smol::block_on(async {
        let (_session, events) = Session::connect(config).expect("Failed to connect to sshd");
        while let Ok(event) = events.recv().await {
            match event {
                SessionEvent::Banner(banner) => {
                    if let Some(banner) = banner {
                        log::trace!("{}", banner);
                    }
                }
                SessionEvent::Authenticate(auth) => {
                    let answers = vec![String::new(); auth.prompts.len()];
                    auth.answer(answers)
                        .await
                        .expect("Failed to send authenticate response");
                }
                SessionEvent::HostVerify(verify) => {
                    let _ = verify.answer(false).await;
                    return ConnectOutcome::HostVerify;
                }
                SessionEvent::HostVerificationFailed(failed) => {
                    return ConnectOutcome::HostVerificationFailed(failed.file);
                }
                SessionEvent::Error(err) => {
                    panic!("Unexpected session error: {}", err);
                }
                SessionEvent::Authenticated => {
                    return ConnectOutcome::Authenticated;
                }
            }
        }
        panic!("Event stream closed before reaching a connection outcome");
    })
}

#[test]
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), ignore)]
#[cfg_attr(not(feature = "libssh-rs"), ignore)]
fn user_known_hosts_escapes_percent() {
    if !sshd_available() {
        return;
    }
    // Verify literal '%' in UserKnownHostsFile paths is escaped before passing to libssh.
    let sshd = Sshd::spawn(Default::default()).unwrap();
    let known_hosts = sshd.tmp.child("100%_user_known_hosts");
    write_known_hosts_entry(known_hosts.path(), &sshd, "ssh_host_rsa_key.pub");

    let mut config = base_config_for_sshd(&sshd);
    config.insert(
        "userknownhostsfile".to_string(),
        known_hosts
            .path()
            .to_str()
            .expect("Failed to get string path for user_known_hosts")
            .to_string(),
    );

    assert_eq!(connect_outcome(config), ConnectOutcome::Authenticated);
}

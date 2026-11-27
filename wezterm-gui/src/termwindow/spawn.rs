use crate::spawn::SpawnWhere;
use config::keyassignment::{SpawnCommand, SpawnTabDomain};
use config::{LastTabCloseSpawnDomain, TermConfig};
use mux::activity::Activity;
use mux::domain::{DomainId, DomainState};
use mux::Mux;
use std::path::PathBuf;
use std::sync::Arc;

impl super::TermWindow {
    pub fn spawn_command(&self, spawn: &SpawnCommand, spawn_where: SpawnWhere) {
        let size = if spawn_where == SpawnWhere::NewWindow {
            self.config.initial_size(
                self.dimensions.dpi as u32,
                crate::cell_pixel_dims(&self.config, self.dimensions.dpi as f64).ok(),
            )
        } else {
            self.terminal_size
        };
        let term_config = Arc::new(TermConfig::with_config(self.config.clone()));

        crate::spawn::spawn_command_impl(
            spawn,
            spawn_where,
            size,
            Some(self.mux_window_id),
            term_config,
        )
    }

    pub fn spawn_tab(&mut self, domain: &SpawnTabDomain) {
        self.spawn_command(
            &SpawnCommand {
                domain: domain.clone(),
                ..Default::default()
            },
            SpawnWhere::NewTab,
        );
    }

    pub fn respawn_last_tab(&mut self, activity: Activity) {
        let mux = Mux::get();
        let mux_window_id = self.mux_window_id;
        let size = self.terminal_size;
        let term_config = Arc::new(TermConfig::with_config(self.config.clone()));
        let local_domain_id = mux.get_domain_by_name("local").map(|d| d.domain_id());

        let candidate = match config::configuration().last_tab_close_spawn_domain {
            LastTabCloseSpawnDomain::DefaultDomain => None,
            LastTabCloseSpawnDomain::ClosedPaneDomain => mux
                .get_window(mux_window_id)
                .and_then(|w| w.last_closed_pane().cloned())
                .and_then(|ctx| Some((mux.get_domain(ctx.domain_id)?, ctx.cwd))),
        };
        let (domain, cwd) = candidate.unwrap_or_else(|| (mux.default_domain(), None));

        let target = if domain.state() == DomainState::Attached {
            Some((domain.domain_id(), cwd))
        } else {
            local_domain_id.map(|id| (id, None))
        };

        fn make_spawn(domain_id: DomainId, cwd: Option<String>) -> SpawnCommand {
            SpawnCommand {
                domain: SpawnTabDomain::DomainId(domain_id),
                cwd: cwd.map(PathBuf::from),
                ..Default::default()
            }
        }

        promise::spawn::spawn(async move {
            let result = match target {
                Some((domain_id, cwd)) => {
                    let result = crate::spawn::spawn_command_internal(
                        make_spawn(domain_id, cwd),
                        SpawnWhere::NewTab,
                        size,
                        Some(mux_window_id),
                        Arc::clone(&term_config),
                    )
                    .await;
                    match (&result, local_domain_id) {
                        (Err(err), Some(local_id))
                            if domain_id != local_id
                                && Mux::get().get_window(mux_window_id).is_some() =>
                        {
                            log::warn!(
                                "last_tab_close_behavior: failed to spawn replacement tab \
                                 ({err:#}); retrying in the local domain"
                            );
                            crate::spawn::spawn_command_internal(
                                make_spawn(local_id, None),
                                SpawnWhere::NewTab,
                                size,
                                Some(mux_window_id),
                                term_config,
                            )
                            .await
                        }
                        _ => result,
                    }
                }
                None => Err(anyhow::anyhow!(
                    "domain `{}` is not attached and there is no local domain",
                    domain.domain_name()
                )),
            };

            if let Err(err) = result {
                log::error!("last_tab_close_behavior: failed to spawn replacement tab: {err:#}");
                Mux::get().kill_window(mux_window_id);
            }
            drop(activity);
        })
        .detach();
    }
}

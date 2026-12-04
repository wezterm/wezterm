use crate::pane::PaneId;
use crate::window::WindowId;
use config::configuration;
use config::keyassignment::BroadcastMode;
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

pub const GREEK_ALPHABET: &[&str; 24] = &[
    "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa",
    "Lambda", "Mu", "Nu", "Xi", "Omicron", "Pi", "Rho", "Sigma", "Tau", "Upsilon", "Phi", "Chi",
    "Psi", "Omega",
];

static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BroadcastRole {
    Transmit,
    Receive,
    Inactive,
}

pub fn format_terminal_number(index_1based: usize, total: usize, padded: bool) -> String {
    if !padded {
        return index_1based.to_string();
    }
    let width = total.to_string().len().max(2);
    format!("{:0width$}", index_1based, width = width)
}

#[derive(Debug)]
pub struct GroupManager {
    groups: Vec<String>,
    pane_groups: HashMap<PaneId, String>,
    broadcast_mode: BroadcastMode,
    split_to_group: bool,
    autoclean_groups: bool,
    focused_window_id: Option<WindowId>,
}

impl GroupManager {
    pub fn new(
        broadcast_mode: BroadcastMode,
        split_to_group: bool,
        autoclean_groups: bool,
    ) -> Self {
        Self {
            groups: Vec::new(),
            pane_groups: HashMap::new(),
            broadcast_mode,
            split_to_group,
            autoclean_groups,
            focused_window_id: None,
        }
    }

    pub fn from_config() -> Self {
        let cfg = configuration();
        Self::new(
            cfg.broadcast_default,
            cfg.split_to_group,
            cfg.autoclean_groups,
        )
    }

    pub fn broadcast_mode(&self) -> BroadcastMode {
        self.broadcast_mode
    }

    pub fn set_broadcast_mode(&mut self, mode: BroadcastMode) -> bool {
        if self.broadcast_mode == mode {
            return false;
        }
        self.broadcast_mode = mode;
        true
    }

    pub fn split_to_group(&self) -> bool {
        self.split_to_group
    }

    pub fn set_split_to_group(&mut self, value: bool) -> bool {
        if self.split_to_group == value {
            return false;
        }
        self.split_to_group = value;
        true
    }

    pub fn toggle_split_to_group(&mut self) -> bool {
        self.split_to_group = !self.split_to_group;
        self.split_to_group
    }

    pub fn autoclean_groups(&self) -> bool {
        self.autoclean_groups
    }

    pub fn set_autoclean_groups(&mut self, value: bool) -> bool {
        if self.autoclean_groups == value {
            return false;
        }
        self.autoclean_groups = value;
        if self.autoclean_groups {
            self.hoover_groups();
        }
        true
    }

    pub fn toggle_autoclean_groups(&mut self) -> bool {
        self.autoclean_groups = !self.autoclean_groups;
        if self.autoclean_groups {
            self.hoover_groups();
        }
        self.autoclean_groups
    }

    pub fn list_groups(&self) -> Vec<String> {
        self.groups.clone()
    }

    pub fn pane_group(&self, pane_id: PaneId) -> Option<String> {
        self.pane_groups.get(&pane_id).cloned()
    }

    pub fn panes_in_group(&self, group: &str) -> Vec<PaneId> {
        let mut panes: Vec<PaneId> = self
            .pane_groups
            .iter()
            .filter_map(|(&pid, g)| if g == group { Some(pid) } else { None })
            .collect();
        panes.sort_unstable();
        panes
    }

    pub fn has_active_grouping(&self) -> bool {
        !self.groups.is_empty() || self.broadcast_mode != BroadcastMode::Off
    }

    pub fn generate_group_name(&self) -> String {
        let used: HashSet<&str> = self.groups.iter().map(|s| s.as_str()).collect();
        let unused: Vec<&str> = GREEK_ALPHABET
            .iter()
            .copied()
            .filter(|name| !used.contains(name))
            .collect();

        let state = RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u64(RANDOM_COUNTER.fetch_add(1, Ordering::Relaxed));
        let seed = hasher.finish() as usize;

        if !unused.is_empty() {
            return unused[seed % unused.len()].to_string();
        }

        for n in 2usize.. {
            let start = seed % GREEK_ALPHABET.len();
            for offset in 0..GREEK_ALPHABET.len() {
                let candidate = format!(
                    "{} {}",
                    GREEK_ALPHABET[(start + offset) % GREEK_ALPHABET.len()],
                    n
                );
                if !used.contains(candidate.as_str()) {
                    return candidate;
                }
            }
        }
        unreachable!("infinite suffix search always finds an unused group name")
    }

    fn ensure_group_registered(&mut self, name: &str) {
        if !self.groups.iter().any(|g| g == name) {
            self.groups.push(name.to_string());
        }
    }

    pub fn create_group(&mut self, name: Option<String>) -> String {
        let resolved = name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.generate_group_name());
        self.ensure_group_registered(&resolved);
        resolved
    }

    pub fn set_pane_group(&mut self, pane_id: PaneId, group: Option<String>) -> bool {
        let normalized = group.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let existing = self.pane_groups.get(&pane_id).cloned();
        if existing == normalized {
            if let Some(ref g) = normalized {
                self.ensure_group_registered(g);
            }
            return false;
        }

        match normalized {
            Some(g) => {
                self.ensure_group_registered(&g);
                self.pane_groups.insert(pane_id, g);
            }
            None => {
                self.pane_groups.remove(&pane_id);
            }
        }

        if self.autoclean_groups {
            self.hoover_groups();
        }
        true
    }

    pub fn rename_group(&mut self, old_name: &str, new_name: String) -> bool {
        let new_trimmed = new_name.trim().to_string();
        if new_trimmed.is_empty() {
            return self.remove_group(old_name);
        }
        if old_name == new_trimmed {
            return false;
        }
        let exists = self.groups.iter().any(|g| g == old_name)
            || self.pane_groups.values().any(|g| g == old_name);
        if !exists {
            return false;
        }

        for group in self.pane_groups.values_mut() {
            if group == old_name {
                *group = new_trimmed.clone();
            }
        }

        let new_already_listed = self.groups.iter().any(|g| g == &new_trimmed);
        if new_already_listed {
            self.groups.retain(|g| g != old_name);
        } else if let Some(slot) = self.groups.iter_mut().find(|g| g.as_str() == old_name) {
            *slot = new_trimmed;
        } else {
            self.groups.push(new_trimmed);
        }

        if self.autoclean_groups {
            self.hoover_groups();
        }
        true
    }

    pub fn remove_group(&mut self, name: &str) -> bool {
        let had_panes = self.pane_groups.values().any(|g| g == name);
        let had_group = self.groups.iter().any(|g| g == name);
        if !had_panes && !had_group {
            return false;
        }
        self.pane_groups.retain(|_, g| g != name);
        self.groups.retain(|g| g != name);
        true
    }

    pub fn remove_all_groups(&mut self) -> bool {
        if self.groups.is_empty() && self.pane_groups.is_empty() {
            return false;
        }
        self.groups.clear();
        self.pane_groups.clear();
        true
    }

    pub fn group_panes(
        &mut self,
        pane_ids: &[PaneId],
        preferred_group: Option<String>,
    ) -> Option<String> {
        if pane_ids.is_empty() {
            return None;
        }
        let target = preferred_group
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.generate_group_name());
        self.ensure_group_registered(&target);
        for &pid in pane_ids {
            self.pane_groups.insert(pid, target.clone());
        }
        if self.autoclean_groups {
            self.hoover_groups();
        }
        Some(target)
    }

    pub fn ungroup_panes(&mut self, pane_ids: &[PaneId]) -> bool {
        let mut changed = false;
        for pid in pane_ids {
            if self.pane_groups.remove(pid).is_some() {
                changed = true;
            }
        }
        if changed && self.autoclean_groups {
            self.hoover_groups();
        }
        changed
    }

    pub fn toggle_pane_to_active_group(
        &mut self,
        target_pane_id: PaneId,
        active_pane_id: PaneId,
    ) -> bool {
        let active_group = self.pane_groups.get(&active_pane_id).cloned();
        let target_group = self.pane_groups.get(&target_pane_id).cloned();
        match active_group {
            Some(ag) => {
                if target_group.as_deref() == Some(ag.as_str()) {
                    self.set_pane_group(target_pane_id, None)
                } else {
                    self.set_pane_group(target_pane_id, Some(ag))
                }
            }
            None => {
                if target_group.is_some() {
                    self.set_pane_group(target_pane_id, None)
                } else {
                    let g = self.create_group(None);
                    let mut changed = self.set_pane_group(active_pane_id, Some(g.clone()));
                    if target_pane_id != active_pane_id {
                        changed |= self.set_pane_group(target_pane_id, Some(g));
                    }
                    changed
                }
            }
        }
    }

    pub fn toggle_group_to_active_group(
        &mut self,
        target_pane_id: PaneId,
        active_pane_id: PaneId,
    ) -> bool {
        let target_group = self.pane_groups.get(&target_pane_id).cloned();
        let target_panes = match target_group.as_deref() {
            Some(tg) => self.panes_in_group(tg),
            None => vec![target_pane_id],
        };
        let active_group = self.pane_groups.get(&active_pane_id).cloned();
        match active_group {
            Some(ag) => {
                if target_group.as_deref() == Some(ag.as_str()) {
                    self.ungroup_panes(&target_panes)
                } else {
                    self.group_panes(&target_panes, Some(ag)).is_some()
                }
            }
            None => {
                if target_group.is_some() {
                    self.ungroup_panes(&target_panes)
                } else {
                    let g = self.create_group(None);
                    if target_pane_id != active_pane_id {
                        self.group_panes(&[active_pane_id, target_pane_id], Some(g))
                            .is_some()
                    } else {
                        self.set_pane_group(active_pane_id, Some(g))
                    }
                }
            }
        }
    }

    pub fn on_pane_removed(&mut self, pane_id: PaneId) -> bool {
        let removed = self.pane_groups.remove(&pane_id).is_some();
        let mut hoovered = false;
        if self.autoclean_groups {
            hoovered = self.hoover_groups();
        }
        removed || hoovered
    }

    pub fn on_pane_split(&mut self, parent_pane_id: PaneId, new_pane_id: PaneId) -> bool {
        if !self.split_to_group {
            return false;
        }
        let Some(parent_group) = self.pane_groups.get(&parent_pane_id).cloned() else {
            return false;
        };
        self.set_pane_group(new_pane_id, Some(parent_group))
    }

    pub fn hoover_groups(&mut self) -> bool {
        let active: HashSet<&str> = self.pane_groups.values().map(|s| s.as_str()).collect();
        let before = self.groups.len();
        self.groups.retain(|g| active.contains(g.as_str()));
        self.groups.len() != before
    }

    pub fn would_receive_broadcast(&self, broadcaster: PaneId, candidate: PaneId) -> bool {
        if broadcaster == candidate {
            return false;
        }
        match self.broadcast_mode {
            BroadcastMode::Off => false,
            BroadcastMode::All => true,
            BroadcastMode::Group => match (
                self.pane_groups.get(&broadcaster),
                self.pane_groups.get(&candidate),
            ) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            },
        }
    }

    pub fn role_for_pane(
        &self,
        pane_id: PaneId,
        broadcaster: Option<PaneId>,
    ) -> BroadcastRole {
        match broadcaster {
            Some(bp) if bp == pane_id => BroadcastRole::Transmit,
            Some(bp) if self.would_receive_broadcast(bp, pane_id) => BroadcastRole::Receive,
            _ => BroadcastRole::Inactive,
        }
    }

    pub fn set_focused_window(&mut self, window_id: WindowId, focused: bool) -> bool {
        if focused {
            if self.focused_window_id == Some(window_id) {
                return false;
            }
            self.focused_window_id = Some(window_id);
            true
        } else if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
            true
        } else {
            false
        }
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.focused_window_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greek_name_generation_unique_and_falls_back_after_24() {
        let mut mgr = GroupManager::new(BroadcastMode::Group, false, false);
        let mut seen = HashSet::new();
        for i in 0..24 {
            let name = mgr.create_group(None);
            assert!(GREEK_ALPHABET.contains(&name.as_str()), "unexpected {}", name);
            assert!(seen.insert(name.clone()), "duplicate {} at step {}", name, i);
        }
        assert_eq!(mgr.list_groups().len(), 24);

        let extra = mgr.create_group(None);
        assert!(extra.ends_with(" 2"), "expected suffix 2, got {}", extra);
        assert!(!seen.contains(&extra));
    }

    #[test]
    fn create_assign_rename_merge_remove_groups() {
        let mut mgr = GroupManager::new(BroadcastMode::Group, false, true);
        let g = mgr.create_group(Some("  Web  ".to_string()));
        assert_eq!(g, "Web");
        assert!(mgr.set_pane_group(1, Some("Web".to_string())));
        assert!(mgr.set_pane_group(2, Some("Web".to_string())));
        assert_eq!(mgr.panes_in_group("Web"), vec![1, 2]);

        // Rename Web -> App
        assert!(mgr.rename_group("Web", "App".to_string()));
        assert_eq!(mgr.pane_group(1).as_deref(), Some("App"));
        assert_eq!(mgr.pane_group(2).as_deref(), Some("App"));
        assert_eq!(mgr.list_groups(), vec!["App".to_string()]);

        // Merge App into Db
        assert!(mgr.set_pane_group(3, Some("Db".to_string())));
        assert!(mgr.rename_group("App", "Db".to_string()));
        assert_eq!(mgr.panes_in_group("Db"), vec![1, 2, 3]);
        assert_eq!(mgr.list_groups(), vec!["Db".to_string()]);

        // Remove single group preserves panes (just ungroups them)
        assert!(mgr.remove_group("Db"));
        assert!(mgr.list_groups().is_empty());
        assert_eq!(mgr.pane_group(1), None);

        // Remove all groups
        assert!(mgr.set_pane_group(1, Some("A".to_string())));
        assert!(mgr.set_pane_group(2, Some("B".to_string())));
        assert!(mgr.remove_all_groups());
        assert!(mgr.list_groups().is_empty());
        assert_eq!(mgr.pane_group(1), None);
        assert_eq!(mgr.pane_group(2), None);
    }

    #[test]
    fn autoclean_groups_behavior() {
        // Autoclean ON
        let mut mgr = GroupManager::new(BroadcastMode::Group, false, true);
        mgr.set_pane_group(1, Some("Alpha".to_string()));
        assert_eq!(mgr.list_groups(), vec!["Alpha".to_string()]);
        mgr.on_pane_removed(1);
        assert!(mgr.list_groups().is_empty());

        // Autoclean OFF retains empty groups until toggled ON
        mgr.set_autoclean_groups(false);
        mgr.set_pane_group(1, Some("Beta".to_string()));
        mgr.on_pane_removed(1);
        assert_eq!(mgr.list_groups(), vec!["Beta".to_string()]);

        assert!(mgr.toggle_autoclean_groups());
        assert!(mgr.list_groups().is_empty());
    }

    #[test]
    fn split_to_group_inherits_only_when_enabled() {
        let mut mgr = GroupManager::new(BroadcastMode::Group, false, true);
        mgr.set_pane_group(10, Some("Alpha".to_string()));
        assert!(!mgr.on_pane_split(10, 11));
        assert_eq!(mgr.pane_group(11), None);

        assert!(mgr.toggle_split_to_group());
        assert!(mgr.on_pane_split(10, 12));
        assert_eq!(mgr.pane_group(12).as_deref(), Some("Alpha"));

        // Ungrouped parent does nothing even with split_to_group on
        assert!(!mgr.on_pane_split(99, 100));
        assert_eq!(mgr.pane_group(100), None);
    }

    #[test]
    fn toggle_pane_and_group_to_active_group() {
        let mut mgr = GroupManager::new(BroadcastMode::Group, false, true);

        // Both ungrouped -> creates new shared group
        assert!(mgr.toggle_pane_to_active_group(2, 1));
        let shared = mgr.pane_group(1).expect("active pane grouped");
        assert_eq!(mgr.pane_group(2).as_deref(), Some(shared.as_str()));

        // Target already in active's group -> removes target
        assert!(mgr.toggle_pane_to_active_group(2, 1));
        assert_eq!(mgr.pane_group(2), None);
        assert_eq!(mgr.pane_group(1).as_deref(), Some(shared.as_str()));

        // Active ungrouped, target grouped -> ungroups target
        mgr.set_pane_group(3, Some("Other".to_string()));
        mgr.set_pane_group(1, None);
        assert!(mgr.toggle_pane_to_active_group(3, 1));
        assert_eq!(mgr.pane_group(3), None);

        // Toggle whole group into active's group
        mgr.set_pane_group(1, Some("Primary".to_string()));
        mgr.set_pane_group(10, Some("Secondary".to_string()));
        mgr.set_pane_group(11, Some("Secondary".to_string()));
        assert!(mgr.toggle_group_to_active_group(10, 1));
        assert_eq!(mgr.pane_group(10).as_deref(), Some("Primary"));
        assert_eq!(mgr.pane_group(11).as_deref(), Some("Primary"));

        // Toggle same group again -> ungroups that group's members
        assert!(mgr.toggle_group_to_active_group(10, 1));
        assert_eq!(mgr.pane_group(1), None);
        assert_eq!(mgr.pane_group(10), None);
        assert_eq!(mgr.pane_group(11), None);
    }

    #[test]
    fn broadcast_roles_across_modes() {
        let mut mgr = GroupManager::new(BroadcastMode::Off, false, true);
        mgr.set_pane_group(1, Some("Alpha".to_string()));
        mgr.set_pane_group(2, Some("Alpha".to_string()));
        mgr.set_pane_group(3, Some("Beta".to_string()));

        // Off mode
        assert!(!mgr.would_receive_broadcast(1, 2));
        assert_eq!(mgr.role_for_pane(1, Some(1)), BroadcastRole::Transmit);
        assert_eq!(mgr.role_for_pane(2, Some(1)), BroadcastRole::Inactive);

        // Group mode
        mgr.set_broadcast_mode(BroadcastMode::Group);
        assert!(mgr.would_receive_broadcast(1, 2));
        assert!(!mgr.would_receive_broadcast(1, 3));
        assert!(!mgr.would_receive_broadcast(1, 4));
        assert_eq!(mgr.role_for_pane(1, Some(1)), BroadcastRole::Transmit);
        assert_eq!(mgr.role_for_pane(2, Some(1)), BroadcastRole::Receive);
        assert_eq!(mgr.role_for_pane(3, Some(1)), BroadcastRole::Inactive);

        // All mode
        mgr.set_broadcast_mode(BroadcastMode::All);
        assert!(mgr.would_receive_broadcast(1, 2));
        assert!(mgr.would_receive_broadcast(1, 3));
        assert!(mgr.would_receive_broadcast(1, 4));
        assert_eq!(mgr.role_for_pane(4, Some(1)), BroadcastRole::Receive);
        assert_eq!(mgr.role_for_pane(4, None), BroadcastRole::Inactive);
    }

    #[test]
    fn format_terminal_number_padded_and_unpadded() {
        assert_eq!(format_terminal_number(1, 1, false), "1");
        assert_eq!(format_terminal_number(12, 12, false), "12");
        assert_eq!(format_terminal_number(1, 4, true), "01");
        assert_eq!(format_terminal_number(9, 12, true), "09");
        assert_eq!(format_terminal_number(12, 12, true), "12");
        assert_eq!(format_terminal_number(5, 100, true), "005");
        assert_eq!(format_terminal_number(100, 100, true), "100");
    }
}

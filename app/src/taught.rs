//! What you taught the app by confirming what it wasn't sure of: icons with
//! the weapon you said they are, and misread names with the player they were.
//! One file next to the matches (`taught.json`), on this PC only.

use std::path::Path;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::lobby::LobbyPlayer;
use crate::text::{name_similarity, norm_alnum};
use crate::weapon::Cut;

/// An icon you named. An empty name: no weapon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Icon {
    pub weapon: String,
    /// `weapon::Cut` as text.
    pub icon: String,
    /// The question it answered ("<match>/<question>").
    pub from: String,
}

/// A name as it was misread, and whose it was.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Name {
    pub read: String,
    pub name: String,
    pub from: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Taught {
    #[serde(default)]
    pub icons: Vec<Icon>,
    #[serde(default)]
    pub names: Vec<Name>,
    /// `icons` as the numbers they're compared by.
    #[serde(skip)]
    known: Vec<(String, Vec<f32>)>,
}

/// Newest last; the oldest go first when there are more.
const MAX: usize = 500;

static CURRENT: RwLock<Option<Arc<Taught>>> = RwLock::new(None);

/// What's known right now, for everything that reads or rebuilds a match.
pub fn current() -> Arc<Taught> {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

fn set(t: Taught) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(t));
}

/// Read the file of this recordings folder, and use it from now on.
pub fn open(root: &Path) {
    let file = root.join(FILE);
    let mut t: Taught = match std::fs::read(&file) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            // Kept aside: the next answer would write over it.
            log::warn!("{}: {e}", file.display());
            let _ = std::fs::rename(&file, file.with_extension("broken.json"));
            Taught::default()
        }),
        Err(_) => Taught::default(),
    };
    t.learn();
    set(t);
}

const FILE: &str = "taught.json";

/// Change it, on disk and for everything that uses it. True if it changed.
pub fn change(root: &Path, f: impl FnOnce(&mut Taught)) -> anyhow::Result<bool> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let old = current();
    let mut t = (*old).clone();
    f(&mut t);
    if t.icons == old.icons && t.names == old.names {
        return Ok(false);
    }
    let over = |n: usize| n.saturating_sub(MAX);
    t.icons.drain(..over(t.icons.len()));
    t.names.drain(..over(t.names.len()));
    t.learn();
    crate::store::write_atomic(&root.join(FILE), &serde_json::to_vec_pretty(&t)?)?;
    set(t);
    Ok(true)
}

fn same_read(a: &str, b: &str) -> bool {
    let key = |s: &str| norm_alnum(s).to_lowercase();
    let k = key(a);
    k.chars().count() >= 3 && k == key(b)
}

impl Taught {
    fn learn(&mut self) {
        self.known = self.icons.iter().filter_map(|i| Some((i.weapon.clone(), Cut::from_text(&i.icon)?.features()?))).collect();
    }

    pub fn icons(&self) -> &[(String, Vec<f32>)] {
        &self.known
    }

    pub fn add_icon(&mut self, weapon: &str, icon: &str, from: &str) {
        self.icons.push(Icon { weapon: weapon.into(), icon: icon.into(), from: from.into() });
        self.learn();
    }

    pub fn add_name(&mut self, read: &str, name: &str, from: &str) {
        // Too short to say anything about another match, or no misread.
        if same_read(read, read) && !same_read(read, name) {
            self.names.push(Name { read: read.trim().into(), name: name.into(), from: from.into() });
        }
    }

    /// Take back what one answer taught.
    pub fn forget(&mut self, from: &str) {
        self.icons.retain(|i| i.from != from);
        self.names.retain(|n| n.from != from);
        self.learn();
    }

    /// Whose misread name this is, if they're in this match, on a team the
    /// colour it was read in doesn't rule out.
    pub fn who(&self, read: &str, slot: Option<&str>, players: &[LobbyPlayer]) -> Option<usize> {
        let played = |s: &str| players.iter().any(|p| p.team.as_deref() == Some(s));
        let slot = slot.filter(|s| played(s));
        self.names.iter().rev().filter(|n| same_read(&n.read, read)).find_map(|n| find_player(&n.name, players).filter(|&i| slot.is_none() || players[i].team.as_deref() == slot))
    }
}

/// The player you meant by a name: a later read can spell them differently.
pub fn find_player(name: &str, players: &[LobbyPlayer]) -> Option<usize> {
    players.iter().position(|p| p.name.eq_ignore_ascii_case(name)).or_else(|| {
        let like = |p: &LobbyPlayer| std::iter::once(&p.name).chain(&p.aliases).map(|a| name_similarity(a, name)).fold(0.0, f32::max);
        players.iter().map(like).enumerate().filter(|(_, s)| *s >= 0.85).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(name: &str, team: &str) -> LobbyPlayer {
        LobbyPlayer { name: name.into(), team: Some(team.into()), ..Default::default() }
    }

    #[test]
    fn a_misread_name_is_only_whose_you_said_and_only_where_they_play() {
        let mut t = Taught::default();
        t.add_name("pEr_KfTl", "CoPpEr", "a/1");
        t.add_name("iI", "Harrow", "a/2");
        t.add_name("harrow", "Harrow", "a/3");
        assert_eq!(t.names.len(), 1, "too short, and no misread");
        let here = [player("Moss", "blue"), player("CoPpEr", "pink")];
        assert_eq!(t.who("per kftl", Some("pink"), &here), Some(1));
        assert_eq!(t.who("pEr_KfTl", None, &here), Some(1));
        assert_eq!(t.who("pEr_KfTl", Some("purple"), &here), Some(1), "nobody is purple: a misread colour");
        assert_eq!(t.who("pEr_KfTl", Some("blue"), &here), None);
        assert_eq!(t.who("pEr_KfTl", Some("pink"), &here[..1]), None);
        t.forget("a/1");
        assert_eq!(t.who("pEr_KfTl", Some("pink"), &here), None);
    }
}

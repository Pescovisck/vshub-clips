//! The game's modes and maps. A new mode is one line in `MODES`: then it's
//! read off the screen, offered in the lists, and laid out the right way.

use Group::*;

/// Where a mode is in the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Core,
    Quick,
    /// Events, and modes that left the game.
    Limited,
    /// In no list: another name of one, or no mode of its own.
    None,
}

/// The groups that are shown, in their order.
const GROUPS: [(Group, &str); 3] = [(Core, "Core modes"), (Quick, "Quickplay"), (Limited, "Limited-time and past modes")];

pub struct Mode {
    /// As the game writes it.
    pub read: &'static str,
    /// As it's stored. Ranked Cashout is "Ranked" (reports and the RS logic
    /// key on it), and World Tour is the old name of Cashout.
    pub name: &'static str,
    pub tournament: bool,
    pub group: Group,
    /// One side against the other, without team names. Ranked and Cashout
    /// finals have two teams as well, but named ones.
    pub sides: bool,
    /// The only map it was on.
    pub map: Option<&'static str>,
}

const fn mode(read: &'static str, name: &'static str, group: Group) -> Mode {
    Mode { read, name, tournament: false, group, sides: false, map: Option::None }
}
const fn cup(read: &'static str, name: &'static str, group: Group) -> Mode {
    Mode { tournament: true, ..mode(read, name, group) }
}
const fn sides(name: &'static str, group: Group) -> Mode {
    Mode { sides: true, ..mode(name, name, group) }
}
const fn event(name: &'static str, map: &'static str) -> Mode {
    Mode { map: Some(map), ..sides(name, Limited) }
}

/// From the patch notes and thefinals.wiki, last looked at on 2026-12-27.
/// Events that only change the rules of another mode (Head Hunter, Respec
/// Order) aren't modes: the game calls those matches by the mode's own name.
pub const MODES: [Mode; 36] = [
    cup("Ranked Cashout", "Ranked", Core),
    cup("Ranked", "Ranked", None),
    cup("Cashout", "Cashout", Core),
    cup("World Tour", "Cashout", None),
    cup("Cashout (Bots)", "Cashout (Bots)", Core),
    mode("Quick Cash (Bots)", "Quick Cash (Bots)", Core),
    cup("Tournament", "Tournament", None),
    mode("Practice Range", "Practice Range", None),
    mode("Private Match", crate::session::PRIVATE_MATCH, None),
    mode("Quick Cash", "Quick Cash", Quick),
    mode("Solo Showdown", "Solo Showdown", Quick),
    sides("Point Break", Quick),
    sides("Power Shift", Quick),
    sides("Team Deathmatch", Quick),
    mode("Bank It", "Bank It", Limited),
    event("Blast Off", "Bernal"),
    Mode { read: "Blast Off: Sour Core", ..event("Blast Off", "Bernal") },
    sides("Bunny Bash", Limited),
    event("Close Quarters", "PEACE Center"),
    event("Dragon's Claim", "Starlight Hollow"),
    Mode { sides: false, ..event("Ghoul Rush", "PEACE Center") },
    sides("Head 2 Head", Limited),
    event("Heaven or Else", "Final Stage"),
    event("Heavy Hitters", "Pop Drop Stadium"),
    event("Jingle Blast", "Starlight Hollow"),
    event("Orbital Hitters", "Relay Grid"),
    Mode { sides: false, ..event("Smoking Guns", "Monaco") },
    event("Snowball Blitz", "Monaco"),
    Mode { read: "Snowball Fight", ..event("Snowball Blitz", "Monaco") },
    mode("Solo Bank It", "Solo Bank It", Limited),
    Mode { sides: false, ..event("Steal the Spotlight", "Las Vegas") },
    event("Super Cashball", "Cashball Stadium"),
    Mode { read: "Super Ca$hball", ..event("Super Cashball", "Cashball Stadium") },
    Mode { read: "Cashball", ..event("Super Cashball", "Cashball Stadium") },
    sides("Terminal Attack", Limited),
    Mode { read: "Bunny Hop", ..sides("Power Shift", None) },
];

/// The arenas of events, and whether they are looked for on the screen: the
/// name of one is also what the game calls other things.
pub const EVENT_MAPS: [(&str, bool); 4] = [("Cashball Stadium", true), ("Final Stage", false), ("Pop Drop Stadium", true), ("Relay Grid", true)];

/// In the settings, all of the limited-time ones together.
pub const ANY_LIMITED: &str = "Limited-time modes";

pub fn is_known(name: &str) -> bool {
    MODES.iter().any(|m| m.name == name)
}

pub fn is_limited(name: &str) -> bool {
    MODES.iter().any(|m| m.group == Limited && m.name.eq_ignore_ascii_case(name))
}

pub fn has_sides(name: &str) -> bool {
    MODES.iter().any(|m| m.sides && m.name == name)
}

pub fn is_tournament(name: &str) -> bool {
    MODES.iter().any(|m| m.tournament && m.name == name)
}

/// The map of a mode that was only ever on one.
pub fn only_map(name: &str) -> Option<&'static str> {
    MODES.iter().find(|m| m.name == name).and_then(|m| m.map)
}

/// The modes a match can be of, to pick from: each group's title and modes.
pub fn groups() -> Vec<(&'static str, Vec<&'static str>)> {
    GROUPS
        .iter()
        .map(|(g, title)| {
            let mut v: Vec<&str> = Vec::new();
            for m in MODES.iter().filter(|m| m.group == *g) {
                if !v.contains(&m.name) {
                    v.push(m.name);
                }
            }
            (*title, v)
        })
        .collect()
}

/// The modes with one side against the other.
pub fn two_sided() -> Vec<&'static str> {
    let mut v: Vec<&str> = MODES.iter().filter(|m| m.sides).map(|m| m.name).collect();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_is_in_one_group() {
        let all: Vec<&str> = groups().into_iter().flat_map(|g| g.1).collect();
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), all.len());
        for m in ["Ranked", "Cashout", "Heavy Hitters", "Blast Off", "Terminal Attack"] {
            assert!(all.contains(&m), "{m}");
        }
        assert!(!all.contains(&"Private Match") && !all.contains(&"World Tour"));
        assert!(all.iter().all(|m| is_known(m)));
        assert!(is_limited("Heavy Hitters") && !is_limited("Power Shift"));
    }

    #[test]
    fn a_mode_of_one_map_has_a_map_that_exists() {
        let maps = &crate::hud::HudProfile::default_profile().def.rules.maps;
        for m in MODES.iter().filter_map(|m| m.map) {
            assert!(maps.iter().any(|x| x == m) || EVENT_MAPS.iter().any(|x| x.0 == m), "{m}");
        }
        assert_eq!((only_map("Heavy Hitters"), only_map("Power Shift")), (Some("Pop Drop Stadium"), Option::None));
        assert!(has_sides("Blast Off") && has_sides("Power Shift") && !has_sides("Quick Cash") && !has_sides("Ghoul Rush"));
    }
}

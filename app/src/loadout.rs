//! Multi-language loadout catalog (EN, PT-BR, ES) and OCR loadout detection
//! for weapons, specializations, and gadgets across THE FINALS.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::types::OcrLine;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct LoadoutItem {
    pub name: String,
    pub kind: String,
    pub build: Option<char>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedLoadout {
    pub weapon: Option<String>,
    pub specialization: Option<String>,
    pub gadgets: Vec<String>,
}

struct Catalog {
    items: Vec<LoadoutItem>,
    exact: HashMap<String, usize>,
    /// Aliases sorted longest-first for substring matching inside OCR lines.
    phrases: Vec<(String, usize)>,
}

fn fold_accents(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ç' | 'Ç' => 'c',
        'ñ' | 'Ñ' => 'n',
        other => other,
    }
}

pub fn norm_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        let f = fold_accents(ch).to_ascii_lowercase();
        if matches!(f, '\'' | '’' | '"' | '`') {
            continue;
        }
        if f.is_ascii_alphanumeric() || f == '+' || f == '.' {
            out.push(f);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn catalog() -> &'static Catalog {
    static CAT: OnceLock<Catalog> = OnceLock::new();
    CAT.get_or_init(|| {
        let raw = include_str!("../assets/loadout_catalog.json");
        let items: Vec<LoadoutItem> = serde_json::from_str(raw).expect("loadout_catalog.json");
        let mut exact = HashMap::new();
        let mut phrases = Vec::new();
        for (idx, it) in items.iter().enumerate() {
            let k = norm_key(&it.name);
            if !k.is_empty() {
                exact.entry(k.clone()).or_insert(idx);
                if k.len() >= 3 {
                    phrases.push((k, idx));
                }
            }
            for al in &it.aliases {
                let ak = norm_key(al);
                if !ak.is_empty() {
                    exact.entry(ak.clone()).or_insert(idx);
                    if ak.len() >= 4 {
                        phrases.push((ak, idx));
                    }
                }
            }
        }
        phrases.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        phrases.dedup_by(|a, b| a.0 == b.0);
        Catalog { items, exact, phrases }
    })
}

/// Classifies an item name from the killfeed, scoreboard, or OCR (EN/PT-BR/ES).
pub fn classify_item(raw: &str) -> Option<&'static LoadoutItem> {
    let cat = catalog();
    let k = norm_key(raw);
    if k.is_empty() {
        return None;
    }
    if let Some(&idx) = cat.exact.get(&k) {
        return Some(&cat.items[idx]);
    }
    // Strip leading/trailing punctuation noise like "." on "R .357".
    let compact = k.replace(' ', "");
    for (alias, &idx) in &cat.exact {
        if alias.len() >= 3 && alias.replace(' ', "") == compact {
            return Some(&cat.items[idx]);
        }
    }
    None
}

pub fn is_specialization(raw: &str) -> bool {
    classify_item(raw).is_some_and(|i| i.kind == "specialization")
}

pub fn is_gadget(raw: &str) -> bool {
    classify_item(raw).is_some_and(|i| i.kind == "gadget")
}

pub fn is_weapon(raw: &str) -> bool {
    match classify_item(raw) {
        Some(i) => i.kind == "weapon",
        None => raw != "Quick Melee" && !raw.trim().is_empty(),
    }
}

const LOADOUT_CUES: &[&str] = &[
    // English
    "loadout", "reserve", "specialization", "specializations", "gadgets", "contestant",
    // Portuguese (BR)
    "equipamento", "reserva", "especializacao", "dispositivos", "aparelhos", "competidor",
    // Spanish
    "equipamiento", "especialidad", "artilugios", "dispositivos", "concursante",
];

const SCOREBOARD_GUARDS: &[&str] = &[
    "combat", "support", "objective", "combate", "suporte", "objetivo", "soporte", "eliminacoes", "eliminaciones",
];

fn word_boundary_contains(hay: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = hay[start..].find(needle) {
        let abs = start + pos;
        let end = abs + needle.len();
        let before_ok = abs == 0 || hay.as_bytes()[abs - 1] == b' ';
        let after_ok = end == hay.len() || hay.as_bytes()[end] == b' ';
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Detects the player's equipped weapon, specialization, and up to 3 gadgets
/// from full-screen OCR lines on pre-match, respawn, or reserve loadout screens.
/// Supports English, Brazilian Portuguese, and Spanish game UIs.
pub fn detect_loadout_from_ocr(lines: &[OcrLine]) -> Option<ObservedLoadout> {
    if lines.is_empty() {
        return None;
    }
    let cat = catalog();
    let mut normed_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut cue_hits = 0usize;
    let mut board_hits = 0usize;

    for l in lines {
        let n = norm_key(&l.text);
        if n.is_empty() {
            continue;
        }
        for cue in LOADOUT_CUES {
            if word_boundary_contains(&n, cue) {
                cue_hits += 1;
                break;
            }
        }
        for g in SCOREBOARD_GUARDS {
            if word_boundary_contains(&n, g) {
                board_hits += 1;
                break;
            }
        }
        normed_lines.push(n);
    }

    // Never misread the scoreboard as a loadout screen.
    if board_hits >= 2 {
        return None;
    }

    let mut matched: Vec<(usize, &'static LoadoutItem)> = Vec::new();
    let mut seen_idx: BTreeSet<usize> = BTreeSet::new();

    for (li, nl) in normed_lines.iter().enumerate() {
        if let Some(&idx) = cat.exact.get(nl) {
            if seen_idx.insert(idx) {
                matched.push((li, &cat.items[idx]));
            }
            continue;
        }
        for (phrase, idx) in &cat.phrases {
            if phrase.len() >= 4 && word_boundary_contains(nl, phrase) && seen_idx.insert(*idx) {
                matched.push((li, &cat.items[*idx]));
            }
        }
    }

    if matched.is_empty() {
        return None;
    }
    // Require either an explicit loadout/reserve cue OR at least 3 distinct catalog items.
    if cue_hits == 0 && matched.len() < 3 {
        return None;
    }

    // Infer dominant build to suppress accidental single-word noise from another class.
    let mut b_counts = [0usize; 3];
    for (_, it) in &matched {
        match it.build {
            Some('L') => b_counts[0] += 1,
            Some('M') => b_counts[1] += 1,
            Some('H') => b_counts[2] += 1,
            _ => {}
        }
    }
    let dominant = match (b_counts[0], b_counts[1], b_counts[2]) {
        (l, m, h) if l >= 2 && l > m && l > h => Some('L'),
        (l, m, h) if m >= 2 && m > l && m > h => Some('M'),
        (l, m, h) if h >= 2 && h > l && h > m => Some('H'),
        _ => None,
    };

    let mut weapon: Option<String> = None;
    let mut specialization: Option<String> = None;
    let mut gadgets: Vec<String> = Vec::new();

    for (_, it) in matched {
        if let (Some(db), Some(ib)) = (dominant, it.build) {
            if db != ib {
                continue;
            }
        }
        match it.kind.as_str() {
            "weapon" if weapon.is_none() => weapon = Some(it.name.clone()),
            "specialization" if specialization.is_none() => specialization = Some(it.name.clone()),
            "gadget" if gadgets.len() < 3 && !gadgets.contains(&it.name) => gadgets.push(it.name.clone()),
            _ => {}
        }
    }

    if weapon.is_none() && specialization.is_none() && gadgets.is_empty() {
        return None;
    }
    gadgets.sort();
    Some(ObservedLoadout { weapon, specialization, gadgets })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrWord;

    fn mk_line(text: &str, y: f32) -> OcrLine {
        OcrLine {
            text: text.to_string(),
            words: vec![OcrWord { text: text.to_string(), x: 0.1, y, w: 0.2, h: 0.03, rgb: None }],
        }
    }

    #[test]
    fn classifies_killfeed_items_across_languages() {
        assert_eq!(classify_item("Charge 'N' Slam").unwrap().kind, "specialization");
        assert_eq!(classify_item("Winch Claw").unwrap().kind, "specialization");
        assert_eq!(classify_item("RPG-7").unwrap().kind, "gadget");
        assert_eq!(classify_item("Defibrillator").unwrap().kind, "gadget");
        assert_eq!(classify_item("Desfibrilador").unwrap().name, "Defibrillator");
        assert_eq!(classify_item("Plataforma de Impulso").unwrap().name, "Jump Pad");
        assert_eq!(classify_item("AKM").unwrap().kind, "weapon");
        assert!(is_gadget("RPG-7") && !is_weapon("RPG-7"));
        assert!(is_specialization("Guardian Turret") && !is_weapon("Guardian Turret"));
    }

    #[test]
    fn detects_en_ptbr_and_es_loadout_screens() {
        let en = vec![
            mk_line("LOADOUT", 0.1),
            mk_line("Healing Beam", 0.3),
            mk_line("AKM", 0.4),
            mk_line("Defibrillator", 0.5),
            mk_line("Jump Pad", 0.6),
            mk_line("Zipline", 0.7),
        ];
        let o_en = detect_loadout_from_ocr(&en).expect("EN loadout");
        assert_eq!(o_en.weapon.as_deref(), Some("AKM"));
        assert_eq!(o_en.specialization.as_deref(), Some("Healing Beam"));
        assert_eq!(o_en.gadgets, vec!["Defibrillator", "Jump Pad", "Zipline"]);

        let pt = vec![
            mk_line("EQUIPAMENTO", 0.1),
            mk_line("Raio de Cura", 0.3),
            mk_line("FAMAS", 0.4),
            mk_line("Desfibrilador", 0.5),
            mk_line("Plataforma de Salto", 0.6),
            mk_line("Granada de Gosma", 0.7),
        ];
        let o_pt = detect_loadout_from_ocr(&pt).expect("PT-BR loadout");
        assert_eq!(o_pt.weapon.as_deref(), Some("FAMAS"));
        assert_eq!(o_pt.specialization.as_deref(), Some("Healing Beam"));
        assert_eq!(o_pt.gadgets, vec!["Defibrillator", "Goo Grenade", "Jump Pad"]);

        let es = vec![
            mk_line("EQUIPAMIENTO", 0.1),
            mk_line("Escudo de Malla", 0.3),
            mk_line("M60", 0.4),
            mk_line("Escudo Cúpula", 0.5),
            mk_line("RPG-7", 0.6),
            mk_line("Barricada", 0.7),
        ];
        let o_es = detect_loadout_from_ocr(&es).expect("ES loadout");
        assert_eq!(o_es.weapon.as_deref(), Some("M60"));
        assert_eq!(o_es.specialization.as_deref(), Some("Mesh Shield"));
        assert_eq!(o_es.gadgets, vec!["Barricade", "Dome Shield", "RPG-7"]);
    }

    #[test]
    fn ignores_scoreboard_screens() {
        let sb = vec![
            mk_line("COMBAT", 0.1),
            mk_line("SUPPORT", 0.1),
            mk_line("OBJECTIVE", 0.1),
            mk_line("AKM", 0.3),
            mk_line("RPG-7", 0.4),
            mk_line("Jump Pad", 0.5),
        ];
        assert!(detect_loadout_from_ocr(&sb).is_none());
    }
}

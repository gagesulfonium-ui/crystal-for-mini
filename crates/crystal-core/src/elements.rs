//! Periodic table and per-element crystallographic / optical identity.

use crate::elements_data::ELEMENTS;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ElementInfo {
    pub z: i32,
    pub symbol: &'static str,
    pub name_en: &'static str,
    pub name_zh: &'static str,
    pub atomic_mass: f64,
    pub covalent_radius: f64,
    pub vdw_radius: f64,
    pub electronegativity: f64,
    pub cpk_color: u32, // 0xRRGGBBAA, sRGB
    pub ior: f64,
    pub dispersion: f64,
    pub roughness: f64,
    pub metallic: f64,
    pub transmission: f64,
    pub absorption: f64,
    pub emissive: f64,
    pub sparkle: f64,
}

pub const UNKNOWN_ELEMENT: ElementInfo = ElementInfo {
    z: 0,
    symbol: "X",
    name_en: "Unknown",
    name_zh: "未知",
    atomic_mass: 0.0,
    covalent_radius: 0.77,
    vdw_radius: 1.70,
    electronegativity: 0.0,
    cpk_color: 0x808080FF,
    ior: 1.52,
    dispersion: 0.016,
    roughness: 0.05,
    metallic: 0.0,
    transmission: 0.85,
    absorption: 0.20,
    emissive: 0.0,
    sparkle: 0.55,
};

pub fn unknown_element() -> &'static ElementInfo {
    &UNKNOWN_ELEMENT
}

/// z in 1..=118 returns the table entry; anything else returns the unknown element.
pub fn get_element(z: i32) -> &'static ElementInfo {
    if (1..=118).contains(&z) {
        &ELEMENTS[(z - 1) as usize]
    } else {
        &UNKNOWN_ELEMENT
    }
}

fn trim_ascii(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// Reduces text to canonical symbol form ("Fe3+" -> "Fe", "SI" -> "Si").
fn canonical_symbol(text: &str) -> Option<String> {
    let t = trim_ascii(text);
    let bytes = t.as_bytes();
    let mut letters = 0;
    while letters < bytes.len() && bytes[letters].is_ascii_alphabetic() {
        letters += 1;
    }
    if letters == 0 || letters > 2 {
        return None;
    }
    let mut out = String::new();
    out.push((bytes[0] as char).to_ascii_uppercase());
    if letters == 2 {
        out.push((bytes[1] as char).to_ascii_lowercase());
    }
    Some(out)
}

pub fn find_element_by_symbol(symbol: &str) -> Option<&'static ElementInfo> {
    if let Some(canon) = canonical_symbol(symbol) {
        if let Some(found) = ELEMENTS.iter().find(|e| e.symbol == canon) {
            return Some(found);
        }
        // Labels such as "OW1" glue extra letters and a site index onto the
        // element symbol. Mine the leading single letter when something follows
        // the letter run, so full words ("UNK", "Dummy", "Du") stay unresolved.
        let t = trim_ascii(symbol);
        let bytes = t.as_bytes();
        let mut letters = 0usize;
        while letters < bytes.len() && bytes[letters].is_ascii_alphabetic() {
            letters += 1;
        }
        if (1..=2).contains(&letters) && letters < bytes.len() {
            let first = (bytes[0] as char).to_ascii_uppercase().to_string();
            return ELEMENTS.iter().find(|e| e.symbol == first);
        }
        return None;
    }
    let t = trim_ascii(symbol);
    if t.len() >= 3 {
        return ELEMENTS.iter().find(|e| e.name_en.eq_ignore_ascii_case(t));
    }
    None
}

/// Accepts a symbol, full English name or atomic number ("14").
pub fn atomic_number_from_text(text: &str) -> i32 {
    if let Some(e) = find_element_by_symbol(text) {
        return e.z;
    }
    let t = trim_ascii(text);
    if t.is_empty() {
        return 0;
    }
    let mut value: i32 = 0;
    for c in t.bytes() {
        if !c.is_ascii_digit() {
            return 0;
        }
        value = value.saturating_mul(10).saturating_add((c - b'0') as i32);
        if value > 118 {
            return 0;
        }
    }
    value
}

pub fn element_count() -> usize {
    ELEMENTS.len()
}

pub fn element_mass_text(z: i32) -> String {
    if (1..=118).contains(&z) {
        format!("{:.3}", ELEMENTS[(z - 1) as usize].atomic_mass)
    } else {
        String::new()
    }
}

pub fn element_symbol(z: i32) -> &'static str {
    get_element(z).symbol
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GemFamilyParams {
    pub ior: f64,
    pub dispersion: f64,
    pub roughness: f64,
    pub transmission: f64,
    pub absorption: f64,
}

pub fn gem_defaults_for(z: i32) -> GemFamilyParams {
    if !(1..=118).contains(&z) {
        return GemFamilyParams {
            ior: 1.52,
            dispersion: 0.016,
            roughness: 0.05,
            transmission: 0.85,
            absorption: 0.20,
        };
    }
    let e = &ELEMENTS[(z - 1) as usize];
    GemFamilyParams {
        ior: e.ior,
        dispersion: e.dispersion,
        roughness: e.roughness,
        transmission: e.transmission,
        absorption: e.absorption,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_118_contiguous_elements() {
        assert_eq!(element_count(), 118);
        for z in 1..=118 {
            assert_eq!(get_element(z).z, z);
        }
        assert_eq!(get_element(0).z, 0);
        assert_eq!(get_element(119).z, 0);
    }

    #[test]
    fn lookups_are_case_insensitive_and_unambiguous() {
        assert_eq!(atomic_number_from_text("Si"), 14);
        assert_eq!(atomic_number_from_text("SI"), 14);
        assert_eq!(atomic_number_from_text("14"), 14);
        assert_eq!(atomic_number_from_text("Carbon"), 6);
        assert_eq!(atomic_number_from_text("Iron"), 26);
        assert_eq!(atomic_number_from_text("Nitrogen"), 7);
        assert_eq!(atomic_number_from_text("Deuterium"), 0);
        assert_eq!(find_element_by_symbol("D").map(|e| e.z), None);
        assert_eq!(find_element_by_symbol("Fe3+").map(|e| e.z), Some(26));
        assert_eq!(find_element_by_symbol("OW1").map(|e| e.z), Some(8));
        assert_eq!(find_element_by_symbol("Dummy"), None);
        assert_eq!(find_element_by_symbol("UNK"), None);
        assert_eq!(find_element_by_symbol("Du"), None);
    }
}

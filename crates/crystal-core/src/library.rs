//! Built-in crystal library index handling.
//!
//! The index is a tab-separated table (`file zh en formula space_group cod`).
//! File names from the index are treated as untrusted: only plain `.cif` base
//! names are accepted, so a hostile index row can never escape its asset root.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryEntry {
    pub file: String,
    pub zh: String,
    pub en: String,
    pub formula: String,
    pub space_group: String,
    pub cod: String,
}

impl Default for LibraryEntry {
    fn default() -> Self {
        Self {
            file: String::new(),
            zh: String::new(),
            en: String::new(),
            formula: String::new(),
            space_group: String::new(),
            cod: String::new(),
        }
    }
}

/// Accepts only a plain `.cif` basename: no separators, no parent traversal, no
/// drive prefix, no Windows-reserved characters or device names, no control
/// characters, no leading/trailing dots or spaces, and a bounded length.
pub fn safe_library_file_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return None;
    }
    if trimmed.starts_with('.') || trimmed.ends_with('.') {
        return None;
    }
    if trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0']) {
        return None;
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    if !trimmed.to_ascii_lowercase().ends_with(".cif") {
        return None;
    }
    // Windows reserved device names are reserved with or without an extension.
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        return None;
    }
    Some(trimmed.to_string())
}

/// Parses a tab-separated library index, skipping a header row and malformed rows.
pub fn parse_library_index(text: &str) -> Vec<LibraryEntry> {
    let mut entries = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if line_no == 0 && line.starts_with("file\t") {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }
        let Some(file) = safe_library_file_name(cols[0]) else {
            continue;
        };
        let entry = LibraryEntry {
            file,
            zh: cols.get(1).unwrap_or(&"").trim().to_string(),
            en: cols.get(2).unwrap_or(&"").trim().to_string(),
            formula: cols.get(3).unwrap_or(&"").trim().to_string(),
            space_group: cols.get(4).unwrap_or(&"").trim().to_string(),
            cod: cols.get(5).unwrap_or(&"").trim().to_string(),
        };
        if entry.en.is_empty() && entry.zh.is_empty() {
            continue;
        }
        entries.push(entry);
    }
    entries
}

/// Case-insensitive full-text filter over name, formula, space group and COD id.
pub fn filter_library<'a>(entries: &'a [LibraryEntry], query: &str) -> Vec<&'a LibraryEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|e| {
            e.en.to_lowercase().contains(&needle)
                || e.zh.to_lowercase().contains(&needle)
                || e.formula.to_lowercase().contains(&needle)
                || e.space_group.to_lowercase().contains(&needle)
                || e.cod.to_lowercase().contains(&needle)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_names() {
        assert!(safe_library_file_name("../secret.cif").is_none());
        assert!(safe_library_file_name("a/b.cif").is_none());
        assert!(safe_library_file_name("C:secret.cif").is_none());
        assert!(safe_library_file_name("file.txt").is_none());
        assert!(safe_library_file_name("CON.cif").is_none());
        assert!(safe_library_file_name("lpt1.cif").is_none());
        assert!(safe_library_file_name("bad*name.cif").is_none());
        assert!(safe_library_file_name("trailing..cif").is_none());
        assert!(safe_library_file_name(".hidden.cif").is_none());
        assert_eq!(
            safe_library_file_name("quartz.cif").as_deref(),
            Some("quartz.cif")
        );
    }

    #[test]
    fn parses_rows_and_filters() {
        let idx = "file\tzh\ten\tformula\tspace_group\tcod\nquartz.cif\t石英\tQuartz\tSiO₂\tP 32 2 1\t9013321\n../evil.cif\tx\tEvil\tX\tP 1\t1\n";
        let entries = parse_library_index(idx);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file, "quartz.cif");
        assert_eq!(filter_library(&entries, "quartz").len(), 1);
        assert_eq!(filter_library(&entries, "9013").len(), 1);
        assert_eq!(filter_library(&entries, "nope").len(), 0);
    }
}

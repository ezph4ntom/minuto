//! Minuto.ini: which widgets are on, where they are, and which variant each one shows.

use crate::skin::{lookup, read_sections};

pub struct Entry {
    pub name: String, // also its folder
    pub at: (i32, i32),
    pub variant: Option<String>,
    pub locked: bool, // dragging does not move it
    pub on: bool,
}

/// Every widget with a section. It is on unless the section has Active=0.
pub fn read(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let entry = |(name, pairs): &(String, _)| {
        let int = |key| {
            let value = lookup(pairs, key).unwrap_or("0").trim();
            value.parse().map_err(|_| format!("[{name}] {key}: \"{value}\" is not a whole number"))
        };
        Ok(Entry {
            name: name.clone(),
            at: (int("X")?, int("Y")?),
            variant: lookup(pairs, "Variant").map(Into::into),
            locked: lookup(pairs, "Locked").is_some_and(|l| l.trim() == "1"),
            on: lookup(pairs, "Active").is_none_or(|a| a.trim() != "0"),
        })
    };
    read_sections(bytes)?.iter().map(entry).collect()
}

/// Sets `key` in `section`, and leaves everything else in the text as it was.
pub fn set(text: &str, section: &str, key: &str, value: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let header = |line: &str| {
        let line = line.trim_start_matches('\u{feff}').trim();
        line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).map(|name| name.trim().to_lowercase())
    };
    let is_key = |line: &str| line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key));
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let line = format!("{key}={value}");
    match lines.iter().position(|l| header(l).as_deref() == Some(&section.to_lowercase())) {
        Some(start) => {
            let end = (start + 1..lines.len()).find(|&i| header(&lines[i]).is_some()).unwrap_or(lines.len());
            match (start + 1..end).find(|&i| is_key(&lines[i]) && !lines[i].trim().starts_with(';')) {
                Some(i) => lines[i] = line,
                None => {
                    let last = (start + 1..end).rfind(|&i| !lines[i].trim().is_empty()).unwrap_or(start);
                    lines.insert(last + 1, line);
                }
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.extend([format!("[{section}]"), line]);
        }
    }
    lines.join(newline) + newline
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "; Widgets\n[Relogio]\nX=660\nY=175\n\n[Meteo]\nActive=0\n;X=1\nX=10\n";

    #[test]
    fn reads_the_widgets() {
        let on = read(TEXT.as_bytes()).unwrap();
        assert_eq!(on.iter().map(|e| e.on).collect::<Vec<_>>(), [true, false]);
        assert_eq!((on[0].name.as_str(), on[0].at, on[0].variant.is_none()), ("relogio", (660, 175), true));
        let on = read(b"[A]\nVariant=Claro.ini\n[B]\nActive=1\nX=-1280\nLocked=1\n").unwrap();
        assert_eq!((on[0].at, on[0].variant.as_deref(), on[1].at), ((0, 0), Some("Claro.ini"), (-1280, 0)));
        assert_eq!((on[0].locked, on[1].locked), (false, true));
        assert!(read(b"[A]\nX=1.5").err().unwrap().contains("[a] X: \"1.5\" is not a whole number"));
    }

    #[test]
    fn changes_only_the_key() {
        assert_eq!(set(TEXT, "relogio", "X", "700"), TEXT.replace("X=660", "X=700"));
        assert_eq!(set(TEXT, "Meteo", "x", "-5"), TEXT.replace("\nX=10", "\nx=-5"));
        assert_eq!(set(TEXT, "Relogio", "Variant", "Claro.ini"), TEXT.replace("Y=175\n", "Y=175\nVariant=Claro.ini\n"));
        assert_eq!(set(TEXT, "Mundo", "X", "1"), format!("{TEXT}\n[Mundo]\nX=1\n"));
        let crlf = TEXT.replace('\n', "\r\n");
        assert_eq!(set(&crlf, "Relogio", "Y", "1"), crlf.replace("Y=175", "Y=1"));
        let bom = format!("\u{feff}{TEXT}").replace("; Widgets\n", "");
        assert_eq!(set(&bom, "Relogio", "Y", "1"), bom.replace("Y=175", "Y=1"));
        assert_eq!(set("", "A", "X", "1"), "[A]\nX=1\n");
    }
}

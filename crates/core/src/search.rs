//! Small accent-insensitive fuzzy matcher.

pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Higher is better; `None` means no match. Both arguments must be folded.
pub fn score(query: &str, name: &str) -> Option<u32> {
    let brevity = 100u32.saturating_sub(name.chars().count() as u32);
    if query.is_empty() {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(4000 + brevity);
    }
    let words = || name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words().any(|w| w.starts_with(query)) {
        return Some(3000 + brevity);
    }
    let initials: String = words().filter_map(|w| w.chars().next()).collect();
    if query.chars().count() > 1 && initials.starts_with(query) {
        return Some(2500 + brevity);
    }
    if name.contains(query) {
        return Some(2000 + brevity);
    }
    let mut rest = name.chars();
    let mut gaps = 0u32;
    for q in query.chars().filter(|c| !c.is_whitespace()) {
        gaps += rest.by_ref().position(|c| c == q)? as u32;
    }
    Some(1000u32.saturating_sub(gaps * 10) + brevity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking() {
        let s = |q: &str, n: &str| score(&fold(q), &fold(n));
        assert!(s("calc", "Calculadora") > s("calc", "Mi calculadora"));
        assert!(s("vsc", "Visual Studio Code") > s("vsc", "Vista de ascii"));
        assert!(s("configuracion", "Configuración").is_some());
        assert!(s("ntpd", "Notepad").is_some());
        assert_eq!(s("xyz", "Notepad"), None);
    }
}

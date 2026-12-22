//! Keyboard layouts.

use crossterm::event::KeyModifiers;

/// Character keys held with AltGr report both ctrl and alt.
pub fn is_altgr(m: KeyModifiers) -> bool {
    m.contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// The Latin letter on the same key of a Russian or Ukrainian layout, so
/// shortcuts work without switching it.
pub fn latin(c: char) -> char {
    const CYRILLIC: &str = "йцукенгшщзхъфывапролджэячсмитьбюіїє";
    const LATIN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.s]'";
    let lower = c.to_lowercase().next().unwrap_or(c);
    match CYRILLIC.chars().position(|x| x == lower) {
        Some(i) => LATIN.chars().nth(i).unwrap_or(c),
        None => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_cyrillic_keys() {
        assert_eq!("смщкынт".chars().map(latin).collect::<String>(), "cvorsyn");
        assert_eq!(latin('С'), 'c');
        assert_eq!(latin('x'), 'x');
    }
}

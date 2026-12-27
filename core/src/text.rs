//! Small pieces of text handling.

/// The first `n` characters of `s`.
pub fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// `s` cut to its first `max` characters, with "…" when it was longer.
pub fn ellipsize(s: &str, max: usize) -> String {
    let h = head(s, max);
    if h.len() == s.len() { h.to_string() } else { format!("{h}…") }
}

/// `s` on one line: every run of white space a single space.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A token or key that can go in a header as it is: printable ASCII with no
/// spaces, up to 4096 characters.
pub fn credential(v: &str) -> bool {
    (1..=4096).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_by_characters() {
        assert_eq!([ellipsize("héllo", 5), ellipsize("héllo", 2)], ["héllo", "hé…"]);
        assert_eq!(one_line(" a\n\tb  c "), "a b c");
    }
}

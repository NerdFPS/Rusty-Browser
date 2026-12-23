// Ported from Falco (MIT, github.com/poxk/Falco), file: src/css/pseudo.rs
//! The `an+b` formulas of `:nth-child()` and its relatives.

/// Parse an nth-child argument like "2n+1", "odd", "even", "3".
/// Returns (a, b) where the formula is a*n + b.
/// `None` if it is not one.
pub fn parse_nth(arg: &str) -> Option<(i32, i32)> {
    let arg: String = arg
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match arg.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = arg.split_once('n') else {
        return arg.parse().ok().map(|b| (0, b));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => a.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.parse().ok()? };
    Some((a, b))
}

/// Check if a child index matches an nth-child formula (a*n + b).
pub fn matches_nth(index: usize, a: i32, b: i32) -> bool {
    // index+1 = a*n + b → n = (index+1 - b) / a, which cannot be negative.
    let pos = (index as i64) + 1 - i64::from(b);
    let a = i64::from(a);
    if a == 0 {
        pos == 0
    } else {
        pos % a == 0 && pos / a >= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_nth() {
        assert_eq!(parse_nth("odd"), Some((2, 1)));
        assert_eq!(parse_nth("even"), Some((2, 0)));
        assert_eq!(parse_nth("3"), Some((0, 3)));
        assert_eq!(parse_nth("2n+1"), Some((2, 1)));
        assert_eq!(parse_nth("n"), Some((1, 0)));
        assert_eq!(parse_nth("-n+3"), Some((-1, 3)));
        assert_eq!(parse_nth(" 2n - 1 "), Some((2, -1)));
        assert_eq!(parse_nth("x"), None);
    }

    #[test]
    fn test_matches_nth() {
        // 2n+1 (odd): matches index 0, 2, 4, ...
        assert!(matches_nth(0, 2, 1));
        assert!(!matches_nth(1, 2, 1));
        assert!(matches_nth(2, 2, 1));
        // 3 (exact): matches index 2 (0-indexed, so child #3)
        assert!(matches_nth(2, 0, 3));
        assert!(!matches_nth(0, 0, 3));
    }
}

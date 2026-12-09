//! Page-range parsing, same rules and messages as `features/utils.py`.
//!
//! Input is 1-based and human-written ("1-3, 5, 7-9"). Output is 1-based page
//! numbers, because that is what lopdf uses.

use anyhow::{Result, bail};

fn to_num(text: &str, token: &str) -> Result<u32> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| anyhow::anyhow!("'{token}' is not a valid page number or range."))
}

fn parse_token(token: &str, total: u32) -> Result<(u32, u32)> {
    let (a, b) = match token.split_once('-') {
        Some((a, b)) => (to_num(a, token)?, to_num(b, token)?),
        None => {
            let n = to_num(token, token)?;
            (n, n)
        }
    };
    if a < 1 || b > total || a > b {
        if a == b {
            bail!("Page {a} is out of bounds (1–{total}).");
        }
        bail!("Range '{token}' is out of bounds (1–{total}).");
    }
    Ok((a, b))
}

/// "1-3, 5" -> sorted unique page numbers. Empty input means every page.
pub fn parse_page_range(raw: &str, total: u32) -> Result<Vec<u32>> {
    if raw.trim().is_empty() {
        return Ok((1..=total).collect());
    }
    let mut pages = Vec::new();
    for token in raw.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let (a, b) = parse_token(token, total)?;
        pages.extend(a..=b);
    }
    pages.sort_unstable();
    pages.dedup();
    Ok(pages)
}

/// "1-3, 5, 7-9" -> [[1,2,3], [5], [7,8,9]] (one group per output file).
pub fn parse_page_groups(raw: &str, total: u32) -> Result<Vec<Vec<u32>>> {
    let mut groups = Vec::new();
    for token in raw.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let (a, b) = parse_token(token, total)?;
        groups.push((a..=b).collect());
    }
    if groups.is_empty() {
        bail!("Please enter at least one page range.");
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_means_all() {
        assert_eq!(parse_page_range("", 4).unwrap(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn mixed_with_spaces_and_duplicates() {
        assert_eq!(
            parse_page_range("  1 , 3-5, 4 ", 10).unwrap(),
            vec![1, 3, 4, 5]
        );
    }

    #[test]
    fn bad_input_is_friendly() {
        for raw in ["abc", "1-x", "1, two", "-3"] {
            let err = parse_page_range(raw, 10).unwrap_err().to_string();
            assert!(err.contains("not a valid page"), "{raw}: {err}");
        }
    }

    #[test]
    fn out_of_bounds_and_reversed() {
        assert!(parse_page_range("11", 10).is_err());
        assert!(parse_page_range("0", 10).is_err());
        assert!(parse_page_range("5-1", 10).is_err());
    }

    #[test]
    fn groups() {
        assert_eq!(
            parse_page_groups("1-3, 5, 7 - 9", 10).unwrap(),
            vec![vec![1, 2, 3], vec![5], vec![7, 8, 9]]
        );
        assert!(parse_page_groups(" , ", 10).is_err());
    }
}

//! Helpers for the UTF-16 buffers that Win32 fills in.

/// The text up to the first NUL, or the whole buffer if there is none.
pub fn until_nul(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_ends_at_the_first_nul() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(until_nul(&wide("cmd\0")), "cmd");
        assert_eq!(until_nul(&wide("ab\0cd")), "ab");
        assert_eq!(until_nul(&wide("cmd")), "cmd");
        assert_eq!(until_nul(&[72, 105, 0, 33]), "Hi");
        assert_eq!(until_nul(&[72, 105]), "Hi");
        assert_eq!(until_nul(&[]), "");
        assert_eq!(until_nul(&[0]), "");
    }
}

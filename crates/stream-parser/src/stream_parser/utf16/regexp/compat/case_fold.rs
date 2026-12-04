pub(super) use crate::unicode_case_fold::{equivalents, fold};

#[cfg(test)]
mod tests {
    use crate::unicode_case_fold::mappings;

    use crate::stream_parser::utf16::RegExp;

    #[test]
    fn native_singletons_match_the_pinned_simple_fold_table() {
        for (code, expected) in mappings() {
            let original = char::from_u32(code).unwrap();
            let target = char::from_u32(expected).unwrap();
            let mut units = [0; 2];
            let mut positive = RegExp::new(&format!(r"^[\q{{\u{{{code:x}}}}}]$"), "iv").unwrap();
            let mut negative = RegExp::new(&format!(r"^[^\q{{\u{{{code:x}}}}}]$"), "iv").unwrap();
            assert!(positive.test(target.encode_utf16(&mut units)), "{code:x}");
            assert!(
                !positive.test(original.encode_utf16(&mut units)),
                "{code:x}"
            );
            assert!(negative.test(original.encode_utf16(&mut units)), "{code:x}");
            assert!(!negative.test(target.encode_utf16(&mut units)), "{code:x}");
        }
    }
}

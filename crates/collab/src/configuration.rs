//! Common configuration rules for the byte and UTF-16 collaboration paths.

use std::hash::{BuildHasher, RandomState};

use crate::ConfigurationError;

pub(crate) fn combine<T>(
    mut inputs: impl Iterator<Item = T>,
    equal: impl Fn(&T, &T) -> bool,
) -> Result<Option<T>, ConfigurationError> {
    let first = inputs.next();
    if let Some(first) = &first
        && !inputs.all(|input| equal(first, &input))
    {
        return Err(ConfigurationError::InvalidFieldData);
    }
    Ok(first)
}

pub(crate) fn generated_client_id() -> String {
    // Collab 6.1.1 writes an integer below one billion in base 36.
    base36(RandomState::new().hash_one(()) % 1_000_000_000)
}

fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::with_capacity(6);
    loop {
        digits.push(DIGITS[(value % 36) as usize]);
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).expect("base-36 digits are ASCII")
}

#[cfg(test)]
mod tests {
    use super::base36;

    #[test]
    fn formats_pinned_client_id_edge_values() {
        for (value, id) in [(0, "0"), (35, "z"), (36, "10"), (999_999_999, "gjdgxr")] {
            assert_eq!(base36(value), id);
        }
    }
}

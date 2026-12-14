//! Seeded last-element omission for the standalone transfer pilot.

use crate::Probe;

pub fn lower_bound(haystack: &mut Probe<'_>, needle: u8) -> usize {
    let mut index = 0;
    while index + 1 < haystack.len() {
        if haystack.at(index) >= needle {
            return index;
        }
        index += 1;
    }
    haystack.len()
}

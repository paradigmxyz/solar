// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec's >> is exact: floor(x / 2^s) at any amount. A spec's integer is unbounded, so from
// 256 on its result is 0 (or -1) only for a word-sized operand.
library ShrSpec {
    /// @custom:ensures ((2 ** 257) >> 65537) == 0
    function ok_literal_past_cap() internal pure {}

    /// @custom:ensures ((2 ** 257) >> 65537) == 2
    function bad_literal_past_cap() internal pure {}

    /// @custom:requires s >= 256
    /// @custom:ensures (x >> s) == 0
    function ok_word_past_width(uint256 x, uint256 s) internal pure {}

    /// @custom:requires s < 256
    /// @custom:ensures ((2 ** 257) >> s) == (2 ** 257) / 2 ** s
    function ok_unbounded_in_width(uint256 s) internal pure {}

    /// @custom:requires s >= 300
    /// @custom:ensures ((2 ** 257) >> s) == 2
    function bad_unbounded_past_width(uint256 s) internal pure {}

    // A word operand shifted by a symbolic amount reads the table's quotient directly, as code's
    // does, so a spec restating the body proves as fast as the body runs.
    /// @custom:requires slot <= 4
    /// @custom:ensures result == ((packed >> (slot * 48)) & 0xffffffffffff)
    function ok_word_symbolic_amount(uint256 packed, uint256 slot) internal pure returns (uint256 result) {
        return (packed >> (slot * 48)) & 0xffffffffffff;
    }

    /// @custom:requires s >= 300
    /// @custom:ensures (x >> s) == 1
    function bad_word_past_width(uint256 x, uint256 s) internal pure {}

    function shr(uint256 v, uint256 s) internal pure returns (uint256) {
        return v >> s;
    }

    // An unfolded function's parameter holds the spec's argument, which may be past a word.
    /// @custom:requires s >= 300
    /// @custom:ensures shr(2 ** 256, s) == 1
    function bad_unfolded_past_width(uint256 s) internal pure {}
}

// A ghost's update stores spec math, which may be past the ghost's type.
/// @custom:ghost uint256 g
contract ShrGhost {
    uint256 x;

    /// @custom:requires s >= 300
    /// @custom:ensures (g >> s) == 1
    function bad_ghost_past_width(uint256 s) external {
        /// @custom:ghost g = 2 ** 256
        x = 1;
    }
}

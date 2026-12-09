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
}

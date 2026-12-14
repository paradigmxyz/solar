pragma solidity ^0.8.20;

import {Round} from "../../Types.sol";

/// Reached through a remapping or an include path; its own import is relative, two levels up.
/// `Round` is not a name the file that imports this library has, so the library's wrapper contract
/// stands in this file.
library Units {
    /// @custom:trusted
    /// @custom:requires x < 2 ** 128
    /// @custom:ensures result == (up ? (x + 99) / 100 : x / 100)
    function ok_percent(uint256 x, bool up) internal pure returns (uint256 result) {
        result = round(x, up ? Round.Up : Round.Down);
    }

    /// @custom:trusted
    /// @custom:requires x < 2 ** 128
    /// @custom:ensures result == (k == Round.Up ? (x + 99) / 100 : x / 100)
    function ok_round(uint256 x, Round k) internal pure returns (uint256 result) {
        result = round(x, k);
    }

    /// @custom:trusted
    /// @custom:requires x < 2 ** 128
    /// @custom:ensures result == 2 * x
    function bad_double(uint256 x) internal pure returns (uint256 result) {
        // Off by one from the spec at x = 7.
        result = x == 7 ? 15 : 2 * x;
    }

    function round(uint256 x, Round k) private pure returns (uint256) {
        return k == Round.Up ? (x + 99) / 100 : x / 100;
    }
}

// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Base} from "./lib/Base.sol";
import {Clamp} from "bounds/Clamp.sol";

/// A spec export of a file that imports a base by a relative path and a library through a
/// remapping: the export names the closure it was read from.
contract Entry is Base {
    /// @custom:ensures result == x + 1
    function next(uint256 x) external pure returns (uint256 result) {
        require(x < 100);
        result = inc(x);
    }

    /// @custom:ensures result <= 1000
    function bounded(uint256 x) external pure returns (uint256 result) {
        result = Clamp.clamp(x);
    }
}

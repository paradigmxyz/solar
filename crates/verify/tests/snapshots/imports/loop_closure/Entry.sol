// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Base} from "./lib/Base.sol";
import {Clamp} from "bounds/Clamp.sol";

/// Loop heads of a file that imports a base with state by a relative path and a library through
/// a remapping: the base's state keeps its slots in the derived layout, and the heads name the
/// closure they were read from.
contract Entry is Base {
    uint256 public total;

    function sum(uint256 n) external {
        uint256 s = 0;
        for (uint256 i = 0; i < n; i++) {
            s = Clamp.clamp(s + i);
            total = s + count;
        }
    }
}

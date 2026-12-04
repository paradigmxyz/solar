// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {L} from "./Lib.sol";

/// Runs L's code inline, by name and through using: L's external call and assembly are Top's.
contract Top {
    using L for address;

    function run(address a) external returns (uint256) {
        return a.f() + L.g(a);
    }
}

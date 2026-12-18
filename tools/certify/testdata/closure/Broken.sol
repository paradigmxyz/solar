// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {L} from "./Lib.sol";

/// Does not compile: no facts are written for it.
contract Broken {
    function run(address a) external returns (uint256) {
        return -L.f(a);
    }
}

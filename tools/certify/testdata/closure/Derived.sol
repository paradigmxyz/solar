// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Base2} from "./base/Base2.sol";

contract Derived is Base2 {
    function run(address a) external returns (uint256) {
        return _run(a);
    }
}

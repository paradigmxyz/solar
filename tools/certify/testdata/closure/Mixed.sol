// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Twin as TwinA} from "./a/Twin.sol";
import {Twin as TwinB} from "./b/Twin.sol";
import {Base2} from "./base/Base2.sol";

/// Two Twins elsewhere in the closure are not Mixed's code: its own bases are still read.
contract Mixed is Base2 {
    function run(address a) external returns (uint256) {
        return _run(a);
    }
}

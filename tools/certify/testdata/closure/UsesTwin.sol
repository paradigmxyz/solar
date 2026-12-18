// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Twin as TwinA} from "./a/Twin.sol";
import {Twin as TwinB} from "./b/Twin.sol";

/// Its base's name is shared in the closure: the Lean frontend could not find it by name.
contract UsesTwin is TwinA {
    function three() external pure returns (uint256) {
        return 3;
    }
}

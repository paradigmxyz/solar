// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

import {Twin as TwinA, Kind as KindA} from "./a/Twin.sol";
import {Twin as TwinB, Kind as KindB} from "./b/Twin.sol";

/// Two contracts and two enums of the closure share a name: neither Twin has facts, and an ABI
/// word of either enum (both "enum Kind" in the ABI) is refused.
contract Twins {
    function pick(KindA k) external pure returns (uint256) {
        return uint256(k);
    }

    function other(KindB k) external pure returns (uint256) {
        return uint256(k);
    }
}

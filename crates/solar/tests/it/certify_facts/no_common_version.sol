// SPDX-License-Identifier: MIT
// Each version pragma meets some 0.8 release, but no release meets both, so no one compiler
// version compiles the compilation: the facts refuse it (language version).
pragma solidity 0.8.19;

import "./auxiliary/pinned_0_8_26.sol";

contract NoCommonVersion is Pinned {
    function get() external view returns (uint256) {
        return value;
    }
}

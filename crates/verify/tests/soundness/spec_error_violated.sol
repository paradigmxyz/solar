// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// bad's spec does not parse, and wrong breaks its ensures. A spec check with a spec error must
// fail as such (exit 2), not give the violation's verdict (exit 1) with rows a reader would use.
contract SpecErrorViolated {
    /// @custom:ensures result == x + 1
    function wrong(uint8 x) public pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result ==
    function bad(uint8 x) public pure returns (uint256 result) {
        result = x;
    }
}

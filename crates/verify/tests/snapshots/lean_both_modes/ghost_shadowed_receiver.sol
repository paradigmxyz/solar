// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A parameter shadows the state array `target`: `target.push()` is an external call, which may
// re-enter, in both modes (without the compiler's names every member call counts as one).
interface I {
    function push() external;
    function touch() external;
}

library Unattached {
    function push(uint256) internal {
        I(address(1)).touch();
    }
}

/// @custom:ghost uint256 g
contract C {
    uint256[] target;
    uint256 x;

    /// @custom:ensures x == 1
    function f(I target) external {
        target.push();
        /// @custom:ghost g += 1
        x = 1;
    }
}

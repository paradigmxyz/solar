// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// viaPointer's proof uses five's contract through a function pointer, and five is refused: the
// counterexample in viaPointer rests on a refused callee.
contract Pointers {
    /// @custom:ensures result == 5
    function five(uint256) internal pure returns (uint256 result) {
        result = 4;
    }

    /// @custom:ensures result == 5
    function viaPointer(uint256 x) public pure returns (uint256 result) {
        function(uint256) internal pure returns (uint256) p = five;
        result = p(x);
    }
}

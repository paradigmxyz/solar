// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `obligation_ids.sol` with its functions and specs reordered, moved down and spaced
// differently, and one spec edited (`pick(address)`'s).



/// @custom:invariant total >= 1
contract Ids {
    uint256 internal total = 1;

    /// @custom:ensures result == uint160(x) + 0
    function pick(address x) public pure returns (uint256 result) {
        result = uint160(x);
    }

    /// @custom:ensures result ==   x
    function pick(uint256 x) public pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == total
    /// @custom:ensures total == old(total) + a
    function add(uint256 a) public returns (uint256 result) {
        total += a;
        result = total;
    }
}

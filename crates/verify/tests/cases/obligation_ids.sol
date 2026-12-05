// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The obligations of `--json` rows keep their ids when specs and functions move: see
// `obligation_ids_moved.sol`, the same contract reordered.
/// @custom:invariant total >= 1
contract Ids {
    uint256 internal total = 1;

    /// @custom:ensures total == old(total) + a
    /// @custom:ensures result == total
    function add(uint256 a) public returns (uint256 result) {
        total += a;
        result = total;
    }

    /// @custom:ensures result == x
    function pick(uint256 x) public pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == uint160(x)
    function pick(address x) public pure returns (uint256 result) {
        result = uint160(x);
    }
}

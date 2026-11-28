// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;
// The constructor's own @custom:requires and @custom:ensures are exported as the contract's
// `ctor`, over its arguments (`.arg i`) and the storage it leaves.
/// @custom:invariant count <= limit
contract Counter {
    uint256 public count;
    uint256 public limit;

    /// @custom:ensures limit == _limit && count == 0
    constructor(uint256 _limit) {
        limit = _limit;
    }

    /// @custom:requires count < limit
    /// @custom:ensures count == old(count) + 1
    function increment() external {
        count += 1;
    }
}

contract Bounded {
    uint256 cap;

    /// @custom:requires c > 0
    /// @custom:ensures cap == c
    constructor(uint256 c) {
        cap = c;
    }
}

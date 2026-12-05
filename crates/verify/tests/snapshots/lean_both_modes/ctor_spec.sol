// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A constructor's specs are exported over its arguments, the deployment's environment and the
// storage it leaves; `old`, which would read the state before deployment, is refused.
contract Limit {
    uint256 limit;
    address owner;
    uint256 count;

    /// @custom:requires _limit > 0
    /// @custom:ensures limit == _limit && owner == msg.sender && count == 0
    constructor(uint256 _limit) {
        limit = _limit;
        owner = msg.sender;
    }

    /// @custom:ensures count == old(count) + 1
    function bump() external {
        count += 1;
    }
}

contract Doubled {
    uint256 v;

    // The ensures reads the argument, though the body reassigns it.
    /// @custom:ensures v == 2 * a
    constructor(uint256 a) {
        a = a * 2;
        v = a;
    }
}

contract Old {
    uint256 v;

    /// @custom:ensures v == old(v) + 1
    constructor() {
        v = 1;
    }
}

// A spec function only the constructor's ensures calls is the constructor's, not the bundle's.
contract Helped {
    uint256 v;

    function twice(uint256 a) public pure returns (uint256) {
        return 2 * a;
    }

    /// @custom:ensures v == twice(a)
    constructor(uint256 a) {
        v = 2 * a;
    }

    /// @custom:ensures v == old(v)
    function keep() external {}
}

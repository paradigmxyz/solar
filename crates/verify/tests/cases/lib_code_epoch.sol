// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A state-changing call to a contract this function created, made from library code inlined
// into the contract, changes what view calls answer afterwards.
contract Box {
    uint256 v;

    function set(uint256 x) external {
        v = x;
    }

    function get() external view returns (uint256) {
        return v;
    }
}

library LB {
    function put(Box b, uint256 x) internal {
        b.set(x);
    }
}

contract LibCodeEpoch {
    function bad_stale_view(uint256 x) public {
        Box b = new Box();
        uint256 u = b.get();
        LB.put(b, x);
        uint256 w = b.get();
        assert(u == w);
    }

    function ok_same_view() public {
        Box b = new Box();
        uint256 u = b.get();
        uint256 w = b.get();
        assert(u == w);
    }
}

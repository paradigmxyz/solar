// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A view call made from library code inlined into the contract answers as the contract's own
// identical call: the library runs in the contract's context.
interface IV {
    function f(bytes32 id, uint256 x) external view returns (uint256);
}

library LV {
    function g(address a, bytes32 id, uint256 x) internal view returns (uint256) {
        return IV(a).f(id, x) / 2;
    }
}

contract ViewFromLib {
    uint256 s;

    function ok_same_answer(address a, bytes32 id, uint256 x) public view {
        uint256 u = LV.g(a, id, x);
        uint256 v = IV(a).f(id, x);
        assert(u == v / 2);
    }

    function bad_after_write(address a, bytes32 id, uint256 x) public {
        uint256 u = LV.g(a, id, x);
        s = s + 1;
        uint256 v = IV(a).f(id, x);
        assert(u == v / 2);
    }
}

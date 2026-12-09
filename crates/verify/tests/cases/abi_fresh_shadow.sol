// A library named abi is not the global: its encode may return its argument, so its result is no
// fresh memory, and a write through it is a write to the argument.
pragma solidity ^0.8.0;

library abi {
    function encode(uint256[] memory a) internal pure returns (uint256[] memory) {
        return a;
    }
}

contract FreshShadow {
    function set(uint256[] memory a) internal pure {
        a[0] = 7;
    }

    function bad_direct() public pure {
        uint256[] memory a = new uint256[](1);
        set(abi.encode(a));
        assert(a[0] == 0);
    }

    function fresh(uint256[] memory a) internal pure returns (uint256[] memory) {
        return abi.encode(a);
    }

    function bad_wrapper() public pure {
        uint256[] memory a = new uint256[](1);
        set(fresh(a));
        assert(a[0] == 0);
    }
}

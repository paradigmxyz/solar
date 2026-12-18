// A base's function and its override are different functions: calls of each are linked to an
// application of its own declaration, never one shared by name.
pragma solidity ^0.8.0;

contract B {
    function g(uint256[] memory a) internal pure virtual returns (uint256 r) {
        r = 1;
    }
}

contract C is B {
    function g(uint256[] memory a) internal pure override returns (uint256 r) {
        r = 2;
    }

    function bad_super_and_override(uint256[] memory a) external pure {
        uint256 x = super.g(a);
        uint256 y = g(a);
        /// @custom:assert x == y
    }
}

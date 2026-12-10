// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A loop's exits are the builtins sema resolves, not their spellings: `Shadow`'s `require` is its
// own function, which leaves no iteration, and `Paren`'s `(require)` is the builtin.
contract Shadow {
    function require(bool c) internal pure {
        c;
    }

    function f(uint256 n) external pure returns (uint256 s) {
        for (uint256 i = 0; i < n; i++) {
            require(i < 100);
            s += i;
        }
    }
}

contract Paren {
    function g(uint256 n) external pure returns (uint256 s) {
        for (uint256 i = 0; i < n; i++) {
            (require)(n > 0);
            assert(i < n);
            if (i == 7) revert("seven");
            s += i;
        }
    }
}

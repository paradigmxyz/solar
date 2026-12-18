// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

interface J {
    function h() external returns (uint256);
}

/// A base in another file: its body is the derived contract's code.
contract Base2 {
    function _run(address a) internal returns (uint256 r) {
        r = J(a).h();
        assembly {
            r := add(r, 1)
        }
    }
}

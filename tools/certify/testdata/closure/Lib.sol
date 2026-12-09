// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

interface I {
    function h() external returns (uint256);
}

/// A library in its own file: its internal functions run inline in every contract that names them.
library L {
    function f(address a) internal returns (uint256) {
        return I(a).h();
    }

    function g(address a) internal view returns (uint256 r) {
        assembly {
            r := extcodesize(a)
        }
    }
}

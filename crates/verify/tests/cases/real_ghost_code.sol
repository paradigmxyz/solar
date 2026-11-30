// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Code never reads a real ghost: the ghost rules refuse the file.
/// @custom:ghost real scaled
contract RealInCode {
    uint256 internal total;

    function leak() public view returns (bool) {
        return scaled > 0;
    }
}

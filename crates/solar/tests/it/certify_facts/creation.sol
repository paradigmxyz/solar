// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

/// `new` in the facts: memory allocation is not creation, CREATE2 is named by its salt, and a
/// creation in the constructor is refused like any other, never creation-only.
contract Child {
    uint256 public x;
}

contract Made {
    address public made;

    constructor() {
        made = address(new Child());
    }
}

contract Creations {
    function words(uint256 n) external pure returns (uint256) {
        uint256[] memory a = new uint256[](n);
        bytes memory b = new bytes(n);
        string memory s = new string(n);
        return a.length + b.length + bytes(s).length;
    }

    function plain() external returns (address) {
        return address(new Child());
    }

    function salted(bytes32 salt) external returns (address) {
        return address(new Child{salt: salt}());
    }
}

// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// A creation from abi.encodePacked(P, data) with a quiet prefix P is an external call again once
// the bytes may have changed before it: written in place, through another name or by assembly.
library StoreW {
    bytes constant PREFIX = hex"600b380380600b5f395ff3";

    function poke(bytes memory b) internal pure {
        b[0] = 0x33;
    }

    /// @custom:ensures true
    function storeWritten(bytes memory data) internal returns (address a) {
        bytes memory code = abi.encodePacked(PREFIX, data);
        poke(code);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
    }

    /// @custom:ensures true
    function storeAsmWritten(bytes memory data) internal returns (address a) {
        bytes memory code = abi.encodePacked(PREFIX, data);
        assembly {
            mstore8(add(code, 0x20), 0x33)
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
    }
}

/// @custom:invariant x == 0
contract QuietCreateWrites {
    bytes constant PREFIX = hex"600b380380600b5f395ff3";
    uint256 x;
    uint256 y;

    function setY(uint256 v) external {
        y = v;
    }

    // expect: contract invariant must hold before an external call
    function bad_written_in_place(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(PREFIX, data);
        code[0] = 0x33;
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }

    // expect: aliased memory is not modelled
    function bad_written_by_alias(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(PREFIX, data);
        bytes memory other = code;
        other[0] = 0x33;
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }

    /// @custom:ensures y == old(y)
    function bad_summary_written(bytes memory data) external {
        StoreW.storeWritten(data);
    }

    /// @custom:ensures y == old(y)
    function bad_summary_asm_written(bytes memory data) external {
        StoreW.storeAsmWritten(data);
    }
}

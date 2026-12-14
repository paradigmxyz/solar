// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

library Modes {
    enum Kind {
        Alpha,
        Beta,
        Gamma
    }
}

struct Item {
    address asset;
    uint256 amount;
}

struct Envelope {
    address owner;
    bytes payload;
}

contract DecodeAndAsm {
    // 1. Cross-file / qualified enum cast `Modes.Kind(x)`
    /// @custom:ensures result == (x == 1)
    function ok_qual_enum_cast(uint256 x) external pure returns (bool) {
        Modes.Kind k = Modes.Kind(x);
        return k == Modes.Kind.Beta;
    }

    /// @custom:ensures result == (x == 2)
    function bad_qual_enum_cast(uint256 x) external pure returns (bool) {
        Modes.Kind k = Modes.Kind(x);
        return k == Modes.Kind.Beta;
    }

    // 2. Assembly assignment to bytes4 with provably zero low bits vs dirty low bits
    /// @custom:ensures result == bytes4(0x11223344)
    function ok_asm_bytes4_const() external pure returns (bytes4 s) {
        assembly {
            s := shl(224, 0x11223344)
        }
    }

    /// @custom:ensures true
    function ok_asm_bytes4_masked(bytes memory reason) external pure returns (bytes4 selector) {
        require(reason.length >= 4);
        assembly {
            selector := and(mload(add(reason, 32)), shl(224, 0xffffffff))
        }
    }

    // expect: assembly assignment to `s` of type bytes4
    /// @custom:ensures true
    function bad_asm_bytes4_dirty() external pure returns (bytes4 s) {
        assembly {
            s := 1
        }
    }

    // 3. Read-only assembly (bubble revert) does not trigger false memory alias
    /// @custom:ensures __calls[target] == old(__calls[target]) + 1
    function ok_bubble_revert(address target, bytes memory data) external returns (bytes memory ret) {
        bool ok;
        (ok, ret) = target.call(data);
        if (!ok) {
            assembly {
                revert(add(ret, 32), mload(ret))
            }
        }
    }

    // 4. Cancun `mcopy` builtin into free memory
    /// @custom:ensures result == x
    function ok_mcopy(uint256 x, bytes memory sig) external pure returns (uint256 result) {
        assembly {
            let ptr := mload(0x40)
            let len := mload(sig)
            mcopy(add(ptr, 0x20), sig, add(len, 0x20))
        }
        return x;
    }

    /// @custom:ensures result == x + 1
    function bad_mcopy(uint256 x, bytes memory sig) external pure returns (uint256 result) {
        assembly {
            let ptr := mload(0x40)
            let len := mload(sig)
            mcopy(add(ptr, 0x20), sig, add(len, 0x20))
        }
        return x;
    }

    // 5. `abi.decode(..., (Item[]))` struct array support
    /// @custom:ensures result >= 1
    function ok_decode_struct_arr(bytes calldata data) external pure returns (uint256) {
        Item[] memory items = abi.decode(data, (Item[]));
        require(items.length >= 1);
        return items.length;
    }

    /// @custom:ensures result >= 2
    function bad_decode_struct_arr(bytes calldata data) external pure returns (uint256) {
        Item[] memory items = abi.decode(data, (Item[]));
        require(items.length >= 1);
        return items.length;
    }

    // 6. Deterministic nested `bytes` field in `abi.decode(..., (Envelope))`
    /// @custom:ensures result == keccak256(abi.decode(data, (Envelope)).payload)
    function ok_decode_nested_bytes(bytes calldata data) external pure returns (bytes32) {
        Envelope memory env = abi.decode(data, (Envelope));
        return keccak256(env.payload);
    }

    /// @custom:ensures result == keccak256(abi.decode(data, (Envelope)).payload)
    function bad_decode_nested_bytes(bytes calldata data) external pure returns (bytes32) {
        Envelope memory env = abi.decode(data, (Envelope));
        return keccak256(abi.encode(env.owner));
    }
}

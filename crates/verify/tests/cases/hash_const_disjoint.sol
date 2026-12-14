// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Constant-folded `keccak256("...")` literals preserve `sv_keccak(len, val)` provenance:
// distinct-length tags are provably disjoint from 64-byte mapping slots and 32-byte array slots
// purely from `sv_keccak`'s injectivity, while equal 64-byte preimages can still collide.

contract HashConstDisjoint {
    bytes32 internal constant TAG_SLOT = keccak256("example.storage.tag");
    bytes32 internal constant MAP64 =
        keccak256(
            hex"00000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002"
        );

    /// @custom:ensures result != TAG_SLOT
    function ok_disjoint_from_mapping_slot(uint256 key, uint256 baseSlot) external pure returns (bytes32 result) {
        return keccak256(abi.encode(key, baseSlot));
    }

    /// @custom:ensures result != TAG_SLOT
    function ok_disjoint_from_asm_mapping_slot(uint256 key, uint256 baseSlot) external pure returns (bytes32 result) {
        assembly {
            mstore(0x00, key)
            mstore(0x20, baseSlot)
            result := keccak256(0x00, 0x40)
        }
    }

    /// @custom:ensures result != TAG_SLOT
    function ok_disjoint_from_array_slot(uint256 baseSlot) external pure returns (bytes32 result) {
        return keccak256(abi.encode(baseSlot));
    }

    /// @custom:ensures result == keccak256("ok")
    function ok_matches_asm_same_bytes() external pure returns (bytes32 result) {
        assembly {
            mstore(0x00, "ok")
            result := keccak256(0x00, 0x02)
        }
    }

    /// @custom:ensures result != MAP64
    function bad_same_64byte_preimage(uint256 key, uint256 baseSlot) external pure returns (bytes32 result) {
        return keccak256(abi.encode(key, baseSlot));
    }

    /// @custom:requires key != 1 || baseSlot != 2
    /// @custom:ensures result != MAP64
    function ok_same_64byte_distinct_key(uint256 key, uint256 baseSlot) external pure returns (bytes32 result) {
        return keccak256(abi.encode(key, baseSlot));
    }
}

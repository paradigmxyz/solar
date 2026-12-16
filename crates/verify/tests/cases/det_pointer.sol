// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A pure function of memory values is deterministic only where its assembly reads values, not
// pointers: `mload(p)` is a length only for a dynamic memory array `p` (of a struct it reads a
// field, here a pointer), and the hash of an array's words is a function of its values only for
// elements of value types (an array of arrays holds pointers).
struct Box {
    uint256[] xs;
}

library Ptr {
    function peek(Box memory b) internal pure returns (uint256 r) {
        assembly ("memory-safe") {
            r := mload(b)
        }
    }

    function nested(uint256[] memory xs) internal pure returns (uint256 r) {
        uint256[][] memory a = new uint256[][](1);
        a[0] = xs;
        assembly ("memory-safe") {
            r := keccak256(add(a, 32), mul(mload(a), 32))
        }
    }

    function len(uint256[] memory xs) internal pure returns (uint256 r) {
        assembly ("memory-safe") {
            r := mload(xs)
        }
    }
}

contract DetPointer {
    function bad_struct_pointer() external pure {
        Box memory a = Box(new uint256[](1));
        Box memory b = Box(new uint256[](1));
        uint256 x = Ptr.peek(a);
        uint256 y = Ptr.peek(b);
        /// @custom:assert x == y
        x = x + 0;
    }

    function bad_nested_words() external pure {
        uint256[] memory a = new uint256[](1);
        uint256[] memory b = new uint256[](1);
        uint256 x = Ptr.nested(a);
        uint256 y = Ptr.nested(b);
        /// @custom:assert x == y
        x = x + 0;
    }

    function ok_array_length() external pure {
        uint256[] memory a = new uint256[](3);
        uint256[] memory b = new uint256[](3);
        uint256 x = Ptr.len(a);
        uint256 y = Ptr.len(b);
        /// @custom:assert x == y
        x = x + 0;
    }
}

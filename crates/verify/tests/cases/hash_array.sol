// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A pure function of memory structs and arrays (HashLib.hashMarket's shape: hashes its
// collateral entries into a new array, then hashes the array's words in assembly) returns equal
// values for equal arguments, and assembly keccak256 over a memory array's words is
// keccak256(abi.encodePacked(array)).
struct CP {
    address token;
    uint256 lltv;
}

struct M {
    uint256 chainId;
    CP[] cps;
}

library H {
    function hcp(CP memory c) internal pure returns (bytes32) {
        return keccak256(abi.encode(uint256(7), c.token, c.lltv));
    }

    function hm(M memory m) internal pure returns (bytes32) {
        bytes32[] memory hs = new bytes32[](m.cps.length);
        for (uint256 i = 0; i < m.cps.length; i++) {
            hs[i] = hcp(m.cps[i]);
        }
        bytes32 h;
        assembly ("memory-safe") {
            h := keccak256(add(hs, 0x20), mul(mload(hs), 0x20))
        }
        return keccak256(abi.encode(uint256(9), m.chainId, h));
    }

    // the address of new memory: two calls differ
    function fresh(uint256 x) internal pure returns (uint256 r) {
        uint256[] memory t = new uint256[](x);
        assembly {
            r := t
        }
    }
}

contract HashArray {
    function ok_det(M memory m) public pure {
        bytes32 a = H.hm(m);
        bytes32 b = H.hm(m);
        /// @custom:assert a == b
    }

    function ok_packed(bytes32[] memory hs) public pure {
        bytes32 h;
        assembly ("memory-safe") {
            h := keccak256(add(hs, 0x20), shl(5, mload(hs)))
        }
        /// @custom:assert h == keccak256(abi.encodePacked(hs))
    }

    function bad_words_other(bytes32[] memory a, bytes32[] memory b) public pure {
        bytes32 h;
        assembly ("memory-safe") {
            h := keccak256(add(a, 0x20), mul(mload(a), 0x20))
        }
        /// @custom:assert h == keccak256(abi.encodePacked(b))
    }

    function bad_fresh(uint256 x) public pure {
        uint256 a = H.fresh(x);
        uint256 b = H.fresh(x);
        /// @custom:assert a == b
    }
}

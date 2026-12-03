//@ codegen-matrix: standard
//@[mir] run-call: overlap 256 => true
//@[gas] run-call: overlap 256 => false
//@[size] run-call: overlap 256 => false
//@[mir] run-call: overlapPlain 256 => true
//@[gas] run-call: overlapPlain 256 => false
//@[size] run-call: overlapPlain 256 => false
//@[mir] run-call: calleeOverlap 256 => true
//@[gas] run-call: calleeOverlap 256 => false
//@[size] run-call: calleeOverlap 256 => false
//@[mir] run-call: encode 300 => 64300
//@[gas] run-call: encode 300 => 1002
//@[size] run-call: encode 300 => 1002
//@[mir] run-call: calleeRewind 300 => 300000
//@[gas] run-call: calleeRewind 300 => 1002
//@[size] run-call: calleeRewind 300 => 1002

// After assembly moves the free memory pointer back below a live object, with or without the
// memory-safe marker and also in a callee, a later allocation or encoding overwrites the object in
// `solc` and at `-O none`. With optimization, element cleanup drops the mask of an overwritten
// narrow element, and a small constant-size object gets a static address that keeps its contents.
contract FmpRewindLiveObject {
    struct S {
        uint256 x;
        uint256 y;
    }

    function overlap(uint256 n) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        assembly ("memory-safe") {
            mstore(0x40, add(a, 32))
        }
        uint256[] memory b = new uint256[](n);
        b;
        return a[0] == 0;
    }

    function overlapPlain(uint256 n) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        assembly {
            mstore(0x40, add(a, 32))
        }
        uint256[] memory b = new uint256[](n);
        b;
        return a[0] == 0;
    }

    function calleeOverlap(uint256 n) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        uint256 p;
        assembly ("memory-safe") {
            p := add(a, 32)
        }
        _rewind(p);
        uint256[] memory b = new uint256[](n);
        b;
        return a[0] == 0;
    }

    function encode(uint256 n) external pure returns (uint256) {
        uint256 m;
        assembly ("memory-safe") {
            m := mload(0x40)
        }
        S memory s = S(1, 2);
        assembly ("memory-safe") {
            mstore(0x40, m)
        }
        bytes memory b = abi.encode(n, n);
        b;
        return s.x * 1000 + s.y;
    }

    function calleeRewind(uint256 n) external pure returns (uint256) {
        uint256 m;
        assembly ("memory-safe") {
            m := mload(0x40)
        }
        S memory s = S(1, 2);
        _rewind(m);
        uint256[] memory b = new uint256[](n);
        b;
        return s.x * 1000 + s.y;
    }

    /// @custom:solar-inline never
    function _rewind(uint256 p) private pure {
        assembly ("memory-safe") {
            mstore(0x40, p)
        }
    }
}

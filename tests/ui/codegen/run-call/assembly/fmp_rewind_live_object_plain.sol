//@ codegen-matrix: standard
//@[mir] run-call: overlap 256 => true
//@[gas] run-call: overlap 256 => false
//@[size] run-call: overlap 256 => false
//@[mir] run-call: encode 300 => 64300
//@[gas] run-call: encode 300 => 1002
//@[size] run-call: encode 300 => 1002

// The same as `fmp_rewind_live_object.sol` with assembly that is not marked memory-safe, which
// changes how the whole module is optimized. See CODEGEN-039 in docs/SOLC_DIVERGENCE.md.
contract FmpRewindLiveObjectPlain {
    struct S {
        uint256 x;
        uint256 y;
    }

    function overlap(uint256 n) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        assembly {
            mstore(0x40, add(a, 32))
        }
        uint256[] memory b = new uint256[](n);
        b;
        return a[0] == 0;
    }

    function encode(uint256 n) external pure returns (uint256) {
        uint256 m;
        assembly {
            m := mload(0x40)
        }
        S memory s = S(1, 2);
        assembly {
            mstore(0x40, m)
        }
        bytes memory b = abi.encode(n, n);
        b;
        return s.x * 1000 + s.y;
    }
}

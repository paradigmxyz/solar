//@ codegen-matrix: standard
//@ run-call: low 7 => 42, [42, 42]
//@ run-call: allocated 7 => 42, [7, 123]

// An external function that returns a memory aggregate encodes its static return data from
// `0x80`. Assembly in `low` places the returned array at `0x80` without allocating it, so
// encoding the first return value overwrites the array before it is read, where solc returns
// `42, [7, 123]` as for `allocated`. See CODEGEN-009 in docs/SOLC_DIVERGENCE.md.
contract C {
    function low(uint256 x) external pure returns (uint256, uint256[2] memory) {
        uint256[2] memory a;
        assembly {
            a := 0x80
            mstore(a, x)
            mstore(add(a, 32), 123)
            mstore(0x40, add(a, 64))
        }
        return (42, a);
    }

    function allocated(uint256 x) external pure returns (uint256, uint256[2] memory) {
        uint256[2] memory a;
        assembly {
            a := mload(0x40)
            mstore(a, x)
            mstore(add(a, 32), 123)
            mstore(0x40, add(a, 64))
        }
        return (42, a);
    }
}

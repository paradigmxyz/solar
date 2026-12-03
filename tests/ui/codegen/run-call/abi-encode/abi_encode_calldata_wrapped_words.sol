//@ codegen-matrix: standard
//@ run-call: signedWords [] => 0x0000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000
//@ run-call: unsignedWords [] => 0x0000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000

// Assembly points a calldata array of two full words at `2**256 - 28`, so its second element wraps
// to address 4. We encode both arrays with one copy from the wrapped start, which reads zeros. solc
// does the same for `uint256[]` but loads each `int256` element at its own address, so it encodes
// `calldataload(4)`, the head offset `0x20`, as the second element. See CODEGEN-038 in
// docs/SOLC_DIVERGENCE.md.
contract C {
    function signedWords(int256[] calldata p) external pure returns (bytes memory) {
        assembly {
            p.offset := sub(0, 28)
            p.length := 2
        }
        return abi.encode(p);
    }

    function unsignedWords(uint256[] calldata p) external pure returns (bytes memory) {
        assembly {
            p.offset := sub(0, 28)
            p.length := 2
        }
        return abi.encode(p);
    }
}

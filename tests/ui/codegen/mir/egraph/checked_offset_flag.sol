//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ compile-flags: --no-warnings
//@ run-call: viaField 5, 0 => 0x4c674117131cbcdbf0c0559124f7d7913d38c92629feab3638574c9e053fe338
//@ run-call: viaField 5, 200 => 0x4c674117131cbcdbf0c0559124f7d7913d38c92629feab3638574c9e053fe338

// Each round steps `s` back one byte while many values stay live in spill slots. The e-graph
// rewrites the field address `(s - 0x21) + 0x20` to `s + MAX`; the flag that marks the addition
// as a checked offset from a memory object describes the old operands, so the rewrite drops it,
// and the store below the heap start stays protected.
contract StaleCheckedObjectOffset {
    struct S {
        uint256 a;
        uint256 b;
    }

    function viaField(uint256 a, uint256 n) external pure returns (bytes32 result) {
        bytes32 h0 = keccak256(abi.encodePacked(a, uint256(0)));
        bytes32 h1 = keccak256(abi.encodePacked(a, uint256(1)));
        bytes32 h2 = keccak256(abi.encodePacked(a, uint256(2)));
        bytes32 h3 = keccak256(abi.encodePacked(a, uint256(3)));
        bytes32 h4 = keccak256(abi.encodePacked(a, uint256(4)));
        bytes32 h5 = keccak256(abi.encodePacked(a, uint256(5)));
        bytes32 h6 = keccak256(abi.encodePacked(a, uint256(6)));
        bytes32 h7 = keccak256(abi.encodePacked(a, uint256(7)));
        bytes32 h8 = keccak256(abi.encodePacked(a, uint256(8)));
        bytes32 h9 = keccak256(abi.encodePacked(a, uint256(9)));
        bytes32 h10 = keccak256(abi.encodePacked(a, uint256(10)));
        bytes32 h11 = keccak256(abi.encodePacked(a, uint256(11)));
        bytes32 h12 = keccak256(abi.encodePacked(a, uint256(12)));
        bytes32 h13 = keccak256(abi.encodePacked(a, uint256(13)));
        bytes32 h14 = keccak256(abi.encodePacked(a, uint256(14)));
        bytes32 h15 = keccak256(abi.encodePacked(a, uint256(15)));
        bytes32 h16 = keccak256(abi.encodePacked(a, uint256(16)));
        bytes32 h17 = keccak256(abi.encodePacked(a, uint256(17)));
        bytes32 h18 = keccak256(abi.encodePacked(a, uint256(18)));
        bytes32 h19 = keccak256(abi.encodePacked(a, uint256(19)));
        bytes32 h20 = keccak256(abi.encodePacked(a, uint256(20)));
        bytes32 h21 = keccak256(abi.encodePacked(a, uint256(21)));
        bytes32 h22 = keccak256(abi.encodePacked(a, uint256(22)));
        bytes32 h23 = keccak256(abi.encodePacked(a, uint256(23)));
        if (n != 0) {
            S memory s;
            assembly {
                s := sub(mload(0x40), 0x9f)
            }
            for (uint256 q = n; q > 0; --q) {
                assembly {
                    s := sub(s, 0x21)
                }
                s.b = 0;
                assembly {
                    s := add(s, 0x20)
                }
            }
        }
        result = h0 ^ h1 ^ h2 ^ h3 ^ h4 ^ h5 ^ h6 ^ h7 ^ h8 ^ h9 ^ h10 ^ h11 ^ h12 ^ h13 ^ h14 ^ h15 ^ h16 ^ h17 ^ h18 ^ h19 ^ h20 ^ h21 ^ h22 ^ h23;
    }
}

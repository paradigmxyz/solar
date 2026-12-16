//@ codegen-matrix: standard
//@ compile-flags: --allow=0067
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: unaligned => 192, 2
//@ run-call: aligned => 192, 32
//@ run-call: scalar => 192, 1
//@ run-call: memory_bytes => 288, 2

// Assembly that reads `msize` observes how far memory reaches. A literal or scalar tail writes
// only its own padded word, so an `abi.encodePacked` of `hex"0102"` reaches no further than the
// 64-byte object; only a memory or calldata byte copy adds solc's trailing clear word.
contract PackedMsize {
    function unaligned() external pure returns (uint256 m, uint256 length) {
        bytes memory b = abi.encodePacked(hex"0102");
        assembly {
            m := msize()
        }
        length = b.length;
    }

    function aligned() external pure returns (uint256 m, uint256 length) {
        bytes memory b = abi.encodePacked(bytes32(uint256(1)));
        assembly {
            m := msize()
        }
        length = b.length;
    }

    function scalar() external pure returns (uint256 m, uint256 length) {
        bytes memory b = abi.encodePacked(uint8(1));
        assembly {
            m := msize()
        }
        length = b.length;
    }

    function memory_bytes() external pure returns (uint256 m, uint256 length) {
        bytes memory src = hex"0102";
        bytes memory b = abi.encodePacked(src);
        assembly {
            m := msize()
        }
        length = b.length;
    }
}

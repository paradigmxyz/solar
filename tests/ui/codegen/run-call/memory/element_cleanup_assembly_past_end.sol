//@ codegen-matrix: standard
//@ run-call: pastEnd [0], [256] => 0
//@ run-call: interiorIndex [2], [256], 1 => true

// A word assembly reads at a constant offset past an array's end is not one of its elements, so
// its mask stays even when every element of the array is narrow. So does an indexed read through
// a pointer assembly moved into the array, which reaches past its end.
contract ElementCleanupAssemblyPastEnd {
    function pastEnd(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256 r) {
        assembly ("memory-safe") {
            r := and(mload(add(a, 32)), 255)
        }
        b;
    }

    function interiorIndex(uint8[] memory a, uint256[] memory c, uint256 i) external pure returns (bool) {
        uint8[] memory b;
        assembly ("memory-safe") {
            b := add(a, 0x20)
        }
        c;
        return b[i] == 0;
    }
}

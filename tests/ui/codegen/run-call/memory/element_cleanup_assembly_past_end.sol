//@ codegen-matrix: standard
//@ run-call: pastEnd [0], [256] => 0

// A word assembly reads at a constant offset past an array's end is not one of its elements, so
// its mask stays even when every element of the array is narrow.
contract ElementCleanupAssemblyPastEnd {
    function pastEnd(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256 r) {
        assembly ("memory-safe") {
            r := and(mload(add(a, 32)), 255)
        }
        b;
    }
}

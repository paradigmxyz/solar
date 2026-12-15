//@ compile-flags: -Ogas
//@ run-call: size => 96
//@ run-call: sizeAfterRead 1 => 96

// `msize` reports the memory that starting the free memory pointer expands, so an entry that
// reads it still stores the pointer, as solc's preamble does.
contract EntryFreeMemoryMsize {
    function size() external pure returns (uint256 value) {
        assembly {
            value := msize() //~ WARN: `msize` is not exact when optimizing
        }
    }

    function sizeAfterRead(uint256 word) external pure returns (uint256 value) {
        assembly {
            mstore(0, word)
            value := msize() //~ WARN: `msize` is not exact when optimizing
        }
    }
}

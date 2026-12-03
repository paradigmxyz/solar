//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: safe 256, 1 => true
//@ run-call: plain 256, 1 => true

// Assembly that stores a larger length into a constant-size array lets an index pass the bounds
// check past the allocation, into the next object's header. The read keeps its element mask.

contract AssemblyForgedConstantLength {
    function safe(uint256 n, uint256 i) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        assembly ("memory-safe") { mstore(a, 3) }
        uint256[] memory b = new uint256[](n);
        b;
        return a[i] == 0;
    }

    function plain(uint256 n, uint256 i) external pure returns (bool) {
        uint8[] memory a = new uint8[](1);
        assembly { mstore(a, 3) }
        uint256[] memory b = new uint256[](n);
        b;
        return a[i] == 0;
    }
}

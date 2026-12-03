//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: neighbour 256, 1 => 0
//@ run-call: throughCallee 256, 1 => 0

// Assembly that writes past one array reaches the next array's length. The bounds check of the
// neighbour then passes for words past its allocation, whose width no array bound covers, so
// its element reads keep their masks.

contract AssemblyNeighbourLength {
    function neighbour(uint256 n, uint256 i) external pure returns (uint256) {
        uint8[] memory a = new uint8[](1);
        uint8[] memory b = new uint8[](1);
        uint256[] memory c = new uint256[](n);
        assembly ("memory-safe") { mstore(add(a, 64), 3) }
        c;
        return b[i];
    }

    /// @custom:solar-inline never
    function overrun(uint8[] memory a) internal pure {
        assembly ("memory-safe") { mstore(add(a, 64), 3) }
    }

    function throughCallee(uint256 n, uint256 i) external pure returns (uint256) {
        uint8[] memory a = new uint8[](1);
        uint8[] memory b = new uint8[](1);
        uint256[] memory c = new uint256[](n);
        overrun(a);
        c;
        return b[i];
    }
}

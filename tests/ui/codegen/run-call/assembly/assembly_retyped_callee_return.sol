//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: retypedReturn 256 => [1, 0, 0]

// An array that assembly retypes keeps its own type when it is encoded, whatever width the
// function that built it published.

contract AssemblyRetypedCalleeReturn {
    /// @custom:solar-inline never
    function make() internal pure returns (uint8[] memory r) {
        r = new uint8[](1);
    }

    function retypedReturn(uint256 v) external pure returns (uint8[3] memory x) {
        assembly ("memory-safe") { mstore(add(mload(0x40), 0x40), v) }
        uint8[] memory made = make();
        assembly ("memory-safe") { x := made }
    }
}

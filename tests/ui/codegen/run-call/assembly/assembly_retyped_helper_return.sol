//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: retyped 256 => [1, 0, 0]

// An external function that returns what an assembly-retyping helper returns encodes the array
// with its own type, whatever width the function that built it published.

contract AssemblyRetypedHelperReturn {
    /// @custom:solar-inline never
    function dirty(uint256 v) internal pure {
        assembly ("memory-safe") {
            for { let i := 0 } lt(i, 0x200) { i := add(i, 0x20) } { mstore(add(mload(0x40), i), v) }
        }
    }

    /// @custom:solar-inline never
    function make() internal pure returns (uint8[] memory r) {
        r = new uint8[](1);
    }

    /// @custom:solar-inline never
    function retype() internal pure returns (uint8[3] memory x) {
        uint8[] memory made = make();
        assembly ("memory-safe") { x := made }
    }

    function retyped(uint256 v) external pure returns (uint8[3] memory) {
        dirty(v);
        return retype();
    }
}

//@ compile-flags: -Ogas -Zmir-pipeline=dce,merge-equivalent-functions -Zdump=mir
//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""

// Two bodies that differ only in the mark of assembly that assigns a memory reference stay apart:
// element cleanup, which may run after the merge in a custom pipeline, trusts the unmarked one.
contract AssemblyWriteMark {
    /// @custom:solar-inline never
    function same(uint8[] memory p) internal pure returns (uint8[] memory r) {
        r = p;
    }

    /// @custom:solar-inline never
    function retype(uint8[] memory p) internal pure returns (uint8[] memory r) {
        assembly ("memory-safe") {
            r := p
        }
    }

    // CHECK-LABEL: fn @f(
    // CHECK: icall @same, arg0
    // CHECK: icall @retype, arg0
    function f(uint8[] memory a) external pure returns (uint8[] memory, uint8[] memory) {
        return (same(a), retype(a));
    }
}

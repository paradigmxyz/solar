//@ codegen-matrix: standard
//@ run-call: run [], [256] => [0]

// Removing the unused first parameter of `_middle` renumbers `b`, which must not inherit the
// element width proved for the removed `uint8[]`: the `uint16` word the call returns as a `uint8`
// array still needs its return cleanup.
contract ElementCleanupPrunedArgs {
    /// @custom:solar-inline never
    function _narrow(uint16[] memory b) internal pure returns (uint8[] memory r) {
        assembly ("memory-safe") {
            r := b
        }
    }

    /// @custom:solar-inline never
    function _middle(uint8[] memory, uint16[] memory b) internal pure returns (uint8[] memory) {
        return _narrow(b);
    }

    function run(uint8[] memory a, uint16[] memory b) external pure returns (uint8[] memory) {
        return _middle(a, b);
    }
}

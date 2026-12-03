//@ codegen-matrix: standard
//@ compile-flags: --no-warnings
//@ run-call: f 5 => 5, 7

// The read is in a later block than the call. The call returns its extra result on the stack
// instead of publishing the pointer to scratch word 0x20, so the read returns the callee's word,
// as in solc.
contract C {
    function g(uint256 v) internal pure returns (uint256 a, uint256 b) {
        assembly ("memory-safe") {
            mstore(32, 7)
            a := v
        }
        if (a == 0) revert();
    }

    function f(uint256 v) external pure returns (uint256 a, uint256 s) {
        (a,) = g(v);
        if (a > 3) {
            assembly ("memory-safe") {
                s := mload(32)
            }
        }
    }

    // A second caller keeps `g` from being inlined.
    function other(uint256 v) external pure returns (uint256 a) {
        (a,) = g(v + 1);
    }
}

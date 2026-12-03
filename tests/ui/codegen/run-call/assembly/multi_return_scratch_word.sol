//@ codegen-matrix: standard
//@ compile-flags: --no-warnings
//@ run-call: f 5 => 5, 7

// MIR models an internal call that returns several words as writing the pointer to its result
// buffer to scratch word 0x20. Assembly that reads the word after the call expects the callee's own
// store, as solc keeps it: the read must not pass for the call's read of the pointer.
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
        assembly ("memory-safe") {
            s := mload(32)
        }
    }

    // A second caller keeps `g` from being inlined.
    function other(uint256 v) external pure returns (uint256 a) {
        (a,) = g(v + 1);
    }
}

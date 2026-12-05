//@ codegen-matrix: standard
//@ run-call: a; value=1 => 42
//@ run-call-fail: a => 0x
// A calldata size check whose reject path runs code before reverting is not the ABI head guard,
// so dispatch must not hoist it and skip that code.

contract C {
    function a() external payable returns (uint256) {
        uint256 size;
        assembly { size := calldatasize() }
        if (size < 5) {
            early();
            revert();
        }
        return 1;
    }

    function b() external payable returns (uint256) {
        uint256 size;
        assembly { size := calldatasize() }
        if (size < 5) {
            early();
            revert();
        }
        return 2;
    }

    /// @custom:solar-inline never
    function early() internal {
        assembly {
            if callvalue() {
                sstore(0, 1)
                mstore(0, 42)
                return(0, 32)
            }
        }
    }
}

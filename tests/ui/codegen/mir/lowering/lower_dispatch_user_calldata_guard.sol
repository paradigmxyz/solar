//@ revisions: none gas size
//@[none] compile-flags: -Onone
//@[gas] compile-flags: -Ogas
//@[size] compile-flags: -Osize
//@ run-call: a; value=1 => 42
//@ run-call-fail: a => 0x
// A calldata size check written in assembly after other code is not the ABI head guard, so
// dispatch must not hoist it above that code.

contract C {
    function a() external payable returns (uint256) {
        early();
        assembly { if lt(calldatasize(), 5) { revert(0, 0) } }
        return 1;
    }

    function b() external payable returns (uint256) {
        early();
        assembly { if lt(calldatasize(), 5) { revert(0, 0) } }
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

//@ codegen-matrix: standard
//@ run-call-fail: f false; gas=1000000 => 0x
//@[mir] normalize-stdout-test: "(?s).+" -> ""

contract C {
    // A failing require with a long message writes it at the free memory pointer, so the store
    // to the pointer before the require stays: the revert runs out of gas instead of returning
    // the message.
    function f(bool ok) external pure returns (uint256) {
        assembly {
            mstore(0x40, shl(255, 1))
        }
        require(ok, "0123456789012345678901234567890123");
        assembly {
            mstore(0x40, 0x80)
        }
        return 1;
    }
}

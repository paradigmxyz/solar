//@ revisions: default debug
//@[debug] compile-flags: --revert-strings debug

// Creation code rejects value with the same revert data whether the constructor is implicit or
// explicit, and for libraries.
//@ run-call: implicitCtor
//@ run-call: explicitCtor
//@ run-call: libraryCtor
//@[default] run-call-fail: implicitCtor; value=1 => 0x
//@[default] run-call-fail: explicitCtor; value=1 => 0x
//@[default] run-call-fail: libraryCtor; value=1 => 0x
//@[debug] run-call-fail: implicitCtor; value=1 => Error("Ether sent to non-payable function")
//@[debug] run-call-fail: explicitCtor; value=1 => Error("Ether sent to non-payable function")
//@[debug] run-call-fail: libraryCtor; value=1 => Error("Ether sent to non-payable function")

contract Implicit {}

contract Explicit {
    constructor() {}
}

library Lib {
    function f() external pure returns (uint256) {
        return 1;
    }
}

contract Factory {
    function implicitCtor() external payable {
        deploy(type(Implicit).creationCode);
    }

    function explicitCtor() external payable {
        deploy(type(Explicit).creationCode);
    }

    function libraryCtor() external payable {
        deploy(type(Lib).creationCode);
    }

    function deploy(bytes memory code) internal {
        assembly {
            if iszero(create(callvalue(), add(code, 32), mload(code))) {
                returndatacopy(0, 0, returndatasize())
                revert(0, returndatasize())
            }
        }
    }
}

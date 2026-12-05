//@ filecheck:
// CHECK: @module
//@ codegen-matrix: standard
//@ run-call: ConstructorModifierTwice::count => 4

// One constructor inlines the same modifier for itself and for its base.
contract ConstructorModifierTwiceBase {
    uint256 public count;

    modifier counted() {
        count++;
        _;
        count++;
    }

    constructor() counted {}
}

contract ConstructorModifierTwice is ConstructorModifierTwiceBase {
    constructor() counted {}
}

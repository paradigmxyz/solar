//@ codegen-matrix: standard
//@ normalize-stdout-test: "(?s).+" -> ""
//@ run-call: x() => 3
// A base constructor's modifiers run around its body, resolved in the contract deployed: here
// the override runs the body (x = 0 * 2) before adding.
abstract contract Base {
    uint256 public x;

    modifier add(uint256 k) virtual {
        x += k;
        _;
    }

    constructor(uint256 a) add(a) {
        x = x * 2;
    }
}

contract Derived is Base {
    modifier add(uint256 k) override {
        _;
        x += k;
    }

    constructor() Base(3) {}
}

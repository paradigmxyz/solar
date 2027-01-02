//@ codegen-matrix: standard
//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""
//@ run-call: Derived::run => 4, 9

abstract contract Base {
    function pair(uint256 a, uint256 b) external virtual returns (uint256, uint256);

    // Both the parameter names and the call kind come from Base.pair.
    // CHECK-LABEL: fn @run
    // CHECK: = call
    function run() external returns (uint256, uint256) {
        return this.pair({b: 9, a: 4});
    }
}

contract Derived is Base {
    function pair(uint256 b, uint256 a) external pure override returns (uint256, uint256) {
        return (b, a);
    }
}

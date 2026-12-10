//@ codegen-matrix: standard
//@ normalize-stdout-test: "(?s).+" -> ""
//@ run-call: thrice() => 1
//@ run-call: twice() => 1
//@ run-call: twiceParam(uint256) 5 => 6
//@ run-call: stacked() => 42
//@ run-call: stackedX() => 3
// Each `_` runs the function body as a call of its own: the return variables start at zero and
// the parameters are as the modifier received them, also when `_` runs more than once.
contract ModifierReruns {
    uint256 public x;

    modifier loop3() {
        for (uint256 i; i < 3; i++) {
            _;
        }
    }

    modifier two() {
        _;
        _;
    }

    modifier once() {
        for (uint256 i = 0; i < 10; i++) { //~ WARN: unreachable code
            _;
            ++x;
            return;
        }
    }

    function thrice() public pure loop3 returns (uint256 result) {
        result += 1;
    }

    function twice() public pure two returns (uint256 result) {
        result += 1;
    }

    function twiceParam(uint256 p) public pure two returns (uint256 result) {
        p += 1;
        result = p;
    }

    function stacked() public once once once returns (uint256) { //~ WARN: unnamed return variable can remain unassigned
        return 42;
    }

    function stackedX() public returns (uint256) {
        stacked();
        return x;
    }
}

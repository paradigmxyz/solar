pragma solidity ^0.8.20;
// Inferred contract invariants: a state variable that no entry point but the constructor can
// write keeps the value the constructor leaves it. Where that is one constant on every normal
// exit of the constructor, `x == c` (or `a.length == c`) is a contract invariant, checked as
// every invariant is. Each bad_* reads a variable something else can write, or that the
// constructor does not fix, and claims what holds only right after deployment.
interface IHook {
    function ping() external;
}

contract Fixed {
    uint256 x;
    uint256[] a;
    bool f;
    int256 n;

    constructor() {
        x = 7;
        a.push(1);
        a.push(2);
        f = true;
        n = -3;
    }

    /// @custom:ensures result == 7
    function ok_x() external view returns (uint256) {
        return x;
    }

    /// @custom:ensures result == 2
    function ok_len() external view returns (uint256) {
        return a.length;
    }

    /// @custom:ensures result
    function ok_flag() external view returns (bool) {
        return f;
    }

    /// @custom:ensures result == -3
    function ok_neg() external view returns (int256) {
        return n;
    }

    /// The element is not fixed by a length.
    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_elem() external view returns (uint256) {
        return a[1];
    }
}

contract FixedOnReturn {
    uint256 x;

    /// Only the paths that return count: x is 3 wherever the constructor returns.
    constructor(uint256 p) {
        if (p == 0) revert();
        x = 3;
    }

    /// @custom:ensures result == 3
    function ok_x() external view returns (uint256) {
        return x;
    }
}

contract ByEntry {
    uint256 x;

    constructor() {
        x = 1;
    }

    function set(uint256 v) external {
        x = v;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByParam {
    uint256 x;

    constructor(uint256 p) {
        x = p;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 0
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByHelper {
    uint256 x;

    constructor() {
        x = 1;
    }

    function _w() internal {
        x = 2;
    }

    function poke() external {
        _w();
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByModifier {
    uint256 x;

    constructor() {
        x = 1;
    }

    modifier m() {
        x = 2;
        _;
    }

    function poke() external m {}

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract BySlot {
    uint256 x;

    constructor() {
        x = 1;
    }

    function poke() external {
        assembly {
            sstore(x.slot, 2)
        }
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByReceive {
    uint256 x;

    constructor() {
        x = 1;
    }

    receive() external payable {
        x = 2;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByDelegate {
    uint256 x;

    constructor() {
        x = 1;
    }

    function run(address t) external {
        (bool ok,) = t.delegatecall("");
        ok;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract Base {
    uint256 x;

    function set() external {
        x = 2;
    }
}

contract ByBase is Base {
    constructor() {
        x = 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByReentry {
    uint256 x;

    constructor() {
        x = 1;
    }

    function f(IHook h) external {
        x = 2;
        h.ping();
        x = 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_read() external view returns (uint256) {
        return x;
    }
}

contract ByPop {
    uint256[] a;

    constructor() {
        a.push(1);
    }

    function drop() external {
        a.pop();
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 1
    function bad_len() external view returns (uint256) {
        return a.length;
    }
}

// A base's private variable and a derived contract's of one name are two variables, each keyed by
// its declaration: neither is inferred, whatever the constructors leave them. A variable of the
// same contracts whose name no other shares still is.
contract ShadowBase {
    uint256 private s;

    constructor() {
        s = 1;
    }
}

contract Shadowed is ShadowBase {
    uint256 private s;
    uint256 u;

    constructor() {
        s = 2;
        u = 5;
    }

    /// @custom:ensures result == 5
    function ok_unshared() external view returns (uint256) {
        return u;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 2
    function bad_shadowed() external view returns (uint256) {
        return s;
    }
}

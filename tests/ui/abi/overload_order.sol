//@ compile-flags: --emit=abi
//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""
// Overloads are ordered by selector, as in solc, not by source order.

interface I {
    // CHECK: "name":"f","inputs":[{"name":"","type":"bytes4","internalType":"bytes4"}]
    // CHECK-SAME: "name":"f","inputs":[]
    // CHECK-SAME: "name":"f","inputs":[{"name":"","type":"bytes","internalType":"bytes"}]
    function f(bytes calldata) external; // 0xd45754f8
    function f(bytes4) external; // 0x215f04e1
    function f() external; // 0x26121ff0
}

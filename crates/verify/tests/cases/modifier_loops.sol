pragma solidity ^0.8.20;
// A modifier that runs `_` in a loop is unrolled. Each run of `_` is a call of the body of its
// own, as the compiler lowers it: the returns start from their values on entry to the modifier
// and the parameters are as the modifier received them, while storage persists.
contract ModifierLoops {
    uint256 public x;

    modifier times(uint256 n) {
        for (uint256 i = 0; i < n; i++) {
            _;
        }
    }

    modifier twice() {
        _;
        _;
    }

    modifier untilSecond() {
        for (uint256 i = 0; i < 10; i++) {
            _;
            if (i == 1) break;
        }
    }

    modifier once() {
        for (uint256 i = 0; i < 10; i++) {
            _;
            x += 1;
            return;
        }
    }

    modifier doTwice() {
        uint256 i;
        do {
            _;
            i++;
        } while (i < 2);
    }

    /// @custom:ensures result == 1
    function ok_fresh_returns() external pure times(3) returns (uint256 result) {
        result += 1;
    }

    // The legacy code generator's answer: there the return variable keeps its value.
    /// @custom:ensures result == 3
    function bad_shared_returns() external pure times(3) returns (uint256 result) {
        result += 1;
    }

    /// @custom:ensures x == old(x) + 3
    function ok_state() external times(3) {
        require(x < 100);
        x += 1;
    }

    /// @custom:ensures x == old(x) + 1
    function bad_state() external times(3) {
        require(x < 100);
        x += 1;
    }

    /// @custom:ensures result == p + 1
    function ok_fresh_param(uint256 p) external pure twice returns (uint256 result) {
        require(p < 100);
        p += 1;
        result = p;
    }

    /// @custom:ensures result == p + 2
    function bad_shared_param(uint256 p) external pure twice returns (uint256 result) {
        require(p < 100);
        p += 1;
        result = p;
    }

    /// @custom:ensures x == old(x) + 2
    function ok_break() external untilSecond {
        require(x < 100);
        x += 1;
    }

    /// @custom:ensures x == old(x) + 10
    function bad_break() external untilSecond {
        require(x < 100);
        x += 1;
    }

    /// @custom:ensures result == 7 && x == old(x) + 1
    function ok_return_in_loop() external once returns (uint256 result) {
        require(x < 100);
        result = 7;
    }

    /// @custom:ensures result == 42 && x == old(x) + 4
    function ok_stacked() external once once once returns (uint256 result) {
        require(x < 100);
        ++x;
        return 42;
    }

    /// @custom:ensures x == old(x) + 3
    function bad_stacked() external once once once returns (uint256 result) {
        require(x < 100);
        ++x;
        return 42;
    }

    /// @custom:ensures x == old(x) + 2
    function ok_do_while() external doTwice {
        require(x < 100);
        x += 1;
    }

    /// @custom:ensures x == old(x) + 1
    function bad_do_while() external doTwice {
        require(x < 100);
        x += 1;
    }

    // expect: may run more than 64 times is not supported
    function bad_unbounded(uint256 n) external times(n) {
        x = 1;
    }

    // The second run would see what the first wrote through the memory reference.
    // expect: may write its memory parameter `a`
    function bad_memory_param(uint256[] memory a) external pure twice returns (uint256 result) {
        require(a.length > 0 && a[0] < 100);
        a[0] += 1;
        result = a[0];
    }
}

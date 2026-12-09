pragma solidity ^0.8.20;
// Calls through `this`: this contract's own code answers, with msg.sender this contract and
// msg.value what the call sends. A try, a gas option, recursion through `this` and a call from
// the constructor keep the model of any external call.
contract SelfCalls {
    uint256 public x;
    uint256 public seen;

    function inc(uint256 n) external pure returns (uint256) {
        return n + 1;
    }

    function who() external view returns (address) {
        return msg.sender;
    }

    function paid() external payable returns (uint256) {
        return msg.value;
    }

    function set(uint256 v) external {
        x = v;
    }

    function mustBeSmall(uint256 n) external pure returns (uint256) {
        require(n < 10);
        return n;
    }

    /// @custom:succeeds-if n < 2 ** 128
    /// @custom:ensures result == 2 * n + 1
    function ok_pure(uint256 n) external view returns (uint256) {
        return this.inc(2 * n);
    }

    /// @custom:ensures result == address(this)
    function ok_sender() external view returns (address) {
        return this.who();
    }

    // The callee's msg.sender is this contract, not the caller's.
    // expect: postcondition not satisfied
    /// @custom:ensures result == msg.sender
    function bad_sender() external view returns (address) {
        return this.who();
    }

    /// @custom:succeeds-if msg.value >= 7
    /// @custom:ensures result == 7
    function ok_value() external payable returns (uint256) {
        return this.paid{value: 7}();
    }

    /// The value sent comes back to this contract.
    /// @custom:ensures result
    function ok_value_back() external payable returns (bool) {
        uint256 b0 = address(this).balance;
        this.paid{value: 1}();
        return address(this).balance == b0;
    }

    // Value this contract does not hold cannot be sent.
    // expect: may revert
    /// @custom:succeeds-if true
    function bad_value_unfunded() external returns (uint256) {
        return this.paid{value: 1}();
    }

    /// @custom:ensures x == v
    function ok_write(uint256 v) external {
        this.set(v);
    }

    // expect: postcondition not satisfied
    /// @custom:ensures x == old(x)
    function bad_write(uint256 v) external {
        this.set(v);
    }

    // The callee's require reverts the call.
    // expect: may revert
    /// @custom:succeeds-if true
    function bad_callee_reverts(uint256 n) external view returns (uint256) {
        return this.mustBeSmall(n);
    }

    /// @custom:succeeds-if n < 10
    function ok_callee_reverts(uint256 n) external view returns (uint256) {
        return this.mustBeSmall(n);
    }

    // A try's catch runs when the call fails for any reason, gas or call depth too.
    // expect: postcondition not satisfied
    /// @custom:ensures result == 2
    function bad_try() external view returns (uint256 r) {
        try this.inc(1) returns (uint256 a) {
            r = a;
        } catch {
            r = 9;
        }
    }

    // A gas option may starve the callee.
    // expect: may revert
    /// @custom:succeeds-if true
    function bad_gas(uint256 n) external view returns (uint256) {
        return this.mustBeSmall{gas: 100}(n % 10);
    }

    /// @custom:succeeds-if true
    function ok_no_gas(uint256 n) external view returns (uint256) {
        return this.mustBeSmall(n % 10);
    }

    // Recursion through `this` is not run: the call is any external call.
    // expect: postcondition not satisfied
    /// @custom:ensures result == n
    function bad_down(uint256 n) external view returns (uint256) {
        return n == 0 ? 0 : this.bad_down(n - 1);
    }
}

/// @custom:invariant x <= 10
contract SelfCallInv {
    uint256 public x;

    /// @custom:ensures result
    function small() external view returns (bool) {
        return x <= 10;
    }

    // `small`'s contract was proved assuming the invariant on entry, which does not hold at
    // this call: the call is any external call.
    // expect: postcondition not satisfied
    /// @custom:ensures result
    function bad_broken_inv() external returns (bool r) {
        x = 11;
        r = this.small();
        x = 0;
    }

    /// @custom:ensures result
    function ok_inv() external returns (bool r) {
        x = 3;
        r = this.small();
    }
}

contract SelfCallCtor {
    uint256 public y;

    function one() external pure returns (uint256) {
        return 1;
    }

    /// This address holds no code until the constructor returns, so the call reverts; the
    /// verifier keeps the model of any external call, which may revert (`self_calls` in cases.rs
    /// pins the failure).
    /// @custom:succeeds-if true
    constructor() {
        y = this.one();
    }
}

// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A contract creation fails, and `new` reverts, where the constructor reverts, the value exceeds
// the creator's balance, or (CREATE2) the address already holds code: outside a `try` that is a
// possible revert. A high-level call with value fails before the callee runs where the balance
// can't cover the value, whatever the callee's interface promises.

contract Sink {
    constructor() payable {}
}

contract Picky {
    constructor(uint256 x) {
        require(x > 0);
    }
}

interface IPay {
    /// @custom:succeeds-if true
    function take() external payable;
}

contract Creator {
    /// @custom:succeeds-if true
    function bad_create_with_value(uint128 v) external payable {
        new Sink{value: v}();
    }

    /// @custom:succeeds-if true
    function bad_create2(bytes32 salt) external payable {
        new Sink{salt: salt}();
    }

    // the second creation lands on the first one's address: always reverts
    /// @custom:succeeds-if true
    function bad_create2_twice() external payable {
        new Sink{salt: 0}();
        new Sink{salt: 0}();
    }

    /// @custom:succeeds-if msg.value == 0
    function bad_constructor_reverts(uint256 x) external {
        new Picky(x);
    }

    /// @custom:succeeds-if msg.value == 0
    function ok_try_create(uint256 x) external {
        try new Picky(x) {} catch {}
    }

    /// @custom:succeeds-if msg.value == 0
    function ok_try_create_with_value(uint128 v) external {
        try new Sink{value: v}() {} catch {}
    }

    /// @custom:ensures address(s) != address(0)
    function ok_created_nonzero() external returns (Sink s) {
        s = new Sink();
    }

    // a salt expression is evaluated: it may revert
    /// @custom:succeeds-if true
    function bad_salt_reverts(uint256 a, uint256 b) external payable {
        new Sink{salt: bytes32(a / b)}();
    }

    /// @custom:succeeds-if true
    function bad_call_value_unfunded(IPay p, uint128 v) external payable {
        p.take{value: v}();
    }

    /// @custom:succeeds-if address(this).balance >= v
    function ok_call_value_funded(IPay p, uint128 v) external payable {
        p.take{value: v}();
    }

    /// @custom:succeeds-if address(p).code.length > 0
    function ok_call_value_try(IPay p, uint128 v) external payable {
        try p.take{value: v}() {} catch {}
    }

    /// @custom:succeeds-if true
    function bad_call_value_try_no_code(IPay p, uint128 v) external payable {
        try p.take{value: v}() {} catch {}
    }
}

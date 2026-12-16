// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

interface IToken {
    function transfer(address to, uint256 amount) external returns (bool);
}

// @custom:succeeds-to-here: a function's succeeds-if promises that every pre-state satisfying it
// reaches this statement without a revert; what runs from there on (a final token transfer)
// may revert.
contract SucceedsToHere {
    uint256 internal balance;
    address internal token;

    function set(uint256 b, address t) public {
        balance = b;
        token = t;
    }

    modifier nonZero(uint256 a) {
        require(a != 0);
        _;
    }

    modifier capped() {
        _;
        require(balance < 100);
    }

    /// @custom:succeeds-if balance >= a
    function ok_final_call(uint256 a) public {
        balance -= a;
        /// @custom:succeeds-to-here
        (bool ok,) = token.call(abi.encodeCall(IToken.transfer, (msg.sender, a)));
        require(ok);
    }

    /// @custom:succeeds-if balance >= a
    function ok_final_high_level(uint256 a) public {
        balance -= a;
        /// @custom:succeeds-to-here
        bool ok = IToken(token).transfer(msg.sender, a);
        require(ok);
    }

    // Without the statement, the whole function owes it.
    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if balance >= a
    function bad_no_mark(uint256 a) public {
        balance -= a;
        bool ok = IToken(token).transfer(msg.sender, a);
        require(ok);
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if true
    function bad_revert_before(uint256 a) public {
        balance -= a;
        /// @custom:succeeds-to-here
        IToken(token).transfer(msg.sender, a);
    }

    // A return before the statement does not reach it.
    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if balance >= a
    function bad_return_before(uint256 a) public {
        if (a == 7) {
            return;
        }
        balance -= a;
        /// @custom:succeeds-to-here
        IToken(token).transfer(msg.sender, a);
    }

    // A loop before the statement must end; one after it need not.
    /// @custom:succeeds-if n < 10
    function ok_loops(uint256 n) public {
        for (uint256 i = 0; i < n; i++) {
            balance = balance;
        }
        /// @custom:succeeds-to-here
        while (balance != 5) {
            require(balance > 5);
        }
    }

    // expect: inside a loop is not supported
    /// @custom:succeeds-if n < 10
    function bad_in_loop(uint256 n) public {
        for (uint256 i = 0; i < n; i++) {
            /// @custom:succeeds-to-here
            balance = balance;
        }
    }

    // A modifier's code before its placeholder runs before the statement.
    /// @custom:succeeds-if a != 0 && balance >= a
    function ok_modifier(uint256 a) public nonZero(a) {
        balance -= a;
        /// @custom:succeeds-to-here
        IToken(token).transfer(msg.sender, a);
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if balance >= a
    function bad_modifier(uint256 a) public nonZero(a) {
        balance -= a;
        /// @custom:succeeds-to-here
        IToken(token).transfer(msg.sender, a);
    }

    // Code after the placeholder runs after the statement.
    /// @custom:succeeds-if balance >= a
    function ok_modifier_after(uint256 a) public capped {
        balance -= a;
        /// @custom:succeeds-to-here
        balance = balance;
    }

    // A caller cannot take a marked function's succeeds-if for the whole call.
    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if balance >= a
    function bad_caller(uint256 a) public {
        ok_final_call(a);
    }

    // expect: needs a @custom:succeeds-if
    function bad_no_succeeds() public {
        /// @custom:succeeds-to-here
        balance = 1;
    }
}

// A function whose succeeds-if holds only up to its statement: no caller takes it as a promise
// that the call returns, whether it calls through `this` or an instance passed in, pinned at
// deployment or created here.
contract Stopper {
    /// @custom:succeeds-if true
    function ok_stop() external {
        /// @custom:succeeds-to-here
        revert();
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if true
    function bad_self_call() external {
        this.ok_stop();
    }
}

contract StopperCaller {
    Stopper internal immutable pinned = new Stopper();

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if true
    function bad_call_param(Stopper s) external {
        s.ok_stop();
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if true
    function bad_call_pinned() external {
        pinned.ok_stop();
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if true
    function bad_call_created() external {
        Stopper s = new Stopper();
        s.ok_stop();
    }
}

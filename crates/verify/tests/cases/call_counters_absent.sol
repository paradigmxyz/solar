// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// There are no built-in call counters: specs that name one are refused. A call a loop, an
// internal summary or an external call of this contract makes would have to count in them.
interface I {
    function v() external view returns (uint256);
}

library L {
    /// @custom:ensures true
    function viewCall(I t) internal view {
        t.v();
    }
}

library Send {
    /// @custom:ensures true
    function move(address payable to) internal {
        to.transfer(1);
    }
}

contract CallCountersAbsent {
    // expect: unknown identifier `__staticcalls`
    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function bad_summary(I t) external view {
        L.viewCall(t);
    }

    // expect: unknown identifier `__staticcalls`
    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function bad_loop(I t, uint256 n) external view {
        for (uint256 i; i < n; i++) {
            t.v();
        }
    }

    function noop() external pure returns (uint256) {
        return 1;
    }

    // expect: unknown identifier `__staticcalls`
    /// @custom:ensures __staticcalls[address(this)] == old(__staticcalls[address(this)])
    function bad_self() external view {
        this.noop();
    }

    // expect: unknown identifier `__valuecalls`
    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function bad_no_value(address payable to) external {
        Send.move(to);
    }
}

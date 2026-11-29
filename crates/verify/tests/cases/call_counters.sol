// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Built-in per-frame call counters: __calls, __staticcalls, __delegatecalls, __valuecalls and
// __callcodes count, per callee, the calls this frame makes. They are frame ghosts: arbitrary at
// entry, kept across external calls (a reentrant frame has its own).
interface IToken {
    function transfer(address to, uint256 x) external returns (bool);
    function balanceOf(address a) external view returns (uint256);
}

contract CallCounters {
    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 2
    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures forall address a :: a != address(t) ==> __calls[a] == old(__calls[a])
    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    /// @custom:ensures forall address a :: __delegatecalls[a] == old(__delegatecalls[a])
    function ok_two_transfers(IToken t, address to) public {
        t.transfer(to, 1);
        t.balanceOf(to);
        t.transfer(to, 2);
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function bad_count_one(IToken t, address to) public {
        t.transfer(to, 1);
        t.transfer(to, 2);
    }

    /// @custom:ensures __delegatecalls[impl] == old(__delegatecalls[impl]) + 1
    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    function ok_delegate(address impl, bytes calldata data) public {
        (bool ok,) = impl.delegatecall(data);
        require(ok);
    }

    /// @custom:ensures x != 0 ==> __valuecalls[to] == old(__valuecalls[to]) + 1
    /// @custom:ensures x == 0 ==> __valuecalls[to] == old(__valuecalls[to])
    function ok_value(address payable to, uint256 x) public {
        (bool ok,) = to.call{value: x}("");
        require(ok);
    }

    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function bad_value(address payable to, uint256 x) public {
        to.transfer(x);
    }

    /// @custom:ensures __calls[to] == old(__calls[to]) + 1
    function ok_asm_call(address to) public {
        assembly {
            pop(call(gas(), to, 0, 0, 0, 0, 0))
        }
    }
}

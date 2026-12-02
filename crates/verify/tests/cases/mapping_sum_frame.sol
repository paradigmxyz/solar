// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

interface IHook {
    function onMint(address to, uint256 amount) external;
}

library Balances {
    function add(mapping(address => uint256) storage m, address a, uint256 x) internal {
        m[a] += x;
    }
}

// `sum` through what writes a mapping besides a plain assignment: a storage pointer, an
// internal function or library function that takes the mapping, a loop, a summarized internal
// call and an external call that may reenter. Only what the proof knows about a write moves the
// sum: a call that may write the mapping without saying how leaves its sum unknown.
/// @custom:invariant totalSupply == sum(balanceOf)
contract SumFrame {
    mapping(address => uint256) internal balanceOf;
    uint256 internal totalSupply;
    IHook internal hook;

    function addTo(mapping(address => uint256) storage m, address a, uint256 x) internal {
        m[a] += x;
    }

    function ok_pointer(address to, uint256 amount) public {
        mapping(address => uint256) storage p = balanceOf;
        p[to] += amount;
        totalSupply += amount;
    }

    function ok_param(address to, uint256 amount) public {
        addTo(balanceOf, to, amount);
        totalSupply += amount;
    }

    function ok_library(address to, uint256 amount) public {
        Balances.add(balanceOf, to, amount);
        totalSupply += amount;
    }

    function ok_loop(address[] calldata to, uint256 amount) public {
        /// @custom:invariant totalSupply == sum(balanceOf)
        for (uint256 i = 0; i < to.length; i++) {
            balanceOf[to[i]] += amount;
            totalSupply += amount;
        }
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function ok_summarized(address to, uint256 amount) public {
        credit(to, amount);
        totalSupply += amount;
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function credit(address to, uint256 amount) internal {
        balanceOf[to] += amount;
    }

    /// @custom:ensures balanceOf[to] >= amount
    function creditOpaque(address to, uint256 amount) internal {
        balanceOf[to] += amount;
    }

    // The callee's contract says nothing of the sum, so it is unknown after the call.
    // expect: postcondition not satisfied
    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function bad_summarized_opaque(address to, uint256 amount) public {
        totalSupply += amount;
        creditOpaque(to, amount);
    }

    // The hook may call back into ok_mint, so the sum after the call is not the sum before it.
    // expect: postcondition not satisfied
    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function bad_reentered(address to, uint256 amount) public {
        balanceOf[to] += amount;
        totalSupply += amount;
        hook.onMint(to, amount);
    }

    // The invariant still holds across the call: the hook's frames keep it.
    function ok_reentered(address to, uint256 amount) public {
        balanceOf[to] += amount;
        totalSupply += amount;
        hook.onMint(to, amount);
    }

    function ok_mint(address to, uint256 amount) public {
        balanceOf[to] += amount;
        totalSupply += amount;
    }
}

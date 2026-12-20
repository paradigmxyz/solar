// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `sum(m)`: the sum of the values of a mapping to unsigned integers. Each write to the mapping
// moves its sum by the change at the written key, and an entry is at most the sum, so a total kept
// beside the mapping is proved equal to it, through checked and unchecked arithmetic alike.
/// @custom:invariant totalSupply == sum(balanceOf)
contract SumToken {
    mapping(address => uint256) internal balanceOf;
    uint256 internal totalSupply;

    constructor() {
        balanceOf[msg.sender] = 1000;
        totalSupply = 1000;
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function ok_mint(address to, uint256 amount) public {
        totalSupply += amount;
        balanceOf[to] += amount;
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) - amount
    function ok_burn(address from, uint256 amount) public {
        balanceOf[from] -= amount;
        totalSupply -= amount;
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf))
    function ok_transfer(address to, uint256 amount) public {
        balanceOf[msg.sender] -= amount;
        balanceOf[to] += amount;
    }

    // As in OpenZeppelin's ERC20: no balance exceeds the total, so neither unchecked step wraps.
    /// @custom:succeeds-if totalSupply + amount <= type(uint256).max
    function ok_mint_unchecked(address to, uint256 amount) public {
        totalSupply += amount;
        unchecked {
            balanceOf[to] += amount;
        }
    }

    /// @custom:succeeds-if balanceOf[from] >= amount
    function ok_burn_unchecked(address from, uint256 amount) public {
        uint256 b = balanceOf[from];
        require(b >= amount);
        unchecked {
            balanceOf[from] = b - amount;
            totalSupply -= amount;
        }
    }

    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) - old(balanceOf[a])
    function ok_delete(address a) public {
        totalSupply -= balanceOf[a];
        delete balanceOf[a];
    }

    /// @custom:ensures result <= totalSupply
    function ok_balance_bounded(address a) public view returns (uint256 result) {
        result = balanceOf[a];
    }

    /// @custom:ensures forall address a :: balanceOf[a] <= sum(balanceOf)
    function ok_view() public view {}

    // A write the total does not follow breaks the invariant.
    // expect: contract invariant not preserved
    function bad_mint_untracked(address to, uint256 amount) public {
        balanceOf[to] += amount;
    }

    // Overwriting a balance changes the sum by the difference, not by the new value.
    // expect: postcondition not satisfied
    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + amount
    function bad_set(address to, uint256 amount) public {
        totalSupply = totalSupply - balanceOf[to] + amount;
        balanceOf[to] = amount;
    }

    // Two writes to one key count once.
    // expect: postcondition not satisfied
    /// @custom:ensures sum(balanceOf) == old(sum(balanceOf)) + 2 * amount
    function bad_twice(address to, uint256 amount) public {
        totalSupply += amount;
        balanceOf[to] = balanceOf[to] + amount;
        balanceOf[to] = balanceOf[to];
    }
}

// The constructor starts from the empty mapping, whose sum is zero: a balance with no total
// breaks the invariant.
/// @custom:invariant totalSupply == sum(balanceOf)
contract SumCtorUntracked {
    mapping(address => uint256) internal balanceOf;
    uint256 internal totalSupply;

    constructor() {
        balanceOf[msg.sender] = 1000;
    }
}

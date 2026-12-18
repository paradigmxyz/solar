// A call-stable relation names this contract's own state only, also through the helpers it
// calls: a helper that reads the contract's balance, which a callee may change, is refused.
pragma solidity ^0.8.0;

interface I {
    function poke() external;
}

/// @custom:call-stable readBal() == old(readBal())
contract C {
    function readBal() internal view returns (uint256) {
        return address(this).balance;
    }

    /// @custom:ensures address(this).balance == old(address(this).balance)
    function bad_balance(I i) external {
        i.poke();
    }
}

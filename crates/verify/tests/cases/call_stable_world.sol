// A call-stable relation is over the contract's own state: another account's balance, which a
// callee may change, is outside it, read through a literal address too.
pragma solidity ^0.8.0;

interface I {
    function poke() external;
}

/// @custom:call-stable readBal() == old(readBal())
contract C {
    function readBal() internal view returns (uint256) {
        return address(123).balance;
    }

    /// @custom:ensures address(123).balance == old(address(123).balance)
    function bad_literal_balance(I i) external {
        i.poke();
    }
}

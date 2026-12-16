pragma solidity ^0.8.20;
// `selfdestruct` moves the whole balance to the beneficiary and halts the call successfully:
// nothing after it runs (EIP-6780: the code stays). Halting is returning only in the body of the
// function verified; elsewhere it is refused.
contract Mortal {
    uint256 public x;

    /// @custom:ensures x == 1
    function ok_halts() external {
        x = 1;
        selfdestruct(payable(msg.sender));
        x = 2;
    }

    /// @custom:ensures x == 2
    function bad_halts() external {
        x = 1;
        selfdestruct(payable(msg.sender));
        x = 2;
    }

    /// @custom:ensures to == address(this) || address(this).balance == 0
    function ok_empties(address payable to) external {
        selfdestruct(to);
    }

    /// @custom:ensures address(this).balance == old(address(this).balance)
    function bad_empties(address payable to) external {
        selfdestruct(to);
    }

    /// @custom:ensures address(this).balance == old(address(this).balance)
    function ok_to_self() external {
        selfdestruct(payable(address(this)));
    }

    function _kill() internal {
        selfdestruct(payable(msg.sender));
    }

    // A public function may also be called, and summarized, from this contract's own code.
    // expect: is modelled only in the body of the external function verified
    function bad_public() public {
        selfdestruct(payable(msg.sender));
    }

    // Halting here would also skip what the caller runs after the call.
    // expect: is modelled only in the body of the external function verified
    function bad_in_helper() external {
        _kill();
        x = 3;
    }
}

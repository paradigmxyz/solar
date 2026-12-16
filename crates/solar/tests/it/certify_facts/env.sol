/// @title Spec clauses that read the environment
/// @custom:invariant block.number > 0
contract Env {
    /// @custom:oracle tx.origin is any account
    uint public x;

    /// @custom:requires block.timestamp > 0
    constructor() {
        x = 0;
    }

    /// @notice block.number in a notice is not a spec clause
    /// @custom:requires block.chainid == 424242
    /// @custom:ensures x == 1
    function f() external {
        x = 1;
    }

    /// @custom:succeeds-if gasleft > 0 && blockhash != 0
    /// @custom:ensures prevrandao != 0 || coinbase != 0
    function g() external {
        x = 2;
    }

    /// @custom:requires myblock.number == 0 && blockhashes == 0 && chainid2 == 0
    /// @custom:ensures x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && x == 3 && basefee == 0
    function h() external {
        x = 3;
    }
}

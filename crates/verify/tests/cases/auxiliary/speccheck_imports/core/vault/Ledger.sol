pragma solidity ^0.8.20;

import {Errors} from "../../Errors.sol";
import {Round, Side} from "../vault/../../Types.sol";

/// Abstract: its trusted functions are tested in the contract of the checked file that inherits
/// it, or not at all when this file is the one checked.
abstract contract Ledger {
    mapping(address => uint256) public owed;
    uint256 public total;
    Side public last;
    Round public rounding;

    /// @custom:trusted
    /// @custom:ensures owed[who] == old(owed[who]) + amount
    /// @custom:ensures last == Side.Credit
    function ok_credit(address who, uint256 amount) external {
        require(amount != 0, Errors.Zero());
        owed[who] += amount;
        last = Side.Credit;
    }

    /// @custom:trusted
    /// @custom:requires amount != 0
    /// @custom:ensures owed[who] == old(owed[who]) - amount
    function bad_debit(address who, uint256 amount) external {
        require(amount != 0, Errors.Zero());
        // Clears a debt smaller than the amount, where the spec has no such case.
        owed[who] = owed[who] > amount ? owed[who] - amount : 0;
        last = Side.Debit;
    }

    /// @custom:trusted
    /// @custom:ensures result == (side == Side.Credit ? x : 0)
    function ok_credited(Side side, uint256 x) internal pure returns (uint256 result) {
        result = side == Side.Credit ? x : 0;
    }

    /// @custom:trusted
    /// @custom:ensures result == (a < b ? a : b)
    function bad_min(uint256 a, uint256 b) internal pure returns (uint256 result) {
        // The larger one, where they differ.
        result = a > b ? a : b;
    }

    /// Its wrapper would name `Round` in the checked file, which does not import it: not tested.
    /// @custom:trusted
    /// @custom:ensures result == (k == Round.Up)
    function skipped_isUp(Round k) internal pure returns (bool result) {
        result = k == Round.Up;
    }
}

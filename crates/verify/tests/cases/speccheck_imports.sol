// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// --spec-check on a file with imports: relative ones, one found through a remapping or an include
// path (`units/=tests/cases/auxiliary/speccheck_imports/units/`), and a file that imports this
// one back. The trusted code is here and in the imported files, whose own imports are relative to
// where they are. Each target named ok_* must hold and each bad_* must be reported violated.

import {Errors} from "./auxiliary/speccheck_imports/Errors.sol";
import {Side} from "./auxiliary/speccheck_imports/Types.sol";
import {IAuditor} from "./auxiliary/speccheck_imports/core/Audit.sol";
import {Gate, Masks} from "./auxiliary/speccheck_imports/core/Gate.sol";
import {IQuoter} from "./auxiliary/speccheck_imports/core/Quoter.sol";
import {Ledger} from "./auxiliary/speccheck_imports/core/vault/Ledger.sol";
import {Units} from "units/math/Units.sol";

/// The one contract that deploys: `Ledger`'s trusted functions are tested in it, through wrappers
/// and accessors added here that repeat types `Ledger.sol` writes. This file imports `Side` and
/// not `Round`.
contract Bank is Ledger, IQuoter {
    /// @custom:trusted
    /// @custom:ensures total == old(total) + amount
    function ok_deposit(uint256 amount) external {
        require(amount != 0, Errors.Zero());
        total += amount;
    }

    /// @custom:trusted
    /// @custom:ensures total == old(total) + amount
    function bad_depositFee(uint256 amount) external {
        require(amount != 0, Errors.Zero());
        // The fee is kept back, which the spec does not say.
        total += amount - Units.ok_percent(amount, false);
    }

    function ok_quote(uint256 amount) external pure returns (uint256 result) {
        result = amount / 2;
    }

    function bad_quote(uint256 amount) external view returns (uint256 result) {
        // The side is added rather than left out.
        result = last == Side.Credit ? amount + 1 : amount;
    }
}

/// `Side` is imported here, but in this contract it is `Masks.Side`: a wrapper for a function of
/// `Gate` would take another type than the function does.
contract Door is Gate, Masks {
    /// @custom:trusted
    /// @custom:ensures mask == Side.Left
    function ok_left() external {
        mask = Side.Left;
    }
}

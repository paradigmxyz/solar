// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {LIQUIDATION_LOCK_SLOT} from "../src/libraries/ConstantsLib.sol";

/// Non-vacuity of MidnightLock (alt/liq-lock-wrong.spec, not in targets.txt): Midnight plus one
/// entry point that leaves a liquidation lock set (take without its restore). The call-stable
/// relation must fail on leakLock with a counterexample, and hold on leakAndRestore (take's
/// pattern: set, call out, restore when it was clear).
/// @custom:spec-import ./LiqSpec.sol
/// @custom:call-stable liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()) == old(liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()))
contract MidnightLockLeak is Midnight {
    function leakLock(bytes32 id) external {
        UtilsLib.tExchange(LIQUIDATION_LOCK_SLOT, id, msg.sender, true);
    }

    function leakAndRestore(bytes32 id, address target) external {
        bool wasLocked = UtilsLib.tExchange(LIQUIDATION_LOCK_SLOT, id, msg.sender, true);
        (bool ok,) = target.call("");
        require(ok);
        if (!wasLocked) UtilsLib.tExchange(LIQUIDATION_LOCK_SLOT, id, msg.sender, false);
    }
}

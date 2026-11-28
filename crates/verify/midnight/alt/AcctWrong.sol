// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {MidnightAcct} from "./AcctHarness.sol";
import {Market} from "../src/interfaces/IMidnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Non-vacuity checks for harness/AcctHarness.sol: deliberately wrong variants of its ensures.
/// Each must fail with a counterexample. Not a target (copy to harness/ and run by hand).
contract MidnightAcctWrong is MidnightAcct {
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpIdentity MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound
    /// @custom:requires marketState[id].tickSpacing > 0
    /// @custom:ensures position[id][user].credit == old(acctVc(market, id, user)) + 1
    /// @custom:ensures marketState[id].continuousFeeCredit == old(marketState[id].continuousFeeCredit)
    /// @custom:ensures acctVc(market, id, user) - acctVp(market, id, user) == old(acctVc(market, id, user) - acctVp(market, id, user)) + 1
    function wrongUpdatePosition(Market memory market, bytes32 id, address user)
        external
        returns (uint128, uint128, uint128)
    {
        return _updatePosition(market, id, user);
    }

    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpIdentity MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound MulDivLemmas.axiomMathMulDivDownRoundsDown
    /// @custom:ensures c == position[id][user].credit
    /// @custom:ensures position[id][user].lastLossFactor < type(uint128).max ==> (c + f) * (type(uint128).max - position[id][user].lastLossFactor) < position[id][user].credit * (type(uint128).max - marketState[id].lossFactor)
    function wrongView(Market memory market, bytes32 id, address user)
        external
        view
        returns (uint128 c, uint128 p, uint128 f)
    {
        (c, p, f) = updatePositionView(market, id, user);
    }
}

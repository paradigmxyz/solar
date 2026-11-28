// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {Market} from "../src/interfaces/IMidnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Midnight with the accounting area's wrappers. A contract (ensures) on Midnight's internal
/// _updatePosition or on updatePositionView would replace their bodies at every internal call, and
/// asserts inside them would be re-proved at every inlining (four times in take), so their
/// properties are stated once here, on external wrappers that run the real functions from any state
/// satisfying the contract invariants (the states take, withdraw and updatePosition call them from:
/// touchMarket is public, so it re-establishes the invariants). The mulDiv facts used are proved in
/// MulDivLemmas.sol, never assumed.
contract MidnightAcct is Midnight {
    // updatePositionView's arithmetic over storage, as spec functions: post-slash credit,
    // post-slash pending fee, accrued fee, returned credit and returned pending fee.
    function acctPsc(bytes32 id, address u) internal view returns (uint256) {
        return position[id][u].lastLossFactor < type(uint128).max
            ? UtilsLib.mulDivDown(position[id][u].credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - position[id][u].lastLossFactor)
            : 0;
    }

    function acctPspf(bytes32 id, address u) internal view returns (uint256) {
        return position[id][u].credit > 0
            ? position[id][u].pendingFee - UtilsLib.mulDivUp(position[id][u].pendingFee, position[id][u].credit - acctPsc(id, u), position[id][u].credit)
            : 0;
    }

    function acctFee(Market memory m, bytes32 id, address u) internal view returns (uint256) {
        return position[id][u].lastAccrual < m.maturity
            ? UtilsLib.mulDivDown(acctPspf(id, u), (block.timestamp < m.maturity ? block.timestamp : m.maturity) - position[id][u].lastAccrual, m.maturity - position[id][u].lastAccrual)
            : 0;
    }

    function acctVc(Market memory m, bytes32 id, address u) internal view returns (uint256) {
        return acctPsc(id, u) - acctFee(m, id, u);
    }

    function acctVp(Market memory m, bytes32 id, address u) internal view returns (uint256) {
        return acctPspf(id, u) - acctFee(m, id, u);
    }

    /// BalanceEffects.updatePositionEffects, LossFactor.updatePositionSyncsLastLossFactor,
    /// LossFactor.updatePositionPreservesCreditWhenLossIndexCurrent,
    /// LossFactor.updatePositionPreservesContinuousFeeCreditWhenLastAccrualIsUpToDate,
    /// NetCredit.netCreditUnaffected (the update keeps credit - pending fee of the view),
    /// NetCredit.pendingFeeZeroAfterMaturity (inductive step) and
    /// LossFactor.updatePositionDoesNotRevert (under Certora's SumOfCredits precondition).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpIdentity MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound
    /// @custom:succeeds-if block.timestamp < 2**128 && marketState[id].continuousFeeCredit + acctPsc(id, user) <= marketState[id].totalUnits
    /// @custom:ensures __ret0 == position[id][user].credit && __ret1 == position[id][user].pendingFee
    /// @custom:ensures position[id][user].credit == old(acctVc(market, id, user))
    /// @custom:ensures position[id][user].pendingFee == old(acctVp(market, id, user))
    /// @custom:ensures __ret2 == old(acctFee(market, id, user))
    /// @custom:ensures marketState[id].continuousFeeCredit == old(marketState[id].continuousFeeCredit) + __ret2
    /// @custom:ensures position[id][user].credit <= old(position[id][user].credit)
    /// @custom:ensures position[id][user].lastLossFactor == marketState[id].lossFactor
    /// @custom:ensures block.timestamp < 2**128 ==> position[id][user].lastAccrual == block.timestamp
    /// @custom:ensures forall bytes32 i, address u :: position[i][u].debt == old(position[i][u].debt)
    /// @custom:ensures forall bytes32 i, address u :: (i != id || u != user) ==> position[i][u].credit == old(position[i][u].credit)
    /// @custom:ensures block.timestamp < 2**128 ==> acctVc(market, id, user) == position[id][user].credit
    /// @custom:ensures old(position[id][user].lastLossFactor) == marketState[id].lossFactor && marketState[id].lossFactor < type(uint128).max ==> position[id][user].credit + __ret2 == old(position[id][user].credit) && position[id][user].pendingFee + __ret2 == old(position[id][user].pendingFee)
    /// @custom:ensures old(position[id][user].lastAccrual) == block.timestamp ==> marketState[id].continuousFeeCredit == old(marketState[id].continuousFeeCredit)
    /// @custom:ensures block.timestamp < 2**128 ==> acctVc(market, id, user) - acctVp(market, id, user) == old(acctVc(market, id, user) - acctVp(market, id, user))
    /// @custom:ensures old(position[id][user].lastAccrual < market.maturity || position[id][user].pendingFee == 0) ==> (position[id][user].lastAccrual < market.maturity || position[id][user].pendingFee == 0)
    /// (Midnight calls _updatePosition only after touchMarket created the market: "Expects the market to be touched".)
    /// @custom:requires marketState[id].tickSpacing > 0
    function acctUpdatePosition(Market memory market, bytes32 id, address user)
        external
        returns (uint128, uint128, uint128)
    {
        return _updatePosition(market, id, user);
    }

    /// LossFactor.updatePositionIsIdempotent: a second update in the same block changes nothing
    /// and accrues no fee.
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpIdentity MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound
    /// @custom:ensures block.timestamp < 2**128 ==> c == position[id][user].credit && p == position[id][user].pendingFee && f == 0
    /// @custom:requires marketState[id].tickSpacing > 0
    function acctUpdateTwice(Market memory market, bytes32 id, address user)
        external
        returns (uint128 c, uint128 p, uint128 f)
    {
        _updatePosition(market, id, user);
        /// @custom:ghost acctSnapVC = position[id][user].credit
        /// @custom:ghost acctSnapVP = position[id][user].pendingFee
        /// @custom:ghost acctSnapCFC = marketState[id].continuousFeeCredit
        (c, p, f) = _updatePosition(market, id, user);
        /// @custom:assert block.timestamp < 2**128 ==> position[id][user].credit == acctSnapVC && position[id][user].pendingFee == acctSnapVP && marketState[id].continuousFeeCredit == acctSnapCFC && position[id][user].lastLossFactor == marketState[id].lossFactor && position[id][user].lastAccrual == block.timestamp
        return (c, p, f);
    }

    /// UpdatePositionView.updatePositionViewProperties (Certora's preciseCreditCorrect only states
    /// the slashing bound without division; it is cross-multiplied here),
    /// UpdatePositionView.updatePositionViewEqualsCreditWhenSynced and
    /// LossFactor.updatePositionViewDoesNotRevert.
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpIdentity MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound MulDivLemmas.axiomMathMulDivDownRoundsDown
    /// @custom:succeeds-if block.timestamp < 2**128
    /// @custom:ensures c == acctVc(market, id, user) && p == acctVp(market, id, user) && f == acctFee(market, id, user)
    /// @custom:ensures f <= position[id][user].pendingFee
    /// @custom:ensures position[id][user].lastLossFactor < type(uint128).max ==> (c + f) * (type(uint128).max - position[id][user].lastLossFactor) <= position[id][user].credit * (type(uint128).max - marketState[id].lossFactor)
    /// @custom:ensures c <= position[id][user].credit
    /// @custom:ensures p <= position[id][user].pendingFee
    /// @custom:ensures marketState[id].lossFactor == type(uint128).max ==> c == 0 && f == 0
    /// @custom:ensures position[id][user].lastLossFactor == marketState[id].lossFactor && position[id][user].lastAccrual == block.timestamp ==> c == position[id][user].credit
    function acctView(Market memory market, bytes32 id, address user)
        external
        view
        returns (uint128 c, uint128 p, uint128 f)
    {
        (c, p, f) = updatePositionView(market, id, user);
    }
}

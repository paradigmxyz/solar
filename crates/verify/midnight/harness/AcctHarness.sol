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
    /// @custom:ensures position[id][user].lastAccrual == block.timestamp ==> f == 0
    /// @custom:ensures position[id][user].credit == 0 ==> c == 0 && p == 0 && f == 0
    function acctView(Market memory market, bytes32 id, address user)
        external
        view
        returns (uint128 c, uint128 p, uint128 f)
    {
        (c, p, f) = updatePositionView(market, id, user);
    }

    function acctMin(uint256 x, uint256 y) internal pure returns (uint256) {
        return x < y ? x : y;
    }

    function acctZfs(uint256 x, uint256 y) internal pure returns (uint256) {
        return x > y ? x - y : 0;
    }

    /// SplitPreservesAccounting, composition step. take's accounting, asserted per frame in
    /// specs/SplitPreservesAccounting.spec from the up-to-date credits (vb buyer, vs seller), the
    /// debts (d buyer, e seller) and totalUnits: buyer debt d - min(u, d), buyer credit
    /// vb + zfs(u, d), seller credit vs - min(u, vs), seller debt e + u - min(u, vs), totalUnits
    /// + zfs(u, d) - min(u, vs); the buyer is updated iff it had credit or u > d, the seller iff it
    /// had credit. Taking a then b (the second take sees the first's results: in sync with the
    /// view, AcctHarness.acctView) gives what taking a + b gives.
    /// @custom:requires cb > 0 || vb == 0
    /// @custom:requires cs > 0 || vs == 0
    /// @custom:requires a + b <= type(uint256).max
    /// @custom:ensures (d - acctMin(a, d)) - acctMin(b, d - acctMin(a, d)) == d - acctMin(a + b, d)
    /// @custom:ensures vb + acctZfs(a, d) + acctZfs(b, d - acctMin(a, d)) == vb + acctZfs(a + b, d)
    /// @custom:ensures (vs - acctMin(a, vs)) - acctMin(b, vs - acctMin(a, vs)) == vs - acctMin(a + b, vs)
    /// @custom:ensures e + a - acctMin(a, vs) + b - acctMin(b, vs - acctMin(a, vs)) == e + (a + b) - acctMin(a + b, vs)
    /// @custom:ensures ((cb > 0 || a > d) || (vb + acctZfs(a, d) > 0 || b > d - acctMin(a, d))) == (cb > 0 || a + b > d)
    /// @custom:ensures (cs > 0 || vs - acctMin(a, vs) > 0) == (cs > 0)
    function acctSplitAccounting(uint256 a, uint256 b, uint256 d, uint256 e, uint256 cb, uint256 vb, uint256 cs, uint256 vs)
        public
        pure
    {}

    /// SplitDoesNotPunishMakerOrFavorTaker: assets of a take of a + b units against a then b at the
    /// same buyer and seller prices (one block, no fee write in between). A buy offer rounds both
    /// down, a sell offer both up: the maker pays at most and receives at least what the split
    /// gives, within one wei, and so do consumed (assets mode) and the claimable settlement fee.
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivAddDownDown MulDivLemmas.axiomMathMulDivAddDownDownTight MulDivLemmas.axiomMathMulDivAddUpUp MulDivLemmas.axiomMathMulDivAddUpUpTight
    /// @custom:requires a + b <= type(uint256).max
    /// @custom:requires (a + b) * bp + 999999999999999999 <= type(uint256).max && (a + b) * sp + 999999999999999999 <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(a, bp, 1000000000000000000) + UtilsLib.mulDivDown(b, bp, 1000000000000000000) <= UtilsLib.mulDivDown(a + b, bp, 1000000000000000000)
    /// @custom:ensures UtilsLib.mulDivDown(a + b, bp, 1000000000000000000) <= UtilsLib.mulDivDown(a, bp, 1000000000000000000) + UtilsLib.mulDivDown(b, bp, 1000000000000000000) + 1
    /// @custom:ensures UtilsLib.mulDivDown(a, sp, 1000000000000000000) + UtilsLib.mulDivDown(b, sp, 1000000000000000000) <= UtilsLib.mulDivDown(a + b, sp, 1000000000000000000)
    /// @custom:ensures UtilsLib.mulDivDown(a + b, sp, 1000000000000000000) <= UtilsLib.mulDivDown(a, sp, 1000000000000000000) + UtilsLib.mulDivDown(b, sp, 1000000000000000000) + 1
    /// @custom:ensures UtilsLib.mulDivUp(a + b, bp, 1000000000000000000) <= UtilsLib.mulDivUp(a, bp, 1000000000000000000) + UtilsLib.mulDivUp(b, bp, 1000000000000000000)
    /// @custom:ensures UtilsLib.mulDivUp(a, bp, 1000000000000000000) + UtilsLib.mulDivUp(b, bp, 1000000000000000000) <= UtilsLib.mulDivUp(a + b, bp, 1000000000000000000) + 1
    /// @custom:ensures UtilsLib.mulDivUp(a + b, sp, 1000000000000000000) <= UtilsLib.mulDivUp(a, sp, 1000000000000000000) + UtilsLib.mulDivUp(b, sp, 1000000000000000000)
    /// @custom:ensures UtilsLib.mulDivUp(a, sp, 1000000000000000000) + UtilsLib.mulDivUp(b, sp, 1000000000000000000) <= UtilsLib.mulDivUp(a + b, sp, 1000000000000000000) + 1
    function acctSplitAssets(uint256 a, uint256 b, uint256 bp, uint256 sp) public pure {}

    /// SettlementFeeSpread.settlementFeeSpreadBounds: settlementFee does not revert on a created market.
    /// @custom:succeeds-if marketState[id].tickSpacing > 0
    function acctSettlementFee(bytes32 id, uint256 timeToMaturity) external view returns (uint256) {
        return settlementFee(id, timeToMaturity);
    }
}

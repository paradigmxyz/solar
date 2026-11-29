// SPDX-License-Identifier: MIT
pragma solidity 0.8.34;

import "../src/Midnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Wrappers that let specs state properties of Midnight's public view functions and of
/// _updatePosition. A contract (ensures) on Midnight's own functions would replace their bodies
/// at every internal call, so the properties are ensures and asserts of these wrappers instead.
/// AuthHarness inherits Midnight's invariants and ghosts, so it is verified as Midnight plus these
/// functions. It imports MulDivLemmas.sol, which the statement-level broadcasts of AuthFrames.spec
/// name, so Midnight's functions that rest on mulDiv lemmas are verified here.
contract AuthHarness is Midnight {
    /// NotCreatedMarket.updatePositionViewIsZeroIfMarketNotCreated
    /// @custom:ensures marketState[id].tickSpacing == 0 ==> c == 0 && p == 0 && f == 0
    function authViewUncreated(Market memory market, bytes32 id, address user)
        external
        view
        returns (uint128 c, uint128 p, uint128 f)
    {
        (c, p, f) = updatePositionView(market, id, user);
    }

    /// NotCreatedMarket.marketIsHealthyIfNotCreated
    /// @custom:ensures marketState[id].tickSpacing == 0 ==> ok
    function authHealthyUncreated(Market memory market, bytes32 id, address borrower)
        external
        view
        returns (bool ok)
    {
        ok = isHealthy(market, id, borrower);
    }

    /// The settlement fee at breakpoint k, in WAD.
    function authFeeAt(bytes32 id, uint256 k) internal view returns (uint256) {
        return (k == 0 ? marketState[id].settlementFeeCbp0 : k == 1 ? marketState[id].settlementFeeCbp1 : k == 2
                    ? marketState[id].settlementFeeCbp2
                    : k == 3 ? marketState[id].settlementFeeCbp3 : k == 4 ? marketState[id].settlementFeeCbp4 : k == 5
                        ? marketState[id].settlementFeeCbp5
                        : marketState[id].settlementFeeCbp6) * CBP;
    }

    /// Lower enclosing breakpoint of a time to maturity.
    function authLo(uint256 t) internal pure returns (uint256) {
        return t >= 360 days ? 6 : t >= 180 days ? 5 : t >= 90 days ? 4 : t >= 30 days ? 3 : t >= 7 days ? 2 : t >= 1 days ? 1 : 0;
    }

    /// Upper enclosing breakpoint of a time to maturity.
    function authHi(uint256 t) internal pure returns (uint256) {
        return t >= 180 days ? 6 : t >= 90 days ? 5 : t >= 30 days ? 4 : t >= 7 days ? 3 : t >= 1 days ? 2 : 1;
    }

    /// SettlementFeeBoundaries.settlementFeeAtBreakpoint
    /// @custom:ensures t == 0 ==> r == authFeeAt(id, 0)
    /// @custom:ensures t == 1 days ==> r == authFeeAt(id, 1)
    /// @custom:ensures t == 7 days ==> r == authFeeAt(id, 2)
    /// @custom:ensures t == 30 days ==> r == authFeeAt(id, 3)
    /// @custom:ensures t == 90 days ==> r == authFeeAt(id, 4)
    /// @custom:ensures t == 180 days ==> r == authFeeAt(id, 5)
    /// @custom:ensures t == 360 days ==> r == authFeeAt(id, 6)
    /// SettlementFeeBoundaries.settlementFeeIsBoundedByBreakpointFees
    /// @custom:ensures authFeeAt(id, authLo(t)) <= authFeeAt(id, authHi(t)) ==> authFeeAt(id, authLo(t)) <= r && r <= authFeeAt(id, authHi(t))
    /// @custom:ensures authFeeAt(id, authHi(t)) <= authFeeAt(id, authLo(t)) ==> authFeeAt(id, authHi(t)) <= r && r <= authFeeAt(id, authLo(t))
    function authSettlementFee(bytes32 id, uint256 t) external view returns (uint256 r) {
        r = settlementFee(id, t);
    }

    /// OnlyAuthorizedCanChangeUpdatedValues: updatePosition (touchMarket, then _updatePosition)
    /// leaves the credit and pending fee that updatePositionView returns unchanged.
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpResidualBound
    function authUpdateKeepsView(Market memory market, address user) external {
        // _updatePosition stores uint128(block.timestamp) as lastAccrual (Midnight's comment there:
        // "block.timestamp < 2**128"); past 2^128 the stored value wraps and the second view would
        // accrue a fee. Real block timestamps are far below 2^128 (clients keep them in 64 bits).
        /// @custom:assume block.timestamp < 2 ** 128
        bytes32 id = touchMarket(market);
        (uint128 c0, uint128 p0,) = updatePositionView(market, id, user);
        _updatePosition(market, id, user);
        // Stepping stones: the update stored the viewed values and moved lastLossFactor and
        // lastAccrual to now, so the second view slashes by a factor of 1 and accrues no fee.
        /// @custom:assert position[id][user].credit == c0 && position[id][user].pendingFee == p0
        /// @custom:assert position[id][user].lastLossFactor == marketState[id].lossFactor
        /// @custom:assert position[id][user].lastAccrual == block.timestamp
        /// @custom:assert p0 <= c0
        /// @custom:assert marketState[id].lossFactor == type(uint128).max ==> c0 == 0
        /// @custom:use MulDivLemmas.axiomMathMulDivDownIdentity(c0, marketState[id].lossFactor < type(uint128).max ? type(uint128).max - marketState[id].lossFactor : 1)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(p0, c0 > 0 ? c0 : 1)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroB(p0, market.maturity > block.timestamp ? market.maturity - block.timestamp : 1)
        (uint128 c1, uint128 p1,) = updatePositionView(market, id, user);
        /// @custom:assert c1 == c0
        /// @custom:assert p1 == p0
    }
}

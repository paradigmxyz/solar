// SPDX-License-Identifier: MIT
pragma solidity 0.8.34;

import "../src/Midnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Wrappers that let specs state properties of Midnight's public view functions and of
/// _updatePosition. A contract (ensures) on Midnight's own functions would replace their bodies
/// at every internal call, so the properties are ensures and asserts of these wrappers instead.
/// AuthHarness inherits Midnight's invariants and ghosts, so it is verified as Midnight plus these
/// functions. Midnight.spec's invariants on credit, pending fees and loss factors rest on the
/// mulDiv lemmas below (each proved in MulDivLemmas.sol), so they are proved here; src/Midnight.sol
/// alone has the opaque mulDiv contracts only.
/// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroB
/// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB
/// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownIdentity MulDivLemmas.axiomMathMulDivUpResidualBound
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
    function authUpdateKeepsView(Market memory market, address user) external {
        bytes32 id = touchMarket(market);
        (uint128 c0, uint128 p0,) = updatePositionView(market, id, user);
        _updatePosition(market, id, user);
        (uint128 c1, uint128 p1,) = updatePositionView(market, id, user);
        /// @custom:assert c1 == c0 && p1 == p0
    }
}

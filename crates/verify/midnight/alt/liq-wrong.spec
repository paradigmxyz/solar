#include specs/Math.spec
#include specs/Liquidate.spec
#targets harness/Liq.sol
# Non-vacuity: deliberately wrong variants of the liq area's liquidate asserts (each must fail
# with a counterexample). Not part of the shared tree.
@define LP_REACHED (!postMaturityMode || block.timestamp >= market.maturity + TIME_TO_MAX_LIF)

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
# liquidationLifRepaidUnits without the one-unit rounding slack
@custom:assert old(seizedAssets) == 0 ==> seizedAssets * liquidatedCollatPrice >= repaidUnits * ORACLE_PRICE_SCALE
# liquidationProfitBounded with WAD in place of maxLif (no incentive allowed)
@custom:assert old(repaidUnits) == 0 ==> seizedAssets * liquidatedCollatPrice * WAD <= repaidUnits * ORACLE_PRICE_SCALE * WAD

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# the borrower's debt never changes
@custom:assert LIQ_POS.debt == old(LIQ_POS.debt)
# total units never change
@custom:assert LIQ_I == id ==> marketState[LIQ_I].totalUnits == old(marketState[LIQ_I].totalUnits)
# credit changes for nobody but... (wrong: the liquidated position's collateral is unchanged)
@custom:assert LIQ_K < 128 ==> LIQ_POS.collateral[LIQ_K] == old(LIQ_POS.collateral[LIQ_K])

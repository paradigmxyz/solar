#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#include specs/Liquidate.spec
#targets harness/Liq.sol
# Non-vacuity: deliberately wrong variants of the liq area's liquidate asserts; each must fail
# with a counterexample. Not part of the shared tree.

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
# liquidationLifRepaidUnits without the one-unit rounding slack
@custom:assert old(seizedAssets) == 0 ==> seizedAssets * liquidatedCollatPrice >= repaidUnits * ORACLE_PRICE_SCALE
# liquidationProfitBounded with WAD in place of maxLif (no incentive allowed)
@custom:assert old(repaidUnits) == 0 ==> seizedAssets * liquidatedCollatPrice * WAD <= repaidUnits * ORACLE_PRICE_SCALE * WAD

== statement Midnight.liquidate /address payer = callback/
# frame without the liquidated position's exception
@custom:assert LIQ_POS.debt == liqSnapDebt
@custom:assert LIQ_POS.collateral[LIQ_K] == liqSnapColl
# total units never change
@custom:assert LIQ_I == id ==> marketState[LIQ_I].totalUnits == liqSnapTotal

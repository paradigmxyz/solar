# Wrong variants of the Reverts oracle rules (non-vacuity): each function must FAIL.
#include specs/Math.spec
#include alt/Reverts.spec
#targets harness/CallsMidnightReverts.sol

== function Midnight.isHealthy
# oracleRevertCausesIsHealthyRevert without its debt > 0 guard (no debt: no oracle call).
@custom:ensures REV_ALL_NOT(position[id][borrower].collateralBitmap, market, CallsKnobs.revertingOracle())

== statement Midnight.liquidate /uint256 maxRepaid = /
# oracleRevertCausesLiquidateRevert with the zero oracle in place of the reverting one.
@custom:assert REV_ALL_NOT(_position.collateralBitmap, market, CallsKnobs.zeroOracle())

#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#targets harness/LiqSum.sol
# Bitmap sums (liq area): isHealthy's loop tied to LiqSpec.sumDown, a spec-level sum over the set
# bits of the collateral bitmap, under LiqSpec.fixedPrices() (Certora's constant per-oracle price).
# Every assume below is guarded by fixedPrices(), an uninterpreted constant, so each proof also
# covers the model where it is false and the assume says nothing. Kept out of the shared tree so the
# other areas' isHealthy, take and withdrawCollateral runs do not pay for it.

== contract Midnight
@custom:spec-import ../harness/LiqSpec.sol
@custom:ghost uint256 liqPrevBm

== statement Midnight.isHealthy /while \(_collateralBitmap != 0\)/
@custom:invariant LiqSpec.fixedPrices() ==> maxDebt + LiqSpec.sumDown(market.collateralParams, _position.collateral, _collateralBitmap) == LiqSpec.sumDown(market.collateralParams, _position.collateral, _position.collateralBitmap)

== statement Midnight.isHealthy /uint256 i = UtilsLib\.msb\(_collateralBitmap\);/
@custom:reveal LiqSpec.sumDown(market.collateralParams, _position.collateral, _collateralBitmap)

== statement Midnight.isHealthy /CollateralParams memory collateralParam = market\.collateralParams\[i\];/
@custom:reveal LiqSpec.msbOf(_collateralBitmap)
@custom:assert i == LiqSpec.msbOf(_collateralBitmap)

== statement Midnight.isHealthy /maxDebt \+= _position\.collateral\[i\]/
@custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(collateralParam.oracle)

== statement Midnight.isHealthy /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:ghost liqPrevBm = _collateralBitmap

== statement Midnight.isHealthy /^            \}$/
@custom:assert _collateralBitmap == liqPrevBm - (1 << i)

== statement Midnight.isHealthy /return maxDebt >= _debt;/
@custom:reveal LiqSpec.sumDown(market.collateralParams, _position.collateral, 0)

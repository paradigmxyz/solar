#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#targets harness/LiqSpec.sol harness/LiqSum.sol
# Bitmap sums (liq area): isHealthy's loop tied to LiqSpec.sum (maxDebt's terms), a spec-level sum
# over the set bits of the collateral bitmap, under LiqSpec.fixedPrices() (Certora's constant
# per-oracle price). Every assume below is guarded by fixedPrices(), an uninterpreted constant, so
# each proof also covers the model where it is false and the assume says nothing. Kept out of the
# shared tree so the other areas' isHealthy, take and withdrawCollateral runs do not pay for it.
# After the loop: with the prices fixed and debt > 0, maxDebt == LiqSpec.sum(..., bitmap, 128, false).

@define LIQ_N (market.collateralParams.length < 128 ? market.collateralParams.length : 128)

== contract Midnight
@custom:spec-import ../harness/LiqSpec.sol
@custom:ghost uint256 liqPrevBm
@custom:ghost uint256 liqPrevMax

== function Midnight.isHealthy
@custom:ensures LiqSpec.fixedPrices() ==> (result <==> (position[id][borrower].debt == 0 || LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, false) >= position[id][borrower].debt))
@custom:ensures LiqSpec.fixedPrices() ==> (result <==> (position[id][borrower].debt == 0 || LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, LIQ_N, false) >= position[id][borrower].debt))

== statement Midnight.isHealthy /while \(_collateralBitmap != 0\)/
@custom:invariant LiqSpec.fixedPrices() ==> maxDebt + LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, false) == LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, 128, false)
@custom:invariant LiqSpec.fixedPrices() ==> maxDebt + LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, LIQ_N, false) == LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, LIQ_N, false)

== statement Midnight.isHealthy /CollateralParams memory collateralParam = market\.collateralParams\[i\];/
@custom:use LiqSpec.msbIsSet(_collateralBitmap)

== statement Midnight.isHealthy /maxDebt \+= _position\.collateral\[i\]/
@custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(collateralParam.oracle)
@custom:ghost liqPrevMax = maxDebt

== statement Midnight.isHealthy /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:assert LiqSpec.fixedPrices() ==> maxDebt == liqPrevMax + LiqSpec.term(market.collateralParams, _position.collateral, i, false)
@custom:use LiqSpec.bitPoint(market.collateralParams, _position.collateral, _collateralBitmap, i, 128, false)
@custom:use LiqSpec.bitPoint(market.collateralParams, _position.collateral, _collateralBitmap, i, LIQ_N, false)
@custom:ghost liqPrevBm = _collateralBitmap

== statement Midnight.isHealthy /^            \}$/
@custom:assert _collateralBitmap == UtilsLib.clearBit(uint128(liqPrevBm), i)
@custom:assert LiqSpec.sum(market.collateralParams, _position.collateral, liqPrevBm, 128, false) == LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, false) + LiqSpec.term(market.collateralParams, _position.collateral, i, false)
@custom:assert LiqSpec.sum(market.collateralParams, _position.collateral, liqPrevBm, LIQ_N, false) == LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, LIQ_N, false) + LiqSpec.term(market.collateralParams, _position.collateral, i, false)

== statement Midnight.isHealthy /return maxDebt >= _debt;/
@custom:use LiqSpec.zeroSum(market.collateralParams, _position.collateral, 128, false)
@custom:use LiqSpec.zeroSum(market.collateralParams, _position.collateral, LIQ_N, false)

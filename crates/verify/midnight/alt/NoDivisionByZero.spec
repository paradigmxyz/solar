# NoDivisionByZero (certora/specs/NoDivisionByZero.spec, confs/NoDivisionByZero.conf), run by
#   run-alt.sh NoDivisionByZero -- --only CallsMidnightMath.<fn>
# Certora asserts d > 0 in its mulDivDown/mulDivUp summaries. Here the same
# obligation is a requires on UtilsLib's own mulDivDown and mulDivUp (opaque
# with their exact contract from specs/Math.spec), proved at every call site of
# every function, for any number of collaterals. As Certora (noDivisionByZeroLiquidate),
# liquidate assumes the liquidated collateral is activated with a nonzero
# price. Certora's maxLifSummary assumes maxLif >= WAD, liquidationCursor < WAD
# and the creation bound; maxLif >= WAD is proved here from the definition, the
# enabled-value bounds are proved invariants (below), and the created market's
# per-collateral facts are assumed at liquidate's entry: CreatedMarkets.spec
# proves them where touchMarket creates the market, and linking a later call's
# market to its creation (same id) is GAPS.md "created market facts".
#include specs/Math.spec
#targets harness/CallsMidnightMath.sol harness/CallsBitLemmas.sol

# The liquidated collateral's price: Certora's getBit is CallsBitLemmas.bitOf (opaque) and
# UtilsLib.clearBit is opaque with its exact contract, as in alt/Reverts.spec; the price loop
# keeps "price seen or bit still set" by clearBitKeeps (proved in this run), and bitOfZero
# closes it at the loop's exit, so liquidatedCollatPrice > 0 past the loop.
== function UtilsLib.clearBit
@custom:opaque
@custom:ensures result == clearBit(bitmap, bit)
== statement UtilsLib.clearBit /return uint128\(bitmap & ~\(1 << bit\)\);/
@custom:reveal clearBit(bitmap, bit)
== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap.clearBit\(i\);/
@custom:use CallsBitLemmas.clearBitKeeps(_collateralBitmap, i, collateralIndex)
== statement Midnight.liquidate /^\s*require\($/#2
@custom:use CallsBitLemmas.bitOfZero(collateralIndex)
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant liquidatedCollatPrice > 0 || CallsBitLemmas.bitOf(_collateralBitmap, collateralIndex)

== function UtilsLib.mulDivDown
@custom:requires d != 0
== function UtilsLib.mulDivUp
@custom:requires d != 0

== contract Midnight
# Midnight.spec (lltvsAreLessThanOrEqualToWad) and Role.spec (liquidationCursorsBelowOne), re-proved in this tree.
@custom:invariant forall uint256 nodivL :: isLltvEnabled[nodivL] ==> nodivL <= WAD
@custom:invariant forall uint256 nodivC :: isLiquidationCursorEnabled[nodivC] ==> nodivC < WAD

== statement Midnight.liquidate /require\(repaidUnits == 0 \|\| seizedAssets == 0, InconsistentInput\(\)\);/
# Created-market facts (CreatedMarkets.spec, per collateral, at creation).
@custom:assume forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD && (market.collateralParams[k].lltv == WAD || market.collateralParams[k].lltv * maxLif(market.collateralParams[k].lltv, market.collateralParams[k].liquidationCursor) <= 999 * 10 ** 15 * WAD)
# Certora: the liquidated collateral is activated.
@custom:assume collateralIndex < 128 && CallsBitLemmas.bitOf(_position.collateralBitmap, collateralIndex)

== statement Midnight.liquidate /if \(i == collateralIndex\) liquidatedCollatPrice = price;/
# Certora: the liquidated collateral's price is nonzero.
@custom:assume i == collateralIndex ==> price > 0

# Instances of the created-market assumption where liquidate uses them.
== statement Midnight.liquidate /badDebt = badDebt.zeroFloorSub\(/
@custom:assert _collateralParam.liquidationCursor < WAD && _collateralParam.lltv <= WAD
== statement Midnight.liquidate /uint256 _maxLif = maxLif\(lltv, market.collateralParams\[collateralIndex\].liquidationCursor\);/
@custom:assert market.collateralParams[collateralIndex].liquidationCursor < WAD && lltv <= WAD
@custom:assert lltv == WAD || lltv * maxLif(lltv, market.collateralParams[collateralIndex].liquidationCursor) <= 999 * 10 ** 15 * WAD

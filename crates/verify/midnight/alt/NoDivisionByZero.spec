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
#targets harness/CallsMidnightMath.sol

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
@custom:assume collateralIndex < 128 && (_position.collateralBitmap / 2 ** collateralIndex) % 2 == 1

== statement Midnight.liquidate /if \(i == collateralIndex\) liquidatedCollatPrice = price;/
# Certora: the liquidated collateral's price is nonzero.
@custom:assume i == collateralIndex ==> price > 0

# Instances of the created-market assumption where liquidate uses them.
== statement Midnight.liquidate /badDebt = badDebt.zeroFloorSub\(/
@custom:assert _collateralParam.liquidationCursor < WAD && _collateralParam.lltv <= WAD
== statement Midnight.liquidate /uint256 _maxLif = maxLif\(lltv, market.collateralParams\[collateralIndex\].liquidationCursor\);/
@custom:assert market.collateralParams[collateralIndex].liquidationCursor < WAD && lltv <= WAD
@custom:assert lltv == WAD || lltv * maxLif(lltv, market.collateralParams[collateralIndex].liquidationCursor) <= 999 * 10 ** 15 * WAD

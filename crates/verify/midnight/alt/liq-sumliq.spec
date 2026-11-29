#include specs/Math.spec
#include alt/liq-bits.inc
#targets src/Midnight.sol
# Bitmap-sum rules over liquidate (liq area), run with --only Midnight.liquidate:
# Healthiness.stayHealthyLiquidateSameBorrower, RealizableBadDebtLiquidate.liquidateRealizesBadDebt
# and MaxRepaidHealthy.liquidateAtCapRestoresHealth, in frame form (asserted at the collateral
# transfer, liquidate's first non-view external call, where all of its writes are done).
# S(c, b, up) below is LiqSpec.sum(market.collateralParams, c, b, 128, up): the sum of the terms of
# the set bits of b at the fixed prices (up: the bad-debt loop's term contribUp; else maxDebt's
# contribDown). The loop invariants tie liquidate's maxDebt and badDebt to S over the processed
# bits, as alt/liq-sum.spec does for isHealthy and harness/LiqSum.sol for the bad-debt loop; every
# price assume is guarded by LiqSpec.fixedPrices() (Certora's constant per-oracle price), an
# uninterpreted constant, so each proof also covers the model where it says nothing.
# The seized collateral's term changes by LiqSeize.downDrop / upDrop / capDrop (proved in
# alt/liq-seize.spec) and the sum by LiqSeize.seizeSum. (lsId, lsUser) are ghosts nothing writes,
# so a claim about them is the claim for every position; old() is comparable across touchMarket.

@define LS_MAX 115792089237316195423570985008687907853269984665640564039457584007913129639935
@define LS_PS market.collateralParams
@define LS_C _position.collateral
@define LS_B0 _position.collateralBitmap
@define LS_K collateralIndex
@define LS_SUM(c, b, up) LiqSpec.sum(LS_PS, c, b, 128, up)
@define LS_DONE (LS_K < 128 && LiqSpec.bitOf(LS_B0, LS_K) && !LiqSpec.bitOf(_collateralBitmap, LS_K))
@define LS_P position[lsId][lsUser]
@define LS_HERE (LiqSpec.fixedPrices() && lsId == id && lsUser == borrower)
@define LS_OC old(position[lsId][lsUser].collateral)
@define LS_OB old(position[lsId][lsUser].collateralBitmap)
# Inside the seizing branch: the repay-cap case (repaid units given, normal mode, lltv < WAD, at least maxRepaid).
@define LS_CAP (old(seizedAssets) == 0 && !postMaturityMode && lltv < WAD && repaidUnits >= lsMR)

== contract Midnight
@custom:spec-import ../harness/LiqSpec.sol
@custom:spec-import ../harness/LiqSeize.sol
@custom:ghost bytes32 lsId
@custom:ghost address lsUser
@custom:ghost uint256 lsPrevMax
@custom:ghost uint256 lsPrevBad
@custom:ghost uint128 lsPrevBm
@custom:ghost uint256 lsD1
@custom:ghost uint256 lsC0
@custom:ghost uint256 lsMR

# UtilsLib.min and zeroFloorSub in arithmetic form (as specs/LiquidationProfitability.spec).
== function UtilsLib.min
@custom:ensures z == (x < y ? x : y)
== function UtilsLib.zeroFloorSub
@custom:ensures z == (x > y ? x - y : 0)

== statement Midnight.liquidate /require\(repaidUnits == 0 \|\| seizedAssets == 0, InconsistentInput\(\)\);/
# Created-market facts (CreatedMarkets.spec, per collateral, at creation; GAPS "created market facts"),
# as alt/NoDivisionByZero.spec. Certora's RealizableBadDebt requires the same.
@custom:assume forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD && (market.collateralParams[k].lltv == WAD || market.collateralParams[k].lltv * maxLif(market.collateralParams[k].lltv, market.collateralParams[k].liquidationCursor) <= 999 * 10 ** 15 * WAD)

== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant badDebt <= originalDebt
@custom:invariant LiqSpec.fixedPrices() ==> maxDebt + LS_SUM(LS_C, _collateralBitmap, false) == LS_SUM(LS_C, LS_B0, false)
@custom:invariant LiqSpec.fixedPrices() ==> badDebt == (originalDebt > LS_SUM(LS_C, LS_B0, true) - LS_SUM(LS_C, _collateralBitmap, true) ? originalDebt - (LS_SUM(LS_C, LS_B0, true) - LS_SUM(LS_C, _collateralBitmap, true)) : 0)
@custom:invariant LS_K < 128 ==> (LiqSpec.bitOf(_collateralBitmap, LS_K) ==> LiqSpec.bitOf(LS_B0, LS_K))
@custom:invariant !LS_DONE ==> liquidatedCollatPrice == 0
@custom:invariant LiqSpec.fixedPrices() && LS_DONE ==> liquidatedCollatPrice == LiqSpec.priceOf(market.collateralParams[LS_K].oracle)
@custom:invariant liquidatedCollatPrice != 0 ==> LS_K < 128 && LS_C[LS_K] * liquidatedCollatPrice + (ORACLE_PRICE_SCALE - 1) <= LS_MAX

== statement Midnight.liquidate /CollateralParams memory _collateralParam = market\.collateralParams\[i\];/
@custom:use LiqSpec.msbIsSet(_collateralBitmap)

== statement Midnight.liquidate /if \(i == collateralIndex\) liquidatedCollatPrice = price;/
@custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(_collateralParam.oracle)

== statement Midnight.liquidate /maxDebt \+= _collateral\.mulDivDown/
@custom:ghost lsPrevMax = maxDebt
@custom:ghost lsPrevBad = badDebt

== statement Midnight.liquidate /badDebt = badDebt\.zeroFloorSub\(/
@custom:assert LiqSpec.fixedPrices() ==> maxDebt == lsPrevMax + LiqSpec.term(LS_PS, LS_C, i, false)

== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:assert LiqSpec.fixedPrices() ==> badDebt == (lsPrevBad > LiqSpec.term(LS_PS, LS_C, i, true) ? lsPrevBad - LiqSpec.term(LS_PS, LS_C, i, true) : 0)
@custom:use LiqSpec.bitPoint(LS_PS, LS_C, _collateralBitmap, i, 128, false)
@custom:use LiqSpec.bitPoint(LS_PS, LS_C, _collateralBitmap, i, 128, true)
@custom:use LiqSpec.clearBitKeeps(_collateralBitmap, UtilsLib.clearBit(_collateralBitmap, i), i, LS_K)
@custom:ghost lsPrevBm = _collateralBitmap

== statement Midnight.liquidate /^        \}$/#1
@custom:assert _collateralBitmap == UtilsLib.clearBit(lsPrevBm, i)
@custom:assert LS_SUM(LS_C, lsPrevBm, false) == LS_SUM(LS_C, _collateralBitmap, false) + LiqSpec.term(LS_PS, LS_C, i, false)
@custom:assert LS_SUM(LS_C, lsPrevBm, true) == LS_SUM(LS_C, _collateralBitmap, true) + LiqSpec.term(LS_PS, LS_C, i, true)

== statement Midnight.liquidate /^\s*require\($/#2
@custom:use LiqSpec.zeroSum(LS_PS, LS_C, 128, false)
@custom:use LiqSpec.zeroSum(LS_PS, LS_C, 128, true)
@custom:use LiqSpec.bitOfZero(LS_K)

== statement Midnight.liquidate /if \(repaidUnits > 0 \|\| seizedAssets > 0\) \{/
@custom:ghost lsD1 = _position.debt
@custom:assert LiqSpec.fixedPrices() ==> lsD1 <= LS_SUM(LS_C, LS_B0, true)

== statement Midnight.liquidate /uint256 lif = postMaturityMode/
@custom:use LiqSeize.maxLifBounds(lltv, market.collateralParams[collateralIndex].liquidationCursor)

== statement Midnight.liquidate /^\s*require\($/#3
@custom:ghost lsMR = maxRepaid

== statement Midnight.liquidate /uint128 newCollateral = /
@custom:ghost lsC0 = collateralIndex < 128 ? _position.collateral[collateralIndex] : 0

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
@custom:assert lif <= _maxLif && lif >= WAD

== statement Midnight.liquidate /_position\.debt -= UtilsLib\.toUint128\(repaidUnits\);/
@custom:assert collateralIndex < 128 && lsC0 < 2 ** 128 && seizedAssets <= lsC0 && repaidUnits < 2 ** 128
@custom:assert liquidatedCollatPrice != 0 ==> lsC0 * liquidatedCollatPrice + (ORACLE_PRICE_SCALE - 1) <= LS_MAX
@custom:use LiqSeize.downDrop(lsC0, seizedAssets, liquidatedCollatPrice, lltv, market.collateralParams[collateralIndex].liquidationCursor, lif, repaidUnits, old(seizedAssets) > 0)
@custom:use LiqSeize.upDrop(lsC0, seizedAssets, liquidatedCollatPrice, lltv, market.collateralParams[collateralIndex].liquidationCursor, lif, repaidUnits, old(seizedAssets) > 0)
@custom:use LiqSeize.capDrop(lsC0, seizedAssets, liquidatedCollatPrice, lltv, market.collateralParams[collateralIndex].liquidationCursor, lif, repaidUnits, LS_CAP ? lsD1 - maxDebt : 0, LS_CAP)
@custom:use LiqSeize.seizeSum(LS_PS, LS_OC, LS_P.collateral, LS_OB, LS_P.collateralBitmap, collateralIndex, false)
@custom:use LiqSeize.seizeSum(LS_PS, LS_OC, LS_P.collateral, LS_OB, LS_P.collateralBitmap, collateralIndex, true)
@custom:assert LS_HERE ==> LS_OC[collateralIndex] == lsC0 && LS_P.collateral[collateralIndex] == lsC0 - seizedAssets
@custom:assert LS_HERE && LiqSpec.bitOf(LS_OB, collateralIndex) ==> liquidatedCollatPrice == LiqSpec.priceOf(market.collateralParams[collateralIndex].oracle)
@custom:assert LS_HERE ==> LiqSpec.t(LS_PS, LS_OC, LS_OB, collateralIndex, false) <= LiqSpec.t(LS_PS, LS_P.collateral, LS_OB, collateralIndex, false) + repaidUnits
@custom:assert LS_HERE ==> LiqSpec.t(LS_PS, LS_OC, LS_OB, collateralIndex, true) <= LiqSpec.t(LS_PS, LS_P.collateral, LS_OB, collateralIndex, true) + repaidUnits
@custom:assert LS_HERE && LS_CAP ==> LiqSpec.t(LS_PS, LS_OC, LS_OB, collateralIndex, false) + (lsD1 - maxDebt) <= LiqSpec.t(LS_PS, LS_P.collateral, LS_OB, collateralIndex, false) + repaidUnits

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# Healthiness.stayHealthyLiquidateSameBorrower: a borrower healthy before stays healthy (liquidate
# reverts on a locked one: notLiquidatableWhenLocked).
@custom:assert LS_HERE && old(LS_P.debt) <= old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, false)) ==> LS_P.debt <= LS_SUM(LS_P.collateral, LS_P.collateralBitmap, false)
# RealizableBadDebtLiquidate.liquidateRealizesBadDebt: no realizable bad debt is left (the debt is
# at most the bad-debt loop's sum, so the realizable bad debt debt - S(up) floored at 0 is 0).
@custom:assert LS_HERE ==> LS_P.debt <= LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)
# MaxRepaidHealthy.liquidateAtCapRestoresHealth: in normal mode with lltv < WAD, repaying at least
# the cap liquidate computes (maxRepaid, with the repaid units given) leaves the borrower healthy.
@custom:assert LS_HERE && old(seizedAssets) == 0 && old(repaidUnits) > 0 && !postMaturityMode && market.collateralParams[collateralIndex].lltv < WAD && repaidUnits >= lsMR ==> LS_P.debt <= LS_SUM(LS_P.collateral, LS_P.collateralBitmap, false)

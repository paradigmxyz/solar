#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sumliq.spec
#targets src/Midnight.sol
# PostDropRealizableBadDebt.postDropRbdLiquidateNonIncrease over liquidate (run with
# --only Midnight.liquidate), on top of alt/liq-sumliq.spec's loop invariants and seizing steps.
# Scenario: the liquidated collateral's oracle o drops to pdQ <= its fixed price (a ghost nothing
# writes, so every such price), every other oracle keeps its fixed price; LiqSeize.sumQ is the
# bad-debt loop's sum at the dropped prices (Certora's summaryPrice[o] = pDrop). The claim, in frame
# form at the collateral transfer: the realizable bad debt before at the fixed prices (liquidate
# realizes exactly it) plus the one left after liquidate at the dropped prices is at most the one
# before at the dropped prices. The loop keeps sumQ <= sum over the processed bits
# (LiqSeize.termPriceMono per step, at the price the loop read, whose numerators fit).
@define PD_O market.collateralParams[collateralIndex].oracle
@define PD_OK (LiqSpec.fixedPrices() && pdQ <= LiqSpec.priceOf(PD_O))
@define PD_SQ(c, b) LiqSeize.sumQ(LS_PS, c, b, 128, PD_O, pdQ)
@define PD_QI (LiqSeize.priceQ(LS_PS, i, PD_O, pdQ))

== contract Midnight
@custom:ghost uint256 pdQ

== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant PD_OK ==> PD_SQ(LS_C, LS_B0) - PD_SQ(LS_C, _collateralBitmap) <= LS_SUM(LS_C, LS_B0, true) - LS_SUM(LS_C, _collateralBitmap, true)

== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:use LiqSeize.bitPointQ(LS_PS, LS_C, _collateralBitmap, i, 128, PD_O, pdQ)
@custom:assert _collateralParam.lltv <= WAD && _collateralParam.liquidationCursor < WAD
@custom:use LiqSeize.termPriceMono(_collateral, PD_OK ? PD_QI : price, price, _collateralParam.lltv, _collateralParam.liquidationCursor)
@custom:assert PD_OK ==> LiqSeize.termQ(LS_PS, LS_C, i, PD_O, pdQ) <= LiqSpec.term(LS_PS, LS_C, i, true)

== statement Midnight.liquidate /^        \}$/#1
@custom:assert PD_SQ(LS_C, lsPrevBm) == PD_SQ(LS_C, _collateralBitmap) + LiqSeize.termQ(LS_PS, LS_C, i, PD_O, pdQ)

== statement Midnight.liquidate /^\s*require\($/#2
@custom:use LiqSeize.zeroSumQ(LS_PS, LS_C, 128, PD_O, pdQ)

== statement Midnight.liquidate /_position\.debt -= UtilsLib\.toUint128\(repaidUnits\);/
@custom:use LiqSeize.upDropQ(lsC0, seizedAssets, liquidatedCollatPrice, pdQ <= liquidatedCollatPrice ? pdQ : liquidatedCollatPrice, lltv, market.collateralParams[collateralIndex].liquidationCursor, lif, repaidUnits, old(seizedAssets) > 0)
@custom:use LiqSeize.seizeSumQ(LS_PS, LS_OC, LS_P.collateral, LS_OB, LS_P.collateralBitmap, collateralIndex, PD_O, pdQ)
@custom:assert LS_HERE && PD_OK ==> LiqSeize.tQ(LS_PS, LS_OC, LS_OB, collateralIndex, PD_O, pdQ) <= LiqSeize.tQ(LS_PS, LS_P.collateral, LS_OB, collateralIndex, PD_O, pdQ) + repaidUnits

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
@custom:assert LS_HERE && PD_OK ==> old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) <= old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true))
@custom:assert LS_HERE && PD_OK ==> LS_P.debt + old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) <= originalDebt - badDebt + PD_SQ(LS_P.collateral, LS_P.collateralBitmap)
@custom:assert LS_HERE && PD_OK ==> (old(LS_P.debt) > old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)) ? old(LS_P.debt) - old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)) : 0) + (LS_P.debt > PD_SQ(LS_P.collateral, LS_P.collateralBitmap) ? LS_P.debt - PD_SQ(LS_P.collateral, LS_P.collateralBitmap) : 0) <= (old(LS_P.debt) > old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) ? old(LS_P.debt) - old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) : 0)

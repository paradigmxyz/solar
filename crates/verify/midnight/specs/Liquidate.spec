# ---------------------------------------------------------------- Liquidate (area: liq)
# certora/specs/Liquidate.spec, liquidateOnlyAffectsBalancesWhenLiquidatable, and
# Healthiness.spec's notLiquidatableWhenLocked. Checked at liquidate's first non-view external
# call (the collateral transfer): every storage write of liquidate happens before it, so this is
# liquidate's own effect on the state, whatever reentrant calls do later. Certora's rule models
# callbacks as non-reentrant instead. old(e) is the state when liquidate was entered.
# LIQ_I, LIQ_U and LIQ_K are ghosts liquidate never writes, so they hold arbitrary values that are
# the same in old() and now: an assert over them is the assert for every position (id, user,
# index), without a quantifier (a forall over old() storage times out at 70 s).

== contract Midnight
@custom:ghost bytes32 liqFrameId
@custom:ghost address liqFrameUser
@custom:ghost uint256 liqFrameIdx

@define LIQ_I liqFrameId
@define LIQ_U liqFrameUser
@define LIQ_K liqFrameIdx
@define LIQ_POS position[LIQ_I][LIQ_U]

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# Liquidatable on entry: debt, no lock (notLiquidatableWhenLocked), and matured or unhealthy.
@custom:assert LIQ_I == id ==> old(position[LIQ_I][borrower].debt) > 0
@custom:assert LIQ_I == id ==> !old(liquidationLocked(LIQ_I, borrower))
@custom:assert block.timestamp > market.maturity || originalDebt > maxDebt
# Credit never changes; debt, collateral and the collateral bitmap change only for the liquidated
# position, debt and collateral only down; liquidate writes no liquidation lock. With the oracle
# prices fixed, a position's health and realizable bad debt are functions of its debt, bitmap and
# collateral, which gives RealizableBadDebtLiquidate's liquidateDoesNotIncreaseOtherRealizableBadDebt
# and Healthiness's stayHealthyLiquidateOtherBorrower in frame form.
@custom:assert LIQ_POS.credit == old(LIQ_POS.credit)
@custom:assert (LIQ_I != id || LIQ_U != borrower) ==> LIQ_POS.debt == old(LIQ_POS.debt)
@custom:assert LIQ_POS.debt <= old(LIQ_POS.debt)
@custom:assert LIQ_K < 128 && (LIQ_I != id || LIQ_U != borrower || LIQ_K != collateralIndex) ==> LIQ_POS.collateral[LIQ_K] == old(LIQ_POS.collateral[LIQ_K])
@custom:assert LIQ_K < 128 ==> LIQ_POS.collateral[LIQ_K] <= old(LIQ_POS.collateral[LIQ_K])
@custom:assert (LIQ_I != id || LIQ_U != borrower) ==> LIQ_POS.collateralBitmap == old(LIQ_POS.collateralBitmap)
@custom:assert liquidationLocked(LIQ_I, LIQ_U) == old(liquidationLocked(LIQ_I, LIQ_U))
# RealizableBadDebt's liquidateRealizesTotalUnits: total units drop by exactly the bad debt liquidate
# realizes (its badDebt; Certora's realizableBadDebt wrapper is a verbatim copy of this loop), which
# is at most the borrower's debt.
@custom:assert LIQ_I == id ==> marketState[LIQ_I].totalUnits == old(marketState[LIQ_I].totalUnits) - badDebt
@custom:assert badDebt <= originalDebt

# Hand-written loop invariant of liquidate's bad-debt loop (so --no-infer runs keep it).
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant badDebt <= originalDebt

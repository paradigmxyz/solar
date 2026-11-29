# ---------------------------------------------------------------- Liquidate (area: liq)
# certora/specs/Liquidate.spec, liquidateOnlyAffectsBalancesWhenLiquidatable, and
# Healthiness.spec's notLiquidatableWhenLocked. Checked at liquidate's first non-view external
# call (the collateral transfer): every storage write of liquidate happens before it, so this is
# liquidate's own effect on the state, whatever reentrant calls do later. Certora's rule models
# callbacks as non-reentrant instead.
# The reference state is the one right after touchMarket (ghost snapshots liqSnap*): creating a
# market runs a create2 whose initcode is not constant, which the verifier treats as an outside
# call that may change all state, so the entry state (old) is not comparable. touchMarket itself
# writes only marketState[id] and the market's code.
# LIQ_I, LIQ_U and LIQ_K are ghosts nothing writes, so they hold arbitrary values: an assert over
# them is the assert for every position (id, user, index), without a quantifier (a forall over
# storage times out at 70 s).

== contract Midnight
@custom:ghost bytes32 liqFrameId
@custom:ghost address liqFrameUser
@custom:ghost uint256 liqFrameIdx
@custom:ghost uint128 liqSnapCredit
@custom:ghost uint128 liqSnapDebt
@custom:ghost uint128 liqSnapBitmap
@custom:ghost uint128 liqSnapColl
@custom:ghost bool liqSnapLocked
@custom:ghost uint128 liqSnapTotal

@define LIQ_I liqFrameId
@define LIQ_U liqFrameUser
@define LIQ_K (liqFrameIdx % 128)
@define LIQ_POS position[LIQ_I][LIQ_U]

== statement Midnight.liquidate /MarketState storage _marketState = marketState\[id\];/
@custom:ghost liqSnapCredit = LIQ_POS.credit
@custom:ghost liqSnapDebt = LIQ_POS.debt
@custom:ghost liqSnapBitmap = LIQ_POS.collateralBitmap
@custom:ghost liqSnapColl = LIQ_POS.collateral[LIQ_K]
@custom:ghost liqSnapLocked = liquidationLocked(LIQ_I, LIQ_U)
@custom:ghost liqSnapTotal = marketState[LIQ_I].totalUnits

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# Liquidatable: debt, no lock (notLiquidatableWhenLocked), and matured or unhealthy.
@custom:assert LIQ_I == id && LIQ_U == borrower ==> liqSnapDebt > 0
@custom:assert LIQ_I == id && LIQ_U == borrower ==> !liqSnapLocked
@custom:assert block.timestamp > market.maturity || originalDebt > maxDebt
# Credit never changes; debt, collateral and the collateral bitmap change only for the liquidated
# position, debt and collateral only down; liquidate writes no liquidation lock. With the oracle
# prices fixed, a position's health and realizable bad debt are functions of its debt, bitmap and
# collateral, which gives RealizableBadDebtLiquidate's liquidateDoesNotIncreaseOtherRealizableBadDebt
# and Healthiness's stayHealthyLiquidateOtherBorrower in frame form.
@custom:assert LIQ_POS.credit == liqSnapCredit
@custom:assert (LIQ_I != id || LIQ_U != borrower) ==> LIQ_POS.debt == liqSnapDebt
@custom:assert LIQ_POS.debt <= liqSnapDebt
@custom:assert (LIQ_I != id || LIQ_U != borrower || LIQ_K != collateralIndex) ==> LIQ_POS.collateral[LIQ_K] == liqSnapColl
@custom:assert LIQ_POS.collateral[LIQ_K] <= liqSnapColl
@custom:assert (LIQ_I != id || LIQ_U != borrower) ==> LIQ_POS.collateralBitmap == liqSnapBitmap
@custom:assert liquidationLocked(LIQ_I, LIQ_U) == liqSnapLocked
# RealizableBadDebt's liquidateRealizesTotalUnits: total units drop by exactly the bad debt liquidate
# realizes (its badDebt; Certora's realizableBadDebt wrapper is a verbatim copy of this loop), which
# is at most the borrower's debt.
@custom:assert LIQ_I == id ==> marketState[LIQ_I].totalUnits == liqSnapTotal - badDebt
@custom:assert badDebt <= originalDebt

# Hand-written loop invariant of liquidate's bad-debt loop (so --no-infer runs keep it).
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant badDebt <= originalDebt

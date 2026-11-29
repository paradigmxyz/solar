# ---------------------------------------------------------------- Liquidate (area: liq)
# certora/specs/Liquidate.spec, liquidateOnlyAffectsBalancesWhenLiquidatable, and
# Healthiness.spec's notLiquidatableWhenLocked. Checked at liquidate's first non-view external
# call (the collateral transfer): every storage write of liquidate happens before it, so this is
# liquidate's own effect on the state, whatever reentrant calls do later. Certora's rule models
# callbacks as non-reentrant instead. old(e) is the state when liquidate was entered.

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# Liquidatable on entry: debt, no lock (notLiquidatableWhenLocked), and matured or unhealthy.
@custom:assert forall bytes32 i :: i == id ==> old(position[i][borrower].debt) > 0
@custom:assert forall bytes32 i :: i == id ==> !old(liquidationLocked(i, borrower))
@custom:assert block.timestamp > market.maturity || originalDebt > maxDebt
# Credit never changes; debt, collateral and the collateral bitmap change only for the liquidated
# position, debt and collateral only down; liquidate writes no liquidation lock. With the oracle
# prices fixed, a position's health and realizable bad debt are functions of its debt, bitmap and
# collateral, which gives RealizableBadDebtLiquidate's liquidateDoesNotIncreaseOtherRealizableBadDebt
# and Healthiness's stayHealthyLiquidateOtherBorrower in frame form.
@custom:assert forall bytes32 i, address u :: position[i][u].credit == old(position[i][u].credit)
@custom:assert forall bytes32 i, address u :: (i != id || u != borrower) ==> position[i][u].debt == old(position[i][u].debt)
@custom:assert forall bytes32 i, address u :: position[i][u].debt <= old(position[i][u].debt)
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != borrower || k != collateralIndex) ==> position[i][u].collateral[k] == old(position[i][u].collateral[k])
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 ==> position[i][u].collateral[k] <= old(position[i][u].collateral[k])
@custom:assert forall bytes32 i, address u :: (i != id || u != borrower) ==> position[i][u].collateralBitmap == old(position[i][u].collateralBitmap)
@custom:assert forall bytes32 i, address u :: liquidationLocked(i, u) == old(liquidationLocked(i, u))
# RealizableBadDebt's liquidateRealizesTotalUnits: total units drop by exactly the bad debt liquidate
# realizes (its badDebt; Certora's realizableBadDebt wrapper is a verbatim copy of this loop), which
# is at most the borrower's debt.
@custom:assert forall bytes32 i :: i == id ==> marketState[i].totalUnits == old(marketState[i].totalUnits) - badDebt
@custom:assert badDebt <= originalDebt

# Hand-written loop invariant of liquidate's bad-debt loop (so --no-infer runs keep it).
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant badDebt <= originalDebt

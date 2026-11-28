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
# Credit never changes; debt and collateral change only for the liquidated position, and only down.
@custom:assert forall bytes32 i, address u :: position[i][u].credit == old(position[i][u].credit)
@custom:assert forall bytes32 i, address u :: (i != id || u != borrower) ==> position[i][u].debt == old(position[i][u].debt)
@custom:assert forall bytes32 i, address u :: position[i][u].debt <= old(position[i][u].debt)
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != borrower || k != collateralIndex) ==> position[i][u].collateral[k] == old(position[i][u].collateral[k])
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 ==> position[i][u].collateral[k] <= old(position[i][u].collateral[k])

# ======================================================================== acct: BalanceEffects
# certora/specs/BalanceEffects.spec. Effects are stated per frame: at the end of the function's own
# writes, before its first state-changing external call, against the mirrors and snapshots of
# Acct.spec (the values when the function starts its own accounting, after touchMarket).
# creditAndDebtUnchangedByOtherFunctions and collateralUnchangedByOtherFunctions are the mirror
# invariants aCredit/aDebt/aColl.

# updatePositionEffects: harness/AcctHarness.sol (acctUpdatePosition).

# withdrawEffects.
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert position[id][onBehalf].credit == acctSnapVC - units
@custom:assert forall bytes32 i, address u :: position[i][u].debt == aDebt[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].credit == aCredit[i][u]
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapVF

# takeEffects, takeBuyerEffects, takeSellerEffects.
== statement Midnight.take /address buyerCallback = /
@custom:assert position[id][buyer].credit - position[id][buyer].debt == acctSnapBVC - aDebt[id][buyer] + units
@custom:assert position[id][seller].credit - position[id][seller].debt == acctSnapSVC - aDebt[id][seller] - units
@custom:assert forall bytes32 i, address u :: (i != id || (u != buyer && u != seller)) ==> position[i][u].debt == aDebt[i][u] && position[i][u].credit == aCredit[i][u]
@custom:assert position[id][buyer].credit > acctSnapBVC ==> position[id][buyer].debt == 0
@custom:assert position[id][buyer].credit >= acctSnapBVC && position[id][buyer].credit <= acctSnapBVC + units
@custom:assert position[id][buyer].debt <= aDebt[id][buyer] && position[id][buyer].debt + units >= aDebt[id][buyer]
@custom:assert position[id][seller].debt > aDebt[id][seller] ==> position[id][seller].credit == 0
@custom:assert position[id][seller].debt >= aDebt[id][seller] && position[id][seller].debt <= aDebt[id][seller] + units
@custom:assert position[id][seller].credit <= acctSnapSVC && position[id][seller].credit + units >= acctSnapSVC

# repayEffects (debt -units is in Acct.spec).
== statement Midnight.repay /address payer = callback/
@custom:assert forall bytes32 i, address u :: position[i][u].credit == aCredit[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].debt == aDebt[i][u]

# liquidateEffects and liquidateCollateralEffects (collateral -seizedAssets is in Acct.spec).
== statement Midnight.liquidate /address payer = callback/
@custom:assert position[id][borrower].debt + repaidUnits <= aDebt[id][borrower]
@custom:assert forall bytes32 i, address u :: position[i][u].credit == aCredit[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != borrower) ==> position[i][u].debt == aDebt[i][u]
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != borrower || k != collateralIndex) ==> position[i][u].collateral[k] == aColl[i][u][k]

# supplyCollateralEffects.
== statement Midnight.supplyCollateral /emit EventsLib.SupplyCollateral/
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != onBehalf || k != collateralIndex) ==> position[i][u].collateral[k] == aColl[i][u][k]

# withdrawCollateralCollateralEffects.
== statement Midnight.withdrawCollateral /if \(newCollateral == 0 && assets > 0\)/
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != onBehalf || k != collateralIndex) ==> position[i][u].collateral[k] == aColl[i][u][k]

# Exact collateral effects (supplyCollateralEffects, withdrawCollateralCollateralEffects,
# liquidateCollateralEffects).
== statement Midnight.supplyCollateral /emit EventsLib.SupplyCollateral/
@custom:assert position[id][onBehalf].collateral[collateralIndex] == aColl[id][onBehalf][collateralIndex] + assets

== statement Midnight.withdrawCollateral /if \(newCollateral == 0 && assets > 0\)/
@custom:assert position[id][onBehalf].collateral[collateralIndex] == aColl[id][onBehalf][collateralIndex] - assets

== statement Midnight.liquidate /address payer = callback/
@custom:assert collateralIndex < 128 ==> position[id][borrower].collateral[collateralIndex] == aColl[id][borrower][collateralIndex] - seizedAssets
@custom:assert collateralIndex >= 128 ==> seizedAssets == 0


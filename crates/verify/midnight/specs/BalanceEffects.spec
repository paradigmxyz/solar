# ======================================================================== acct: BalanceEffects
# certora/specs/BalanceEffects.spec. Effects are stated per frame: at the end of the function's own
# writes, before its first state-changing external call, against the mirrors and snapshots of
# Acct.spec (the values when the function starts its own accounting, after touchMarket).
# creditAndDebtUnchangedByOtherFunctions and collateralUnchangedByOtherFunctions are the mirror
# invariants acctCredit/acctDebt/acctColl.

# updatePositionEffects: asserted inside _updatePosition (old() is its entry), so it holds at
# every call: updatePosition, take and withdraw.
== statement Midnight._updatePosition /return \(newCredit, newPendingFee, accruedFee\);/
@custom:assert position[id][user].credit == old(ACCT_VC(market, id, user))
@custom:assert position[id][user].pendingFee == old(ACCT_VP(market, id, user))
@custom:assert marketState[id].continuousFeeCredit == old(marketState[id].continuousFeeCredit) + old(ACCT_VF(market, id, user))
@custom:assert position[id][user].credit <= old(position[id][user].credit)
@custom:assert position[id][user].lastLossFactor == marketState[id].lossFactor
@custom:assert block.timestamp < 2**128 ==> position[id][user].lastAccrual == block.timestamp
@custom:assert forall bytes32 i, address u :: position[i][u].debt == old(position[i][u].debt)
@custom:assert forall bytes32 i, address u :: (i != id || u != user) ==> position[i][u].credit == old(position[i][u].credit)
@custom:assert block.timestamp < 2**128 ==> ACCT_VC(market, id, user) == position[id][user].credit

# withdrawEffects.
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert position[id][onBehalf].credit == acctSnapVC - units
@custom:assert forall bytes32 i, address u :: position[i][u].debt == acctDebt[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].credit == acctCredit[i][u]
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapVF

# takeEffects, takeBuyerEffects, takeSellerEffects.
== statement Midnight.take /address buyerCallback = /
@custom:assert position[id][buyer].credit - position[id][buyer].debt == acctSnapBVC - acctDebt[id][buyer] + units
@custom:assert position[id][seller].credit - position[id][seller].debt == acctSnapSVC - acctDebt[id][seller] - units
@custom:assert forall bytes32 i, address u :: (i != id || (u != buyer && u != seller)) ==> position[i][u].debt == acctDebt[i][u] && position[i][u].credit == acctCredit[i][u]
@custom:assert position[id][buyer].credit > acctSnapBVC ==> position[id][buyer].debt == 0
@custom:assert position[id][buyer].credit >= acctSnapBVC && position[id][buyer].credit <= acctSnapBVC + units
@custom:assert position[id][buyer].debt <= acctDebt[id][buyer] && position[id][buyer].debt + units >= acctDebt[id][buyer]
@custom:assert position[id][seller].debt > acctDebt[id][seller] ==> position[id][seller].credit == 0
@custom:assert position[id][seller].debt >= acctDebt[id][seller] && position[id][seller].debt <= acctDebt[id][seller] + units
@custom:assert position[id][seller].credit <= acctSnapSVC && position[id][seller].credit + units >= acctSnapSVC

# repayEffects (debt -units is in Acct.spec).
== statement Midnight.repay /address payer = callback/
@custom:assert forall bytes32 i, address u :: position[i][u].credit == acctCredit[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].debt == acctDebt[i][u]

# liquidateEffects and liquidateCollateralEffects (collateral -seizedAssets is in Acct.spec).
== statement Midnight.liquidate /address payer = callback/
@custom:assert position[id][borrower].debt + repaidUnits <= acctDebt[id][borrower]
@custom:assert forall bytes32 i, address u :: position[i][u].credit == acctCredit[i][u]
@custom:assert forall bytes32 i, address u :: (i != id || u != borrower) ==> position[i][u].debt == acctDebt[i][u]
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != borrower || k != collateralIndex) ==> position[i][u].collateral[k] == acctColl[i][u][k]

# supplyCollateralEffects.
== statement Midnight.supplyCollateral /emit EventsLib.SupplyCollateral/
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != onBehalf || k != collateralIndex) ==> position[i][u].collateral[k] == acctColl[i][u][k]

# withdrawCollateralCollateralEffects.
== statement Midnight.withdrawCollateral /if \(newCollateral == 0 && assets > 0\)/
@custom:assert forall bytes32 i, address u, uint256 k :: k < 128 && (i != id || u != onBehalf || k != collateralIndex) ==> position[i][u].collateral[k] == acctColl[i][u][k]

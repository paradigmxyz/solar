# ======================================================================== acct: LossFactor
# certora/specs/LossFactor.spec. onlyLiquidateChangesMarketLossFactor is the mirror acctLF
# (synced only in liquidate); updatePositionSyncsLastLossFactor is asserted in _updatePosition
# (BalanceEffects.spec).

# lossFactorChangesIffBadDebt.
== statement Midnight.liquidate /address payer = callback/
@custom:assert acctLF[id] < ACCT_MAX128 ==> (marketState[id].lossFactor != acctLF[id] <==> marketState[id].totalUnits < acctTU[id])

# updatePositionPreservesCreditWhenLossIndexCurrent and
# updatePositionPreservesContinuousFeeCreditWhenLastAccrualIsUpToDate: at every _updatePosition.
== statement Midnight._updatePosition /return \(newCredit, newPendingFee, accruedFee\);/
@custom:assert old(position[id][user].lastLossFactor) == marketState[id].lossFactor && marketState[id].lossFactor < ACCT_MAX128 && old(position[id][user].pendingFee) <= old(position[id][user].credit) ==> position[id][user].credit + accruedFee == old(position[id][user].credit) && position[id][user].pendingFee + accruedFee == old(position[id][user].pendingFee) && newCredit + accruedFee == old(position[id][user].credit) && newPendingFee + accruedFee == old(position[id][user].pendingFee)
@custom:assert old(position[id][user].lastAccrual) == block.timestamp ==> marketState[id].continuousFeeCredit == old(marketState[id].continuousFeeCredit)

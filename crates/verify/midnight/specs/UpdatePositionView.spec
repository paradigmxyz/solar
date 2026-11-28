# ======================================================================== acct: UpdatePositionView
# certora/specs/UpdatePositionView.spec. Asserted at updatePositionView's return over its own
# locals (credit, slashed credit, pending fee, accrued fee); the returned credit is
# uint128(postSlashCredit) - fee and the returned pending fee uint128(postSlashPendingFee) - fee.
# Certora's preciseCreditCorrect (credit * PRECISION / (MAX - lastLossFactor) kept exactly in a
# ghost, PRECISION assumed divisible by every factor) only serves to state the slashing bound
# without division; it is stated here directly, cross-multiplied.

# noCreditWhenLastLossFactorMaxed.
== contract Midnight
@custom:invariant forall bytes32 i, address u :: position[i][u].lastLossFactor == ACCT_MAX128 ==> position[i][u].credit == 0

# updatePositionViewProperties (under lastLossFactor <= lossFactor and lastAccrual <=
# block.timestamp, as Certora requires) and updatePositionViewEqualsCreditWhenSynced.
== statement Midnight.updatePositionView /return \(uint128\(postSlashCredit\) - fee/
@custom:assert _lastLossFactor <= marketState[id].lossFactor && _lastAccrual <= block.timestamp ==> fee <= _pendingFee
@custom:assert _lastLossFactor <= marketState[id].lossFactor && _lastLossFactor < ACCT_MAX128 ==> (postSlashCredit - fee + fee) * (ACCT_MAX128 - _lastLossFactor) <= _credit * (ACCT_MAX128 - marketState[id].lossFactor)
@custom:assert _lastLossFactor <= marketState[id].lossFactor ==> postSlashCredit - fee <= _credit
@custom:assert _lastLossFactor <= marketState[id].lossFactor && _lastAccrual <= block.timestamp ==> postSlashPendingFee - fee <= _pendingFee
@custom:assert marketState[id].lossFactor == ACCT_MAX128 ==> postSlashCredit - fee == 0 && fee == 0
@custom:assert _lastLossFactor == marketState[id].lossFactor && _lastAccrual == block.timestamp ==> postSlashCredit - fee == _credit

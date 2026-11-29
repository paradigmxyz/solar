# ======================================================================== acct: UpdatePositionView
# certora/specs/UpdatePositionView.spec. updatePositionViewProperties and
# updatePositionViewEqualsCreditWhenSynced are ensures of harness/AcctHarness.sol (acctView).
# Certora's preciseCreditCorrect (credit * PRECISION / (MAX - lastLossFactor) kept exactly in a
# ghost, PRECISION assumed divisible by every factor) only serves to state the slashing bound
# without division; it is stated there directly, cross-multiplied.

# noCreditWhenLastLossFactorMaxed. The update sets lastLossFactor = lossFactor; when that is MAX
# the slashed credit is mulDivDown(credit, 0, MAX - lastLossFactor) = 0 (AcctLemmas, proved), so the
# checked uint128(postSlashCredit) - fee leaves 0.
== contract Midnight
@custom:invariant forall bytes32 i, address u :: position[i][u].lastLossFactor == ACCT_MAX128 ==> position[i][u].credit == 0
@custom:spec-import ../harness/AcctLemmas.sol

== statement Midnight.updatePositionView /uint128 _pendingFee = _position.pendingFee;/
@custom:use AcctLemmas.mulDivDownZeroBGuarded(_credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - _lastLossFactor)

# The accrued fee is at most the slashed pending fee (so its uint128 cast is exact and the returned
# credit is postSlashCredit - fee). The arguments are guarded so they stay in uint256 on every path
# (a @custom:use binds them unchecked); on the path that computes the fee they are its arguments.
== statement Midnight.updatePositionView /uint128 fee =/
@custom:use AcctLemmas.mulDivDownArgLeDenomBGuarded(postSlashPendingFee, (_lastAccrual < market.maturity && accrualEnd >= _lastAccrual ? accrualEnd - _lastAccrual : 0), (_lastAccrual < market.maturity ? market.maturity - _lastAccrual : 0))

# updatePositionViewProperties (under lastLossFactor <= lossFactor and lastAccrual <=
# block.timestamp, as Certora requires) and updatePositionViewEqualsCreditWhenSynced.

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

== statement Midnight.updatePositionView /uint128 _pendingFee = _position.pendingFee;/
@custom:use AcctLemmas.mulDivDownZeroBGuarded(_credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - _lastLossFactor)

# The accrued fee is at most the slashed pending fee (so its uint128 cast is exact and the returned
# credit is postSlashCredit - fee). The arguments are guarded so they stay in uint256 on every path
# (a @custom:use binds them unchecked); on the path that computes the fee they are its arguments.
== statement Midnight.updatePositionView /uint128 fee =/
@custom:use AcctLemmas.mulDivDownArgLeDenomBGuarded(postSlashPendingFee, (_lastAccrual < market.maturity && accrualEnd >= _lastAccrual ? accrualEnd - _lastAccrual : 0), (_lastAccrual < market.maturity ? market.maturity - _lastAccrual : 0))

# updatePositionViewProperties (under lastLossFactor <= lossFactor and lastAccrual <=
# block.timestamp, as Certora requires) and updatePositionViewEqualsCreditWhenSynced.

# The view's intermediate values are the spec terms the snapshots use (ACCT_P_PSC, ACCT_P_PSPF,
# ACCT_FEE), with the bounds that make the casts of the slashed credit and pending fee exact. Proved at each inlining
# (take's two updates, withdraw, updatePosition, the harness), where the caller's path is still
# short, so the callers' snapshot equalities are linear.
== statement Midnight.updatePositionView /uint256 postSlashPendingFee =/
@custom:assert postSlashCredit == ACCT_P_PSC(id, user)
@custom:assert postSlashCredit <= _credit

== statement Midnight.updatePositionView /uint128 _lastAccrual = _position.lastAccrual;/
@custom:assert postSlashPendingFee == ACCT_P_PSPF(id, user)
@custom:assert postSlashPendingFee <= postSlashCredit
@custom:assert accrualEnd == (block.timestamp < market.maturity ? block.timestamp : market.maturity)
# A zero pending fee stays zero when slashed (UpZeroA, proved).
@custom:use AcctLemmas.mulDivUpZeroAGuarded(_pendingFee, (postSlashCredit <= _credit ? _credit - postSlashCredit : 0), _credit)
@custom:assert _pendingFee == 0 ==> postSlashPendingFee == 0

== statement Midnight.updatePositionView /return \(uint128\(postSlashCredit\) - fee/
@custom:assert fee == ACCT_FEE(postSlashPendingFee, _lastAccrual, market.maturity)
# At or after maturity the whole slashed pending fee accrues (Identity, proved).
@custom:use AcctLemmas.mulDivDownIdentityGuarded(postSlashPendingFee, (_lastAccrual < market.maturity && accrualEnd >= _lastAccrual ? accrualEnd - _lastAccrual : 0), (_lastAccrual < market.maturity ? market.maturity - _lastAccrual : 0))
@custom:assert block.timestamp >= market.maturity && _lastAccrual < market.maturity ==> fee == postSlashPendingFee

# Right after an update (before AuthFrames' syncs on the same statement, which run below these
# tags): a position that accrued up to maturity, or whose pending fee was 0 past maturity, has
# pending fee 0. Proved at each inlining, where the path is short; take's and withdraw's
# post-maturity facts rest on it.
== statement Midnight._updatePosition /return \(newCredit, newPendingFee, accruedFee\);/
@custom:assert (block.timestamp >= market.maturity && aLastAcc[id][user] < market.maturity) ==> position[id][user].pendingFee == 0
@custom:assert (aLastAcc[id][user] >= market.maturity && aPending[id][user] == 0) ==> position[id][user].pendingFee == 0

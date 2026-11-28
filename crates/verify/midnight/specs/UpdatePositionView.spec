# ======================================================================== acct: UpdatePositionView
# certora/specs/UpdatePositionView.spec. updatePositionViewProperties and
# updatePositionViewEqualsCreditWhenSynced are ensures of harness/AcctHarness.sol (acctView).
# Certora's preciseCreditCorrect (credit * PRECISION / (MAX - lastLossFactor) kept exactly in a
# ghost, PRECISION assumed divisible by every factor) only serves to state the slashing bound
# without division; it is stated there directly, cross-multiplied.

# noCreditWhenLastLossFactorMaxed.
== contract Midnight
@custom:invariant forall bytes32 i, address u :: position[i][u].lastLossFactor == ACCT_MAX128 ==> position[i][u].credit == 0

# updatePositionViewProperties (under lastLossFactor <= lossFactor and lastAccrual <=
# block.timestamp, as Certora requires) and updatePositionViewEqualsCreditWhenSynced.

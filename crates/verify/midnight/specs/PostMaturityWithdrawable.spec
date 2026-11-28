# ======================================================================== acct: PostMaturityWithdrawable
# certora/specs/PostMaturityWithdrawable.spec. withdrawableOnlyDecreasesOnWithdrawOrClaimContinuousFee:
# acctW is synced only in repay and liquidate (asserted increases) and in withdraw and
# claimContinuousFee. totalUnitsCannotIncreasePostMaturity: acctTU is synced in take (asserted
# non-increasing after maturity), withdraw, claimContinuousFee and liquidate (decreases).

# withdrawDecreaseBoundedByCredit: the decrease is units, at most the post-update credit
# (acctSnapVC, the up-to-date credit before the withdrawal; see BalanceEffects.spec), and other
# markets keep their withdrawable.
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert acctW[id] - marketState[id].withdrawable <= acctSnapVC
@custom:assert forall bytes32 o :: o != id ==> marketState[o].withdrawable == acctW[o]

# claimContinuousFeeDecreaseBoundedByCredit.
== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:assert acctW[id] - marketState[id].withdrawable <= marketState[id].continuousFeeCredit + amount
@custom:assert marketState[id].withdrawable <= acctW[id]
@custom:assert forall bytes32 o :: o != id ==> marketState[o].withdrawable == acctW[o]

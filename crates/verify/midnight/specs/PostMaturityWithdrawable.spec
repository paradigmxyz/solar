# ======================================================================== acct: PostMaturityWithdrawable
# certora/specs/PostMaturityWithdrawable.spec. withdrawableOnlyDecreasesOnWithdrawOrClaimContinuousFee:
# acctW is synced only in repay and liquidate (increases, WithdrawableMonotonicity.spec) and in
# withdraw and claimContinuousFee. totalUnitsCannotIncreasePostMaturity: acctTU is synced only in
# take (non-increasing after maturity, below), withdraw, claimContinuousFee and liquidate
# (decreases, below).

== statement Midnight.take /address buyerCallback = /
@custom:assert block.timestamp > offer.market.maturity ==> marketState[id].totalUnits <= acctTU[id]

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert marketState[id].totalUnits == acctTU[id] - units
# withdrawDecreaseBoundedByCredit: the decrease is units, at most the up-to-date credit before
# the withdrawal (acctSnapVC), and other markets keep their withdrawable.
@custom:assert acctW[id] - marketState[id].withdrawable <= acctSnapVC
@custom:assert forall bytes32 o :: o != id ==> marketState[o].withdrawable == acctW[o]

== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:assert marketState[id].totalUnits == acctTU[id] - amount
# claimContinuousFeeDecreaseBoundedByCredit (continuousFeeCredit before = after + amount).
@custom:assert acctW[id] - marketState[id].withdrawable <= marketState[id].continuousFeeCredit + amount
@custom:assert marketState[id].withdrawable <= acctW[id]
@custom:assert forall bytes32 o :: o != id ==> marketState[o].withdrawable == acctW[o]

== statement Midnight.liquidate /address payer = callback/
@custom:assert marketState[id].totalUnits <= acctTU[id]

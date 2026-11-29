# ======================================================================== acct: WithdrawableMonotonicity
# certora/specs/WithdrawableMonotonicity.spec. The "unchanged" rules are the mirror invariants
# acctW and acctCSF (Acct.spec): only the write sites below sync them, so no other function
# writes withdrawable or claimableSettlementFee.

# repayIncreasesWithdrawable.
== statement Midnight.repay /address payer = callback/
@custom:assert marketState[id].withdrawable == acctW[id] + units

# liquidateIncreasesWithdrawable (repaidUnits is liquidate's second return value).
== statement Midnight.liquidate /address payer = callback/
@custom:assert marketState[id].withdrawable == acctW[id] + repaidUnits

# withdrawDecreasesWithdrawableExactly.
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert marketState[id].withdrawable == acctW[id] - units

# claimContinuousFeeDecreasesWithdrawableExactly.
== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:assert marketState[id].withdrawable == acctW[id] - amount

# claimDecreasesClaimableSettlementFee.
== statement Midnight.claimSettlementFee /emit EventsLib.ClaimSettlementFee/
@custom:assert claimableSettlementFee[token] == acctCSF[token] - amount

# takeIncreasesClaimableSettlementFee: the loan token's claimable fee grows by exactly
# buyerAssets - sellerAssets, every other token's is unchanged.
== statement Midnight.take /address buyerCallback = /
@custom:assert claimableSettlementFee[offer.market.loanToken] == acctCSF[offer.market.loanToken] + buyerAssets - sellerAssets
@custom:assert forall address t :: t != offer.market.loanToken ==> claimableSettlementFee[t] == acctCSF[t]

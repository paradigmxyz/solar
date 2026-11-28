# ======================================================================== acct: WithdrawableMonotonicity
# certora/specs/WithdrawableMonotonicity.spec. The exact-effect rules are asserted in Acct.spec at
# each write site against the mirrors (repay +units, liquidate +repaidUnits, withdraw -units,
# claimContinuousFee -amount, claimSettlementFee -amount); the "unchanged" rules are the mirror
# invariants (acctW, acctCSF): only those write sites and take sync them.

# takeIncreasesClaimableSettlementFee: the loan token's claimable fee grows by exactly
# buyerAssets - sellerAssets, every other token's is unchanged.
== statement Midnight.take /address buyerCallback = /
@custom:assert claimableSettlementFee[offer.market.loanToken] == acctCSF[offer.market.loanToken] + buyerAssets - sellerAssets
@custom:assert forall address t :: t != offer.market.loanToken ==> claimableSettlementFee[t] == acctCSF[t]

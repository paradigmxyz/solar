# ======================================================================== acct: PostMaturityDebt
# certora/specs/PostMaturityDebt.spec, debtCannotIncreasePostMaturity: debt is mirrored (acctDebt);
# its write sites are take (asserted in Acct.spec: the seller's debt does not grow once
# block.timestamp > maturity, the buyer's never grows), repay and liquidate (decreases,
# asserted in Acct.spec). No other function syncs acctDebt, so none writes debt.

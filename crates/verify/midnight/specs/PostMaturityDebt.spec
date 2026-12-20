# ======================================================================== acct: PostMaturityDebt
# certora/specs/PostMaturityDebt.spec, debtCannotIncreasePostMaturity. Debt is mirrored (aDebt);
# its write sites are take, repay and liquidate, each asserted below (the buyer's debt never
# grows in take, the seller's does not once block.timestamp > maturity, repay and liquidate only
# decrease it). No other function syncs aDebt, so none writes debt.

== statement Midnight.take /address buyerCallback = /
@custom:assert block.timestamp > offer.market.maturity ==> position[id][seller].debt <= aDebt[id][seller]
@custom:assert position[id][buyer].debt <= aDebt[id][buyer]

== statement Midnight.repay /address payer = callback/
@custom:assert position[id][onBehalf].debt == aDebt[id][onBehalf] - units

== statement Midnight.liquidate /address payer = callback/
@custom:assert position[id][borrower].debt <= aDebt[id][borrower]

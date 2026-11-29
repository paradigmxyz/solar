#include specs/Math.spec
#include specs/Midnight.spec
#include specs/Role.spec
#include specs/CreatedMarkets.spec
#include specs/NotCreatedMarket.spec
#include specs/SettlementFeeBoundaries.spec
#include specs/OnlyAuthorizedCanChange.spec
#include specs/OnlyAuthorizedCanChangeUpdatedValues.spec
#include specs/AuthFrames.spec
#include specs/Acct.spec
#targets harness/AcctHarness.sol
# Non-vacuity variants of the acct per-frame asserts: each must fail (run one function at a time,
# e.g. --only MidnightAcct.take). Applied after the mirrors and snapshots, before their syncs.

== statement Midnight.take /address buyerCallback = /
@custom:assert consumed[offer.maker][offer.group] == aConsumed[offer.maker][offer.group] + units + 1
@custom:assert position[id][buyer].credit == acctSnapBVC + units + 1

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert marketState[id].withdrawable == acctW[id] - units + 1
@custom:assert position[id][onBehalf].credit == acctSnapVC - units + 1

== statement Midnight.repay /address payer = callback/
@custom:assert marketState[id].withdrawable == acctW[id] + units + 1

== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:assert marketState[id].totalUnits == acctTU[id]

== statement Midnight.claimSettlementFee /emit EventsLib.ClaimSettlementFee/
@custom:assert claimableSettlementFee[token] == acctCSF[token]

== statement Midnight.setConsumed /emit EventsLib.SetConsumed/
@custom:assert consumed[onBehalf][group] > aConsumed[onBehalf][group]

== statement Midnight.liquidate /address payer = callback/
@custom:assert position[id][borrower].debt + repaidUnits + 1 <= aDebt[id][borrower]

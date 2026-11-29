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
#include specs/BalanceEffects.spec
#include specs/Consume.spec
#include specs/ContinuousFee.spec
#include specs/ContinuousFeeReverts.spec
#include specs/LossFactor.spec
#include specs/NetCredit.spec
#include specs/PostMaturityDebt.spec
#include specs/PostMaturityWithdrawable.spec
#include specs/SettlementFeeSpread.spec
#include specs/SplitPreservesAccounting.spec
#include specs/UpdateBeforeCredit.spec
#include specs/UpdatePositionView.spec
#include specs/WithdrawableMonotonicity.spec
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

# Variants of the step asserts and the liveness asserts (round 3).
== statement Midnight.withdraw /Position storage _position = position\[id\]\[onBehalf\];/
@custom:assert position[id][onBehalf].credit == acctSnapVC + 1

== statement Midnight.withdraw /_marketState.totalUnits -= UtilsLib.toUint128\(units\);/
@custom:assert ACCT_WLIVE ==> units < marketState[id].totalUnits

== statement Midnight.take /uint256 buyerCreditIncrease = UtilsLib.zeroFloorSub/
@custom:assert position[id][seller].pendingFee == acctSnapSVP + 1

== statement Midnight.liquidate /_position.debt -= uint128\(badDebt\);/
@custom:assert ACCT_LLIVE ==> badDebt < position[id][borrower].debt

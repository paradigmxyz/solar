# ======================================================================== acct: SplitPreservesAccounting
# certora/specs/SplitPreservesAccounting.spec and SplitDoesNotPunishMakerOrFavorTaker.spec. Certora
# runs take(A) and take(B); take(C) from one state. Here: take's accounting as a function of the
# up-to-date state it starts from (below, per frame), the second take starting in sync with the
# view (AcctHarness.acctView: synced credit is the view's, no fee accrues), and the composition
# lemmas AcctHarness.acctSplitAccounting / acctSplitAssets.
@define ACCT_MIN(x, y) (x < y ? x : y)
@define ACCT_ZFS(x, y) (x > y ? x - y : 0)

== contract Midnight
@custom:ghost uint256 acctSnapBC
@custom:ghost uint256 acctSnapSC

== statement Midnight.take /if \(hasCredit\(id, buyer\) \|\| units > buyerPos.debt\)/
@custom:ghost acctSnapBC = position[id][buyer].credit
@custom:ghost acctSnapSC = position[id][seller].credit

== statement Midnight.take /address buyerCallback = /
@custom:assert position[id][buyer].debt == aDebt[id][buyer] - ACCT_MIN(units, aDebt[id][buyer])
@custom:assert position[id][buyer].credit == acctSnapBVC + ACCT_ZFS(units, aDebt[id][buyer])
@custom:assert position[id][seller].credit == acctSnapSVC - ACCT_MIN(units, acctSnapSVC)
@custom:assert position[id][seller].debt == aDebt[id][seller] + units - ACCT_MIN(units, acctSnapSVC)
@custom:assert marketState[id].totalUnits == acctTU[id] + ACCT_ZFS(units, aDebt[id][buyer]) - ACCT_MIN(units, acctSnapSVC)
@custom:assert (acctSnapBC > 0 || units > aDebt[id][buyer]) ? (position[id][buyer].lastLossFactor == marketState[id].lossFactor && (block.timestamp < 2**128 ==> position[id][buyer].lastAccrual == block.timestamp)) : (position[id][buyer].lastLossFactor == aLastLf[id][buyer] && position[id][buyer].lastAccrual == aLastAcc[id][buyer])
@custom:assert acctSnapSC > 0 ? (position[id][seller].lastLossFactor == marketState[id].lossFactor && (block.timestamp < 2**128 ==> position[id][seller].lastAccrual == block.timestamp)) : (position[id][seller].lastLossFactor == aLastLf[id][seller] && position[id][seller].lastAccrual == aLastAcc[id][seller])
@custom:assert buyerAssets == (offer.buy ? UtilsLib.mulDivDown(units, buyerPrice, 1000000000000000000) : UtilsLib.mulDivUp(units, buyerPrice, 1000000000000000000))
@custom:assert sellerAssets == (offer.buy ? UtilsLib.mulDivDown(units, sellerPrice, 1000000000000000000) : UtilsLib.mulDivUp(units, sellerPrice, 1000000000000000000))

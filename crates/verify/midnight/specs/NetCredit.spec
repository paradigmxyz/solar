# ======================================================================== acct: NetCredit
# certora/specs/NetCredit.spec. Net credit = up-to-date credit - up-to-date pending fee
# (ACCT_VC - ACCT_VP = slashed credit - slashed pending fee: the accrued fee cancels).
@define ACCT_NET(m, id, u) (ACCT_VC(m, id, u) - ACCT_VP(m, id, u))
@define ACCT_NC_PRE(id, u) (position[id][u].pendingFee <= position[id][u].credit && position[id][u].lastLossFactor <= marketState[id].lossFactor && position[id][u].lastAccrual <= block.timestamp)

# pendingFeeZeroAfterMaturity, inductive step at every write of pendingFee/lastAccrual (the
# function's own market: the only market with that id): _updatePosition, take, withdraw.
== statement Midnight._updatePosition /return \(newCredit, newPendingFee, accruedFee\);/
@custom:assert old(position[id][user].lastAccrual < market.maturity || position[id][user].pendingFee == 0) ==> (position[id][user].lastAccrual < market.maturity || position[id][user].pendingFee == 0)
# netCreditUnaffected: _updatePosition (the only position write outside take, withdraw and
# liquidate) keeps the net credit, under Certora's netCredit preconditions.
@custom:assert old(ACCT_NC_PRE(id, user)) ==> ACCT_NET(market, id, user) == old(ACCT_NET(market, id, user))

== statement Midnight.take /address buyerCallback = /
@custom:assert (acctLA[id][buyer] < offer.market.maturity || acctPF[id][buyer] == 0) ==> (position[id][buyer].lastAccrual < offer.market.maturity || position[id][buyer].pendingFee == 0)
@custom:assert (acctLA[id][seller] < offer.market.maturity || acctPF[id][seller] == 0) ==> (position[id][seller].lastAccrual < offer.market.maturity || position[id][seller].pendingFee == 0)
# takeNetCreditChangeForBuyerAndSeller (seller side; the buyer side needs
# continuousFee * timeToMaturity <= WAD, see PORT.md).
@custom:assert position[id][seller].credit - position[id][seller].pendingFee <= acctSnapSVC - acctSnapSVP

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert (acctLA[id][onBehalf] < market.maturity || acctPF[id][onBehalf] == 0) ==> (position[id][onBehalf].lastAccrual < market.maturity || position[id][onBehalf].pendingFee == 0)
# withdrawNetCreditNonIncreasing.
@custom:assert position[id][onBehalf].credit - position[id][onBehalf].pendingFee <= acctSnapVC - acctSnapVP
# withdrawDoesNotChangeOtherNetCredit: no other position's view input changes.
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].credit == acctCredit[i][u] && position[i][u].pendingFee == acctPF[i][u] && position[i][u].lastLossFactor == acctLLF[i][u] && position[i][u].lastAccrual == acctLA[i][u]
@custom:assert forall bytes32 i :: marketState[i].lossFactor == acctLF[i]

# liquidateWithoutBadDebtDoesNotChangeCredit: liquidate writes no position's view inputs.
== statement Midnight.liquidate /address payer = callback/
@custom:assert forall bytes32 i, address u :: position[i][u].credit == acctCredit[i][u] && position[i][u].pendingFee == acctPF[i][u] && position[i][u].lastLossFactor == acctLLF[i][u] && position[i][u].lastAccrual == acctLA[i][u]
@custom:assert forall bytes32 i :: i != id ==> marketState[i].lossFactor == acctLF[i]

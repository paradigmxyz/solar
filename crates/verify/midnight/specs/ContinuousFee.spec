# ======================================================================== acct: ContinuousFee
# certora/specs/ContinuousFee.spec, against the view snapshots of Acct.spec (taken before the
# function's own _updatePosition calls) at the end of its own writes.

# Split forms, proved first (before take's last write, which only writes consumed): the credit
# deltas are take's buyerCreditIncrease / sellerCreditDecrease, and the fee formulas in those terms
# (the mulDiv definitions are applied in Acct.spec's take steps; timeToMaturity == ACCT_TTM there).
== statement Midnight.take /consumed\[offer.maker\]\[offer.group\] = uint128\(newConsumed\);/
@custom:assert position[id][buyer].credit - acctSnapBVC == buyerCreditIncrease
@custom:assert position[id][buyer].pendingFee == acctSnapBVP + (buyerCreditIncrease * (marketState[id].continuousFee * timeToMaturity)) / 1000000000000000000
@custom:assert acctSnapSVC - position[id][seller].credit == sellerCreditDecrease
@custom:assert acctSnapSVC == 0 ? position[id][seller].pendingFee == acctSnapSVP : acctSnapSVP == position[id][seller].pendingFee + (acctSnapSVP * sellerCreditDecrease + acctSnapSVC - 1) / acctSnapSVC

# continuousFeeNotOverchargedForBuyer, pendingFeeDecreasesProportionallyForSeller,
# continuousFeeCreditIncreasesByAccruedFees, takeDoesNotAffectThirdParties.
== statement Midnight.take /address buyerCallback = /
# (continuousFeeNotOverchargedForBuyer is the split form above: Certora's creditDelta * fee * ttm
# with creditDelta = buyerCreditIncrease and ttm = timeToMaturity = ACCT_TTM, each proved; stated
# with creditDelta substituted, z3 does not match the products, which it flattens.)
# (pendingFeeDecreasesProportionallyForSeller likewise: the split form above, with creditDelta =
# sellerCreditDecrease proved; the literal form proved in one run (21 s) and timed out at 180 s in
# the next, so it is not kept.)
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapBVF + acctSnapSVF
@custom:assert forall address u :: u != buyer && u != seller ==> position[id][u].credit == aCredit[id][u] && position[id][u].pendingFee == aPending[id][u] && position[id][u].lastLossFactor == aLastLf[id][u] && position[id][u].lastAccrual == aLastAcc[id][u]
@custom:assert marketState[id].lossFactor == aLf[id]

# pendingFeeDecreasesProportionallyOnWithdraw. Steps: right after the update the position is the
# snapshot view (pending fee <= credit); the decrease is mulDivUp(pending, units, credit), whose
# definition and bound (<= units, as pending <= credit) are MulDivLemmas' (proved).
== statement Midnight.withdraw /Position storage _position = position\[id\]\[onBehalf\];/
@custom:assert position[id][onBehalf].credit == acctSnapVC
@custom:assert position[id][onBehalf].pendingFee == acctSnapVP
@custom:assert acctSnapVP <= acctSnapVC

== statement Midnight.withdraw /_position.pendingFee -= pendingFeeDecrease;/
@custom:use MulDivLemmas.mulDivUpDef(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit)
@custom:use MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorA(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit)

== statement Midnight.withdraw /emit EventsLib.Withdraw/
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert acctSnapVC == 0 ? position[id][onBehalf].pendingFee == acctSnapVP : position[id][onBehalf].pendingFee == acctSnapVP - (acctSnapVP * units + acctSnapVC - 1) / acctSnapVC

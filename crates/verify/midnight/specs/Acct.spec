# ======================================================================== acct (shared)
# Shared mirrors and view macros for the accounting and fee area (BalanceEffects,
# WithdrawableMonotonicity, Consume, PostMaturityDebt, PostMaturityWithdrawable, LossFactor, ...).
#
# Certora proves "f leaves X unchanged" / "f never decreases X" parametrically and assumes
# callbacks do not reenter. Here each mirrored storage field X has a ghost copy and a contract
# invariant X == copy. The copy is synced from storage right after each write site, before the
# next external call, and the per-write property (direction of change, who may change it) is
# asserted against the copy's old value at that point. The invariant is assumed on entry and
# checked at every exit and before every external call of every function (multicall kept), so
# no write escapes a sync: the properties hold per frame at any reentrancy depth.
#
# Position and consumed mirrors are the auth area's (aCredit, aDebt, aColl, aConsumed, aPending,
# aLastLf, aLastAcc in OnlyAuthorizedCanChange*.spec, aLf in Midnight.spec, synced in
# AuthFrames.spec). This file adds withdrawable, totalUnits and claimableSettlementFee. Asserts
# against a mirror must run before its sync: apply_specs puts a later spec file's tags above an
# earlier one's on the same line, so asserts on lines shared with AuthFrames.spec live in files
# sorted after it.

@define ACCT_MAX128 340282366920938463463374607431768211455
@define ACCT_TTM(m) (m.maturity > block.timestamp ? m.maturity - block.timestamp : 0)

== contract Midnight
@custom:spec-import ../harness/AcctLemmas.sol
@custom:ghost mapping(bytes32 => uint256) acctW
@custom:ghost mapping(bytes32 => uint256) acctTU
@custom:ghost mapping(address => uint256) acctCSF
@custom:invariant forall bytes32 i :: marketState[i].withdrawable == acctW[i]
@custom:invariant forall bytes32 i :: marketState[i].totalUnits == acctTU[i]
@custom:invariant forall address t :: claimableSettlementFee[t] == acctCSF[t]

# ---------------------------------------------------------------- syncs

== statement Midnight.claimSettlementFee /emit EventsLib.ClaimSettlementFee/
@custom:ghost acctCSF[token] = claimableSettlementFee[token]

== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:ghost acctW[id] = marketState[id].withdrawable
@custom:ghost acctTU[id] = marketState[id].totalUnits

# take: every write (including its _updatePosition calls) is above this line, and every external
# call above it is a view call.
== statement Midnight.take /address buyerCallback = /
@custom:ghost acctTU[id] = marketState[id].totalUnits
@custom:ghost acctCSF[offer.market.loanToken] = claimableSettlementFee[offer.market.loanToken]

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:ghost acctW[id] = marketState[id].withdrawable
@custom:ghost acctTU[id] = marketState[id].totalUnits

== statement Midnight.repay /address payer = callback/
@custom:ghost acctW[id] = marketState[id].withdrawable

== statement Midnight.liquidate /address payer = callback/
@custom:ghost acctTU[id] = marketState[id].totalUnits
@custom:ghost acctW[id] = marketState[id].withdrawable

# ---------------------------------------------------------------- up-to-date position view
# updatePositionView's arithmetic as spec expressions over storage: post-slash credit, post-slash
# pending fee, accrued fee, and the returned credit (VC) and pending fee (VP).
@define ACCT_PSC(c, llf, lf) (llf < ACCT_MAX128 ? UtilsLib.mulDivDown(c, ACCT_MAX128 - lf, ACCT_MAX128 - llf) : 0)
@define ACCT_PSPF(c, p, psc) (c > 0 ? p - UtilsLib.mulDivUp(p, c - psc, c) : 0)
@define ACCT_FEE(pspf, la, mat) (la < mat ? uint128(UtilsLib.mulDivDown(pspf, (block.timestamp < mat ? block.timestamp : mat) - la, mat - la)) : 0)
@define ACCT_P_PSC(id, u) ACCT_PSC(position[id][u].credit, position[id][u].lastLossFactor, marketState[id].lossFactor)
@define ACCT_P_PSPF(id, u) ACCT_PSPF(position[id][u].credit, position[id][u].pendingFee, ACCT_P_PSC(id, u))
@define ACCT_VF(m, id, u) ACCT_FEE(ACCT_P_PSPF(id, u), position[id][u].lastAccrual, m.maturity)
@define ACCT_VC(m, id, u) (uint128(ACCT_P_PSC(id, u)) - ACCT_VF(m, id, u))
@define ACCT_VP(m, id, u) (uint128(ACCT_P_PSPF(id, u)) - ACCT_VF(m, id, u))

# Snapshots of the up-to-date view, taken right before the function's own _updatePosition calls
# (after touchMarket): what Certora reads with updatePositionView before the call.
== contract Midnight
@custom:ghost uint256 acctSnapVC
@custom:ghost uint256 acctSnapVP
@custom:ghost uint256 acctSnapVF
@custom:ghost uint256 acctSnapCFC
@custom:ghost uint256 acctSnapBVC
@custom:ghost uint256 acctSnapBVP
@custom:ghost uint256 acctSnapBVF
@custom:ghost uint256 acctSnapSVC
@custom:ghost uint256 acctSnapSVP
@custom:ghost uint256 acctSnapSVF

== statement Midnight.withdraw /_updatePosition\(market, id, onBehalf\);/
@custom:ghost acctSnapVC = ACCT_VC(market, id, onBehalf)
@custom:ghost acctSnapVP = ACCT_VP(market, id, onBehalf)
@custom:ghost acctSnapVF = ACCT_VF(market, id, onBehalf)
@custom:ghost acctSnapCFC = marketState[id].continuousFeeCredit

== statement Midnight.take /if \(hasCredit\(id, buyer\) \|\| units > buyerPos.debt\)/
@custom:ghost acctSnapBVC = ACCT_VC(offer.market, id, buyer)
@custom:ghost acctSnapBVP = ACCT_VP(offer.market, id, buyer)
@custom:ghost acctSnapBVF = ACCT_VF(offer.market, id, buyer)
@custom:ghost acctSnapSVC = ACCT_VC(offer.market, id, seller)
@custom:ghost acctSnapSVP = ACCT_VP(offer.market, id, seller)
@custom:ghost acctSnapSVF = ACCT_VF(offer.market, id, seller)
@custom:ghost acctSnapCFC = marketState[id].continuousFeeCredit

# ---------------------------------------------------------------- steps: take
# Facts the per-frame take asserts rest on, each proved where it is stated (an assert is proved,
# then assumed). At the snapshot point, zero facts of the snapshotted views (both
# positions), from AcctLemmas (proved; the lemma arguments are guarded so they stay in uint256 on
# every path, since a @custom:use binds them unchecked, and equal the snapshot's terms wherever
# those are evaluated): a position take does not update has credit 0 and a view of 0 (ZeroA on the
# slashed credit and on the fee). The post-maturity facts of an updated position are proved in the
# view itself (UpdatePositionView.spec).
@define ACCT_MAX256W 115792089237316195423570985008687907853269984665640564039457584007913129639935
@define ACCT_G(x) (((x) >= 0 && (x) <= ACCT_MAX256W) ? (x) : 0)
@define ACCT_FB(m, id, u) ((position[id][u].lastAccrual < m.maturity && block.timestamp >= position[id][u].lastAccrual) ? (block.timestamp < m.maturity ? block.timestamp : m.maturity) - position[id][u].lastAccrual : 0)
@define ACCT_FD(m, id, u) (position[id][u].lastAccrual < m.maturity ? m.maturity - position[id][u].lastAccrual : 0)

== statement Midnight.take /if \(hasCredit\(id, buyer\) \|\| units > buyerPos.debt\)/
@custom:use AcctLemmas.mulDivDownZeroAGuarded(position[id][buyer].credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - position[id][buyer].lastLossFactor)
@custom:use AcctLemmas.mulDivDownZeroAGuarded(ACCT_G(ACCT_P_PSPF(id, buyer)), ACCT_FB(offer.market, id, buyer), ACCT_FD(offer.market, id, buyer))
@custom:use AcctLemmas.mulDivDownZeroAGuarded(position[id][seller].credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - position[id][seller].lastLossFactor)
@custom:use AcctLemmas.mulDivDownZeroAGuarded(ACCT_G(ACCT_P_PSPF(id, seller)), ACCT_FB(offer.market, id, seller), ACCT_FD(offer.market, id, seller))

# After the buyer's (conditional) update, then after the seller's: each position is its snapshot
# view (split by whether take updated it: an updated position was synced by _updatePosition, one
# not updated has credit 0 and a zero view), with pending fee <= credit; continuousFeeCredit grew
# by the accrued fees; after maturity a position whose pending fee was 0 past maturity, or that
# accrues up to maturity, has view pending fee 0. Asserting the buyer's facts before the seller's
# update keeps each query's path short.
@define ACCT_BUPD (acctSnapBC > 0 || units > aDebt[id][buyer])
@define ACCT_SUPD (acctSnapSC > 0)
@define ACCT_MAT offer.market.maturity

== statement Midnight.take /if \(hasCredit\(id, seller\)\) _updatePosition/
@custom:assert ACCT_BUPD ==> position[id][buyer].credit == acctSnapBVC
@custom:assert ACCT_BUPD ==> position[id][buyer].pendingFee == acctSnapBVP
@custom:assert !ACCT_BUPD ==> acctSnapBVC == 0
@custom:assert !ACCT_BUPD ==> acctSnapBVP == 0
@custom:assert !ACCT_BUPD ==> acctSnapBVF == 0
@custom:assert position[id][buyer].credit == acctSnapBVC
@custom:assert position[id][buyer].pendingFee == acctSnapBVP
@custom:assert acctSnapBVP <= acctSnapBVC
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapBVF
@custom:assert (ACCT_BUPD && block.timestamp >= ACCT_MAT && aLastAcc[id][buyer] < ACCT_MAT) ==> position[id][buyer].pendingFee == 0
@custom:assert (ACCT_BUPD && aLastAcc[id][buyer] >= ACCT_MAT && aPending[id][buyer] == 0) ==> position[id][buyer].pendingFee == 0
@custom:assert (block.timestamp >= ACCT_MAT && aLastAcc[id][buyer] < ACCT_MAT) ==> acctSnapBVP == 0
@custom:assert (block.timestamp >= ACCT_MAT && aLastAcc[id][buyer] >= ACCT_MAT && aPending[id][buyer] == 0) ==> acctSnapBVP == 0

== statement Midnight.take /uint256 buyerCreditIncrease = UtilsLib.zeroFloorSub/
@custom:assert ACCT_SUPD ==> position[id][seller].credit == acctSnapSVC
@custom:assert ACCT_SUPD ==> position[id][seller].pendingFee == acctSnapSVP
@custom:assert !ACCT_SUPD ==> acctSnapSVC == 0
@custom:assert !ACCT_SUPD ==> acctSnapSVP == 0
@custom:assert !ACCT_SUPD ==> acctSnapSVF == 0
@custom:assert position[id][seller].credit == acctSnapSVC
@custom:assert position[id][seller].pendingFee == acctSnapSVP
@custom:assert acctSnapSVP <= acctSnapSVC
@custom:assert (ACCT_SUPD && block.timestamp >= ACCT_MAT && aLastAcc[id][seller] < ACCT_MAT) ==> position[id][seller].pendingFee == 0
@custom:assert (ACCT_SUPD && aLastAcc[id][seller] >= ACCT_MAT && aPending[id][seller] == 0) ==> position[id][seller].pendingFee == 0
@custom:assert (block.timestamp >= ACCT_MAT && aLastAcc[id][seller] < ACCT_MAT) ==> acctSnapSVP == 0
@custom:assert (block.timestamp >= ACCT_MAT && aLastAcc[id][seller] >= ACCT_MAT && aPending[id][seller] == 0) ==> acctSnapSVP == 0
@custom:assert position[id][buyer].credit == acctSnapBVC
@custom:assert position[id][buyer].pendingFee == acctSnapBVP
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapBVF + acctSnapSVF
@custom:assert (block.timestamp >= ACCT_MAT && (aLastAcc[id][buyer] < ACCT_MAT || aPending[id][buyer] == 0)) ==> acctSnapBVP == 0
@custom:assert (block.timestamp >= ACCT_MAT && (aLastAcc[id][seller] < ACCT_MAT || aPending[id][seller] == 0)) ==> acctSnapSVP == 0

# The buyer's pending fee increase is mulDivDown(increase, fee * ttm, WAD): its definition, and 0
# when ttm is 0 (both proved). The arguments are the call's, which returned.
== statement Midnight.take /uint128 sellerPendingFeeDecrease = sellerPos\.credit > 0/
@custom:use AcctLemmas.mulDivDownDefGuarded(buyerCreditIncrease, marketState[id].continuousFee * timeToMaturity, 1000000000000000000)
@custom:use AcctLemmas.mulDivDownZeroBGuarded(buyerCreditIncrease, marketState[id].continuousFee * timeToMaturity, 1000000000000000000)

# The seller's pending fee decrease is mulDivUp(pending, decrease, credit) when credit > 0: its
# definition, and at most the decrease since pending <= credit (both proved).
== statement Midnight.take /require\(block.timestamp <= offer.market.maturity \|\| sellerDebtIncrease == 0/
@custom:use AcctLemmas.mulDivUpDefGuarded(position[id][seller].pendingFee, sellerCreditDecrease, position[id][seller].credit)
@custom:use AcctLemmas.mulDivUpArgLeDenomAGuarded(position[id][seller].pendingFee, sellerCreditDecrease, position[id][seller].credit)

# The fee amounts as plain arithmetic: the seller's decrease after the requires and before take's
# writes, the buyer's increase once its credit write has shown buyerCreditIncrease < 2^128 (the
# numerator bound of its mulDiv in the lemma's form: the code names the product fee * ttm, the
# lemma's argument is the product itself); each bounded by the credit change.
== statement Midnight.take /sellerPos.pendingFee -= sellerPendingFeeDecrease;/
@custom:assert timeToMaturity == ACCT_TTM(offer.market)
@custom:assert buyerCreditIncrease * (marketState[id].continuousFee * timeToMaturity) <= ACCT_MAX256W
@custom:assert buyerPendingFeeIncrease == (buyerCreditIncrease * (marketState[id].continuousFee * timeToMaturity)) / 1000000000000000000
@custom:assert buyerPendingFeeIncrease <= buyerCreditIncrease

== statement Midnight.take /buyerPos.debt -= UtilsLib.toUint128\(units - buyerCreditIncrease\);/
@custom:assert sellerCreditDecrease <= position[id][seller].credit
@custom:assert position[id][seller].credit == 0 ==> sellerPendingFeeDecrease == 0
@custom:assert position[id][seller].credit > 0 ==> sellerPendingFeeDecrease == (position[id][seller].pendingFee * sellerCreditDecrease + position[id][seller].credit - 1) / position[id][seller].credit
@custom:assert sellerPendingFeeDecrease <= sellerCreditDecrease

# take's return for units == 0 (Midnight.spec's takeInputOutputConsistency): both asset amounts
# are mulDiv(0, price, WAD) = 0 (ZeroA, proved).
== statement Midnight.take /uint256 sellerAssets = offer.buy/
@custom:use AcctLemmas.mulDivDownZeroAGuarded(units, buyerPrice, 1000000000000000000)
@custom:use AcctLemmas.mulDivUpZeroAGuarded(units, buyerPrice, 1000000000000000000)
@custom:use AcctLemmas.mulDivDownZeroAGuarded(units, sellerPrice, 1000000000000000000)
@custom:use AcctLemmas.mulDivUpZeroAGuarded(units, sellerPrice, 1000000000000000000)

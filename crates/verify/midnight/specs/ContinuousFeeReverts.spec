# ======================================================================== acct: ContinuousFeeReverts
# certora/specs/ContinuousFeeReverts.spec, continuousFeeActivationAddsNoReverts. Certora runs take
# twice from one state, before and after setMarketContinuousFee, with callbacks, gates and oracles
# summarized as deterministic and succeeding. Here: every operation of take whose revert depends on
# the market's continuous fee is the cap check (excluded: the fee is at most the offer's cap), the
# product continuousFee * timeToMaturity, the buyer's pending fee increase and its addition to the
# buyer's pending fee. Each is asserted not to revert unless an operation that does not depend on
# the fee reverts on the same path (toUint128(buyerCreditIncrease) for the buyer's credit), so a
# take that succeeds with fee 0 succeeds with any fee up to the cap.
@define ACCT_MAX256 115792089237316195423570985008687907853269984665640564039457584007913129639935

== statement Midnight.take /uint128 buyerPendingFeeIncrease =/
@custom:assert _marketState.continuousFee * timeToMaturity <= 1000000000000000000
@custom:assert buyerCreditIncrease > ACCT_MAX128 || buyerCreditIncrease * (_marketState.continuousFee * timeToMaturity) <= ACCT_MAX256
# mulDivDown(a, b, WAD) <= a for b <= WAD where the numerator fits (proved; b is in range by the
# assert above).
@custom:use AcctLemmas.mulDivDownArgLeDenomBGuarded(buyerCreditIncrease, _marketState.continuousFee * timeToMaturity, 1000000000000000000)
@custom:assert buyerCreditIncrease > ACCT_MAX128 || UtilsLib.mulDivDown(buyerCreditIncrease, _marketState.continuousFee * timeToMaturity, 1000000000000000000) <= buyerCreditIncrease

== statement Midnight.take /buyerPos.pendingFee \+= buyerPendingFeeIncrease;/
@custom:assert buyerPos.credit + buyerCreditIncrease > ACCT_MAX128 || buyerPos.pendingFee + buyerPendingFeeIncrease <= ACCT_MAX128

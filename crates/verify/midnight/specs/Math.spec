# ---------------------------------------------------------------- math
# Math libraries (area: math). UtilsLib's mulDivDown and mulDivUp are opaque spec
# functions with an exact contract: a call returns exactly when the denominator is
# nonzero and the numerator fits in uint256, and its result is the opaque
# application. MulDivLemmas (harness/MulDivLemmas.sol) proves Certora's
# MulDivAxioms about them as broadcast lemmas; see PORT.md, "Math libraries".

@define MATH_MAX 115792089237316195423570985008687907853269984665640564039457584007913129639935

== function UtilsLib.mulDivDown
@custom:opaque uninterpreted in specs, unfolded by reveal
@custom:ensures result == mulDivDown(x, y, d)
@custom:ensures d != 0 && x * y <= MATH_MAX
@custom:succeeds-if d != 0 && x * y <= MATH_MAX

== statement UtilsLib.mulDivDown /return \(x \* y\) \/ d;/
@custom:reveal mulDivDown(x, y, d)

== function UtilsLib.mulDivUp
@custom:opaque uninterpreted in specs, unfolded by reveal
@custom:ensures result == mulDivUp(x, y, d)
@custom:ensures d != 0 && x * y + (d - 1) <= MATH_MAX
@custom:succeeds-if d != 0 && x * y + (d - 1) <= MATH_MAX

== statement UtilsLib.mulDivUp /return \(x \* y \+ \(d - 1\)\) \/ d;/
@custom:reveal mulDivUp(x, y, d)

# ---------------------------------------------------------------- math: TickLib
# wExp's exact contract. On [-100e18, 100e18] (tickToPrice calls it on
# [-1.69e19, 1.69e19]) no unchecked operation wraps, q < 256 and expR * 2^q < 2^256,
# so the result is the formula below in exact arithmetic (division rounds towards
# zero, as Solidity's does).
@define MATH_LN2 693147180559945309
@define MATH_OFF 322611214989459870
@define MATH_Q(x) ((x + MATH_OFF) / MATH_LN2)
@define MATH_R(x) (x - MATH_Q(x) * MATH_LN2)
@define MATH_S(x) (MATH_R(x) * MATH_R(x) / 2000000000000000000)
@define MATH_T(x) (MATH_S(x) * MATH_R(x) / 3000000000000000000)
@define MATH_EXPR(x) (1000000000000000000 + MATH_R(x) + MATH_S(x) + MATH_T(x))
@define MATH_WPOS(x) (uint256(MATH_EXPR(x)) * 2 ** uint256(MATH_Q(x)))
# int256(0 - x) is -x written as the unchecked negation in wExp's code is encoded,
# so the recursive call's contract matches syntactically (see GAPS.md, math).
@define MATH_W(x) (x >= 0 ? MATH_WPOS(x) : 1000000000000000000000000000000000000 / MATH_WPOS(int256(0 - x)))

== function TickLib.wExp
@custom:requires -100000000000000000000 <= x && x <= 100000000000000000000
@custom:ensures x >= 0 ==> result == MATH_WPOS(x) && result >= 500000000000000000
@custom:ensures x < 0 ==> result == 1000000000000000000000000000000000000 / MATH_WPOS(int256(0 - x))
@custom:ensures result <= 2 ** 206

# Bounds that show no unchecked operation of the x >= 0 branch wraps.
== statement TickLib.wExp /int256 r = x - q \* ln2;/
@custom:assert q == MATH_Q(x) && 0 <= q && q <= 145

== statement TickLib.wExp /int256 secondTerm = r \* r/
@custom:assert r == MATH_R(x) && -322611214989459870 <= r && r < 370535965570485439

== statement TickLib.wExp /int256 thirdTerm = secondTerm \* r/
@custom:assert secondTerm == MATH_S(x) && 0 <= secondTerm && secondTerm <= 70000000000000000

== statement TickLib.wExp /int256 expR = 1e18/
@custom:assert thirdTerm == MATH_T(x) && -10000000000000000 <= thirdTerm && thirdTerm <= 10000000000000000

== statement TickLib.wExp /return uint256\(expR\) << uint256\(q\);/
@custom:assert expR == MATH_EXPR(x) && 500000000000000000 <= expR && expR <= 2000000000000000000

# priceToTick's binary search, proved for any number of iterations where a harness inlines it
# (harness/PriceToTickRules.sol): these specs name harness/TickToPriceRules.sol, so a run of
# TickLib.sol alone reports priceToTick as naming an unknown contract (nothing in src calls it).
# TickToPriceRules.priceAt(t) is tickToPrice(t) in terms of wExp's contract.
== statement TickLib.priceToTick /while \(low != high\)/
@custom:invariant low <= high && high <= 6744
@custom:invariant high == 6744 || TickToPriceRules.priceAt(high) >= price
@custom:invariant low == 0 || TickToPriceRules.priceAt(low - 1) < price

== statement TickLib.priceToTick /if \(tickToPrice\(mid\) < price\)/
@custom:use TickToPriceRules.argOfValue(mid)
@custom:use TickToPriceRules.wLink(TickToPriceRules.argOf(mid))
@custom:use TickToPriceRules.wBound(TickToPriceRules.argOf(mid))

== statement TickLib.priceToTick /return \(low \+ spacing - 1\) \/ spacing \* spacing;/
@custom:use TickToPriceRules.ceilMul(low, spacing)

# ---------------------------------------------------------------- math: EcrecoverAuthorizer
# Certora's EcrecoverAuthorizer.spec. The external call to Midnight may reenter, so
# the effect on nonces is asserted where this frame's effects are complete: just
# before that call (see PORT.md).
== function EcrecoverAuthorizer.setIsAuthorized
@custom:ensures block.timestamp <= authorization.deadline
@custom:ensures authorization.nonce == old(nonce[authorization.authorizer])

== statement EcrecoverAuthorizer.setIsAuthorized /^\s*IMidnight\(MIDNIGHT\)\s*$/
@custom:assert nonce[authorization.authorizer] == old(nonce[authorization.authorizer]) + 1
@custom:assert forall address a :: a != authorization.authorizer ==> nonce[a] == old(nonce[a])

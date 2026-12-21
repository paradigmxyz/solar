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
# wExp(x) recurses once, into wExp(-x) with -x > 0.
@custom:decreases x < 0 ? 1 : 0
@custom:succeeds-if -100000000000000000000 <= x && x <= 100000000000000000000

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

# tickToPrice's exact contract. Its argument to wExp is written as the unchecked code
# computes it (MATH_TARG), so wExp's contract instance matches syntactically; the rounding
# (MATH_PRICEOFW) is in exact arithmetic, as nothing wraps for w <= 2^206.
@define MATH_TARG(t) int256(4987541511039073 * int256(3372 - int256(t)))
@define MATH_PRICEOFW(w) ((1000000000000000000000000000000000000 + (1000000000000000000 + w - 1) / 2) / (1000000000000000000 + w) + (100000000000 - 1) / 2) / 100000000000 * 100000000000

# The contract states the price as TickPriceSpec.priceOf(tick), an opaque (unbounded) spec function
# whose body is the formula MATH_PRICEOFW(MATH_W(MATH_TARG(tick))), revealed in the proof below.
# Callers see priceOf uninterpreted: the formula itself (a term of megabytes once its macros expand)
# made every query of Midnight.take carry it (an acct query proved in 0.7 s without it took 14 s
# with it, and many of take's obligations timed out). Proofs that need the formula reveal priceOf
# (TickToPriceRules.tickToPriceOf / tickToPriceIn); the endpoint values and the rounding step, which
# other proofs read off the formula, are ensures of their own.
== contract TickLib
@custom:spec-import ../../harness/TickPriceSpec.sol

== function TickLib.tickToPrice
@custom:ensures tick <= 6744
@custom:ensures result == TickPriceSpec.priceOf(tick)
@custom:ensures result <= 1000000000000000000
@custom:ensures result % 100000000000 == 0
@custom:ensures tick == 0 ==> result == 0
@custom:ensures tick == 6744 ==> result == 1000000000000000000
@custom:succeeds-if tick <= 6744

== statement TickLib.tickToPrice /return uint256\(1e36\)/
@custom:reveal TickPriceSpec.priceOf(tick)

# priceToTick's binary search, proved for any number of iterations (Certora unrolls it 14
# times): tickToPrice(t) in these specs is the spec application a returning call equals.
== statement TickLib.priceToTick /while \(low != high\)/
@custom:invariant low <= high && high <= 6744
@custom:invariant high == 6744 || tickToPrice(high) >= price
@custom:invariant low == 0 || tickToPrice(low - 1) < price

# The tick returned is the least multiple of spacing at least low.
== statement TickLib.priceToTick /return \(low \+ spacing - 1\) \/ spacing \* spacing;/
@custom:assert spacing > 0 ==> (low + spacing - 1) / spacing * spacing >= low && (low + spacing - 1) / spacing * spacing < low + spacing
@custom:assert spacing > 0 ==> (low + spacing - 1) / spacing * spacing % spacing == 0
@custom:assert spacing > 0 ==> (low + spacing - 1) / spacing * spacing == 0 || (low + spacing - 1) / spacing * spacing >= spacing
@custom:assert spacing > 0 && low == 0 ==> (low + spacing - 1) / spacing * spacing == 0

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

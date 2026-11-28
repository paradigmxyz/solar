# ---------------------------------------------------------------- math
# Math libraries (area: math). UtilsLib's mulDivDown and mulDivUp are opaque spec
# functions with an exact contract: a call returns exactly when the denominator is
# nonzero and the numerator fits in uint256, and its result is the opaque
# application. MulDivLemmas (harness/MulDivLemmas.sol) proves Certora's
# MulDivAxioms about them as broadcast lemmas; see PORT.md, "Math libraries".

@define MATH_MAX 115792089237316195423570985008687907853269984665640564039457584007913129639935

== function UtilsLib.mulDivDown
@custom:opaque
@custom:ensures result == mulDivDown(x, y, d)
@custom:ensures d != 0 && x * y <= MATH_MAX
@custom:succeeds-if d != 0 && x * y <= MATH_MAX

== statement UtilsLib.mulDivDown /return \(x \* y\) \/ d;/
@custom:reveal mulDivDown(x, y, d)

== function UtilsLib.mulDivUp
@custom:opaque
@custom:ensures result == mulDivUp(x, y, d)
@custom:ensures d != 0 && x * y + (d - 1) <= MATH_MAX
@custom:succeeds-if d != 0 && x * y + (d - 1) <= MATH_MAX

== statement UtilsLib.mulDivUp /return \(x \* y \+ \(d - 1\)\) \/ d;/
@custom:reveal mulDivUp(x, y, d)

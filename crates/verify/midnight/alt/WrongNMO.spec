# Wrong variant of NoMultiplicationOverflow (non-vacuity): withdraw must FAIL here.
# Right after its mulDivUp the flag can be set (units huge); only the later
# toUint128(units) reverts such paths.
#include alt/NoMultiplicationOverflow.spec
#targets harness/CallsMidnight.sol

== statement Midnight.withdraw /_position.credit -= UtilsLib.toUint128\(units\);/
@custom:assert !nmoOverflow

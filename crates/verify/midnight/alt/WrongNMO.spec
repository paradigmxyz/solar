# Wrong variant of NoMultiplicationOverflow (non-vacuity): withdraw must FAIL here.
# Right after its mulDivUp the flag can be set (units huge); only the later
# toUint128(units) reverts such paths.
#include alt/NoMultiplicationOverflow.spec
#targets harness/CallsMidnight.sol

== statement Midnight.withdraw /_position.credit -= UtilsLib.toUint128\(units\);/
@custom:assert !nmoOverflow

# take and liquidate must FAIL too: before the toUint128 checks that bound units (take) and
# repaidUnits (liquidate), the flags can be set.
== statement Midnight.take /\(address buyer, address seller\) = offer.buy/
@custom:assert !nmoTakeBuyer
== statement Midnight.liquidate /if \(!postMaturityMode && lltv < WAD\) \{/
@custom:assert !nmoLiqSeized

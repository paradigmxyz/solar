# Wrong variant of NoDivisionByZero (non-vacuity): liquidate must FAIL here. The
# mulDivDown by liquidatedCollatPrice is reachable under the spec's assumptions (price
# loop, created-market facts, activated collateral with a nonzero price).
#include specs/Math.spec
#include alt/NoDivisionByZero.spec
#targets harness/CallsMidnightMath.sol

== statement Midnight.liquidate /seizedAssets = repaidUnits.mulDivDown\(lif, WAD\).mulDivDown\(ORACLE_PRICE_SCALE, liquidatedCollatPrice\);/
@custom:assert false

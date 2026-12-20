#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sumliq.spec
#include alt/liq-nodebt-liq.spec
#targets harness/Liq.sol
# Non-vacuity of alt/liq-nodebt-liq.spec: every liquidation clears the debt (false: a partial one
# leaves debt and collateral). It must fail.
== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
@custom:assert ndId == id && ndUser == borrower ==> position[ndId][ndUser].debt == 0

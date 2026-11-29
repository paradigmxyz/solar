#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sum.spec
#include alt/liq-stay.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-stay.spec: one claim weakened, asserted after the true ones; it must fail.
== statement Midnight.withdrawCollateral /SafeTransferLib\.safeTransfer\(collateralToken, receiver, assets\);/
# Healthy in sum form without fixed prices.
@custom:assert stId == id && stUser == onBehalf ==> ST_P.debt == 0 || ST_P.debt <= ST_SD(market.collateralParams)

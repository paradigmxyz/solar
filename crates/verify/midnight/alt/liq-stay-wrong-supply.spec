#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sum.spec
#include alt/liq-stay.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-stay.spec: one claim weakened, asserted after the true ones; it must fail.
== statement Midnight.supplyCollateral /SafeTransferLib\.safeTransferFrom\(collateralToken, msg\.sender/
# Health kept without the fit hypothesis (the new term may not be computable).
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> (old(ST_H(market.collateralParams)) ==> ST_H(market.collateralParams))

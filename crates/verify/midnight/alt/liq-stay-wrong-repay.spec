#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sum.spec
#include alt/liq-stay.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-stay.spec: one claim weakened, asserted after the true ones; it must fail.
== statement Midnight.repay /if \(callback != address\(0\)\) \{/
# repay leaves onBehalf's debt unchanged (it lowers it).
@custom:assert stId == id && stUser == onBehalf ==> ST_P.debt == old(ST_P.debt)

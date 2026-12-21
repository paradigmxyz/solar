#include specs/Math.spec
#targets harness/LiqLockWrong.sol
# Non-vacuity of the liquidation-lock relation: run with --only MidnightLockLeak.leakLock (must fail
# with a counterexample) and MidnightLockLeak.leakAndRestore (must verify).

# Wrong variant of ExternalCalls counting (non-vacuity): withdraw must FAIL.
#include alt/ExternalCalls.spec
#targets harness/CallsMidnight.sol

== function Midnight.withdraw
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 2
== function Midnight.take
@custom:ensures ecCalls[offer.market.loanToken] == old(ecCalls[offer.market.loanToken]) + 3
== function Midnight.flashLoan
@custom:ensures forall uint256 ecI :: ecI < tokens.length ==> ecCalls[tokens[ecI]] == old(ecCalls[tokens[ecI]]) + 1
# noOtherCall (built-in counters): multicall delegatecalls itself once per call, withdraw makes
# its CALL to the loan token and none with value.
== function Midnight.multicall
@custom:ensures __delegatecalls[address(this)] == old(__delegatecalls[address(this)]) + calls.length + 1
@custom:ensures calls.length > 0 ==> EC_NO_DELEGATE
== function Midnight.withdraw
@custom:ensures __calls[market.loanToken] == old(__calls[market.loanToken])
@custom:ensures __valuecalls[market.loanToken] == old(__valuecalls[market.loanToken]) + 1

# ExternalCalls (certora/specs/ExternalCalls.spec, confs/ExternalCalls.conf), run by
#   run-alt.sh ExternalCalls -- --only CallsMidnight.<fn>
# Certora counts the CALLs, STATICCALLs and DELEGATECALLs each entry point
# executes with opcode hooks (callees unresolved, so per frame). Here:
#  - frame ghosts (one per call frame, kept across external calls) count them:
#    ecCalls[a] at each statement calling SafeTransferLib.safeTransfer or
#    safeTransferFrom (one CALL each, to token) and at each callback statement, ecStatic[a] at each view
#    call (ratifier, enter gate, oracles, liquidator gate), ecDelegate at
#    multicall's delegatecall. The rules are Certora's asserts relative to the
#    frame's entry values (frame ghosts are arbitrary at entry).
#  - completeness of that list is checked, not trusted, for CALLs: ecG is an
#    ordinary ghost no code writes, which every non-view external call (and
#    delegatecall) havocs, so ecG == old(ecG) before the first expected call (and
#    == a snapshot ecS after the last) proves no CALL runs outside the counted
#    statements. The view-call list is by inspection (each high-level call to a
#    view interface function in src/Midnight.sol).
#targets harness/CallsMidnight.sol

@define EC_SAME_CALLS_BUT(x) (forall address ecA :: ecA != (x) ==> ecCalls[ecA] == old(ecCalls[ecA]))
@define EC_NO_CALLS (forall address ecA :: ecCalls[ecA] == old(ecCalls[ecA]))
@define EC_NO_STATIC (forall address ecA :: ecStatic[ecA] == old(ecStatic[ecA]))
@define EC_IS_ORACLE(m, a) (exists uint256 ecI :: ecI < m.collateralParams.length && m.collateralParams[ecI].oracle == a)

== contract Midnight
@custom:ghost uint256 ecG
@custom:ghost uint256 ecS
@custom:frame-ghost mapping(address => uint256) ecCalls
@custom:frame-ghost mapping(address => uint256) ecStatic
@custom:frame-ghost uint256 ecDelegate
@custom:frame-ghost bool ecActivates

# ---------------------------------------------------------------- counted statements
# Each SafeTransferLib.safeTransfer/safeTransferFrom makes one CALL, to token, with no
# value (its one token.call; library statements cannot update the host's frame
# ghosts), so the count goes on Midnight's statement that calls it.
== statement Midnight.claimSettlementFee /SafeTransferLib.safeTransfer\(token, receiver, amount\);/
@custom:ghost ecCalls[token] = ecCalls[token] + 1
== statement Midnight.claimContinuousFee /SafeTransferLib.safeTransfer\(market.loanToken, receiver, amount\);/
@custom:ghost ecCalls[market.loanToken] = ecCalls[market.loanToken] + 1
== statement Midnight.take /SafeTransferLib.safeTransferFrom\(offer.market.loanToken, payer, address\(this\)/
@custom:ghost ecCalls[offer.market.loanToken] = ecCalls[offer.market.loanToken] + 1
== statement Midnight.take /SafeTransferLib.safeTransferFrom\(offer.market.loanToken, payer, receiver, sellerAssets\)/
@custom:ghost ecCalls[offer.market.loanToken] = ecCalls[offer.market.loanToken] + 1
== statement Midnight.withdraw /SafeTransferLib.safeTransfer\(market.loanToken, receiver, units\);/
@custom:ghost ecCalls[market.loanToken] = ecCalls[market.loanToken] + 1
== statement Midnight.repay /SafeTransferLib.safeTransferFrom\(market.loanToken, payer, address\(this\), units\);/
@custom:ghost ecCalls[market.loanToken] = ecCalls[market.loanToken] + 1
== statement Midnight.supplyCollateral /SafeTransferLib.safeTransferFrom\(collateralToken, msg.sender, address\(this\), assets\);/
@custom:ghost ecCalls[collateralToken] = ecCalls[collateralToken] + 1
== statement Midnight.withdrawCollateral /SafeTransferLib.safeTransfer\(collateralToken, receiver, assets\);/
@custom:ghost ecCalls[collateralToken] = ecCalls[collateralToken] + 1
== statement Midnight.liquidate /SafeTransferLib.safeTransfer\(market.collateralParams\[collateralIndex\].token, receiver, seizedAssets\);/
@custom:ghost ecCalls[market.collateralParams[collateralIndex].token] = ecCalls[market.collateralParams[collateralIndex].token] + 1
== statement Midnight.liquidate /SafeTransferLib.safeTransferFrom\(market.loanToken, payer, address\(this\), repaidUnits\);/
@custom:ghost ecCalls[market.loanToken] = ecCalls[market.loanToken] + 1
== statement Midnight.flashLoan /SafeTransferLib.safeTransfer\(tokens\[i\], callback, assets\[i\]\);/
@custom:ghost ecCalls[tokens[i]] = ecCalls[tokens[i]] + 1
== statement Midnight.flashLoan /SafeTransferLib.safeTransferFrom\(tokens\[i\], callback, address\(this\), assets\[i\]\);/
@custom:ghost ecCalls[tokens[i]] = ecCalls[tokens[i]] + 1
== statement Midnight.take /bytes memory buyerCallbackData = /
@custom:ghost ecCalls[buyerCallback] = ecCalls[buyerCallback] + 1
== statement Midnight.take /bytes memory sellerCallbackData = /
@custom:ghost ecCalls[sellerCallback] = ecCalls[sellerCallback] + 1
== statement Midnight.take /require\(IRatifier\(offer.ratifier\).isRatified/
@custom:ghost ecStatic[offer.ratifier] = ecStatic[offer.ratifier] + 1
== statement Midnight.take /^\s*require\($/#3
# canIncreaseCredit(buyer), reached when the gate is set and the buyer's credit grows
@custom:ghost ecStatic[offer.market.enterGate] = ecStatic[offer.market.enterGate] + (offer.market.enterGate != address(0) && buyerCreditIncrease != 0 ? 1 : 0)
== statement Midnight.take /^\s*require\($/#4
# canIncreaseDebt(seller)
@custom:ghost ecStatic[offer.market.enterGate] = ecStatic[offer.market.enterGate] + (offer.market.enterGate != address(0) && sellerDebtIncrease != 0 ? 1 : 0)
== statement Midnight.isHealthy /uint256 price = IOracle\(collateralParam.oracle\).price\(\);/
@custom:ghost ecStatic[collateralParam.oracle] = ecStatic[collateralParam.oracle] + 1
== statement Midnight.liquidate /uint256 price = IOracle\(_collateralParam.oracle\).price\(\);/
@custom:ghost ecStatic[_collateralParam.oracle] = ecStatic[_collateralParam.oracle] + 1
== statement Midnight.liquidate /^\s*require\($/#1
# canLiquidate(msg.sender), reached when the gate is set
@custom:ghost ecStatic[market.liquidatorGate] = ecStatic[market.liquidatorGate] + (market.liquidatorGate != address(0) ? 1 : 0)
== statement Midnight.liquidate /if \(callback != address\(0\)\) \{/
@custom:ghost ecCalls[callback] = ecCalls[callback] + (callback != address(0) ? 1 : 0)
== statement Midnight.repay /if \(callback != address\(0\)\) \{/
@custom:ghost ecCalls[callback] = ecCalls[callback] + (callback != address(0) ? 1 : 0)
== statement Midnight.supplyCollateral /IOracle\(market.collateralParams\[collateralIndex\].oracle\).price\(\);/
@custom:ghost ecStatic[market.collateralParams[collateralIndex].oracle] = ecStatic[market.collateralParams[collateralIndex].oracle] + 1
== statement Midnight.supplyCollateral /_position.collateral\[collateralIndex\] = UtilsLib.toUint128\(oldCollateral \+ assets\);/
@custom:ghost ecActivates = oldCollateral == 0 && assets > 0
== statement Midnight.flashLoan /^\s*require\($/
@custom:ghost ecCalls[callback] = ecCalls[callback] + 1
== statement Midnight.multicall /address\(this\).delegatecall\(calls\[i\]\)/
@custom:ghost ecDelegate = ecDelegate + 1

== statement Midnight.touchMarket /for \(uint256 i = 0; i < market.collateralParams.length; i\+\+\) \{/
# The loop calls nothing; without these its havoc reaches the frame ghosts.
@custom:invariant ecCalls == old(ecCalls)
@custom:invariant ecStatic == old(ecStatic)
@custom:invariant ecDelegate == old(ecDelegate)
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
# The price loop makes view calls to the market's oracles only.
@custom:invariant ecCalls == old(ecCalls)
@custom:invariant ecDelegate == old(ecDelegate)
@custom:invariant forall address ecA :: ecStatic[ecA] != old(ecStatic[ecA]) ==> (ecA != address(0) && ecA == market.liquidatorGate) || EC_IS_ORACLE(market, ecA)

# ---------------------------------------------------------------- completeness (ecG)
== statement Midnight.withdraw /SafeTransferLib.safeTransfer\(market.loanToken, receiver, units\);/
@custom:assert ecG == old(ecG)
== statement Midnight.claimSettlementFee /SafeTransferLib.safeTransfer\(token, receiver, amount\);/
@custom:assert ecG == old(ecG)
== statement Midnight.claimContinuousFee /SafeTransferLib.safeTransfer\(market.loanToken, receiver, amount\);/
@custom:assert ecG == old(ecG)
== statement Midnight.supplyCollateral /SafeTransferLib.safeTransferFrom\(collateralToken, msg.sender, address\(this\), assets\);/
@custom:assert ecG == old(ecG)
== statement Midnight.withdrawCollateral /SafeTransferLib.safeTransfer\(collateralToken, receiver, assets\);/
@custom:assert ecG == old(ecG)
== statement Midnight.repay /if \(callback != address\(0\)\) \{/
@custom:assert ecG == old(ecG)
== statement Midnight.liquidate /SafeTransferLib.safeTransfer\(market.collateralParams\[collateralIndex\].token, receiver, seizedAssets\);/
@custom:assert ecG == old(ecG)
== statement Midnight.take /bool wasLocked = UtilsLib.tExchange\(/
@custom:assert ecG == old(ecG)
== statement Midnight.take /if \(!wasLocked\) UtilsLib.tExchange/
@custom:ghost ecS = ecG
== statement Midnight.touchMarket /return id;/
@custom:assert ecG == old(ecG)

# ---------------------------------------------------------------- rules
== function Midnight.withdraw
# withdrawCalls
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 1
@custom:ensures EC_SAME_CALLS_BUT(market.loanToken)
@custom:ensures EC_NO_STATIC

== function Midnight.take
# takeCalls (Certora's distinctness requires, to count the calls to each target)
@custom:requires offer.market.loanToken != address(0) && (offer.buy ? offer.callback : takerCallback) != offer.market.loanToken && (offer.buy ? takerCallback : offer.callback) != offer.market.loanToken && ((offer.buy ? offer.callback : takerCallback) == address(0) || (offer.buy ? offer.callback : takerCallback) != (offer.buy ? takerCallback : offer.callback))
@custom:ensures ecS == ecG
@custom:ensures ecCalls[offer.market.loanToken] == old(ecCalls[offer.market.loanToken]) + 2
@custom:ensures (offer.buy ? offer.callback : takerCallback) != address(0) ==> ecCalls[offer.buy ? offer.callback : takerCallback] == old(ecCalls[offer.buy ? offer.callback : takerCallback]) + 1
@custom:ensures (offer.buy ? takerCallback : offer.callback) != address(0) ==> ecCalls[offer.buy ? takerCallback : offer.callback] == old(ecCalls[offer.buy ? takerCallback : offer.callback]) + 1
@custom:ensures ecCalls[address(0)] == old(ecCalls[address(0)])
@custom:ensures forall address ecA :: ecA != offer.market.loanToken && ecA != (offer.buy ? offer.callback : takerCallback) && ecA != (offer.buy ? takerCallback : offer.callback) ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:ensures ecStatic[offer.ratifier] > old(ecStatic[offer.ratifier])
@custom:ensures forall address ecA :: ecStatic[ecA] != old(ecStatic[ecA]) ==> ecA == offer.ratifier || (ecA != address(0) && ecA == offer.market.enterGate) || EC_IS_ORACLE(offer.market, ecA)

== function Midnight.repay
# repayCalls
@custom:requires market.loanToken != address(0) && callback != market.loanToken
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 1
@custom:ensures callback != address(0) ==> ecCalls[callback] == old(ecCalls[callback]) + 1
@custom:ensures ecCalls[address(0)] == old(ecCalls[address(0)])
@custom:ensures forall address ecA :: ecA != market.loanToken && ecA != callback ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:ensures EC_NO_STATIC

== function Midnight.supplyCollateral
# supplyCollateralCalls
@custom:ensures ecCalls[market.collateralParams[collateralIndex].token] == old(ecCalls[market.collateralParams[collateralIndex].token]) + 1
@custom:ensures EC_SAME_CALLS_BUT(market.collateralParams[collateralIndex].token)
@custom:ensures forall address ecA :: (ecStatic[ecA] != old(ecStatic[ecA])) <==> (ecActivates && ecA == market.collateralParams[collateralIndex].oracle)

== function Midnight.withdrawCollateral
# withdrawCollateralCalls
@custom:ensures ecCalls[market.collateralParams[collateralIndex].token] == old(ecCalls[market.collateralParams[collateralIndex].token]) + 1
@custom:ensures EC_SAME_CALLS_BUT(market.collateralParams[collateralIndex].token)
@custom:ensures forall address ecA :: ecStatic[ecA] != old(ecStatic[ecA]) ==> EC_IS_ORACLE(market, ecA)

== function Midnight.liquidate
# liquidateCalls
@custom:requires market.collateralParams[collateralIndex].token != address(0) && market.loanToken != address(0) && market.collateralParams[collateralIndex].token != market.loanToken && callback != market.collateralParams[collateralIndex].token && callback != market.loanToken
@custom:ensures ecCalls[market.collateralParams[collateralIndex].token] == old(ecCalls[market.collateralParams[collateralIndex].token]) + 1
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 1
@custom:ensures callback != address(0) ==> ecCalls[callback] == old(ecCalls[callback]) + 1
@custom:ensures ecCalls[address(0)] == old(ecCalls[address(0)])
@custom:ensures forall address ecA :: ecA != market.collateralParams[collateralIndex].token && ecA != market.loanToken && ecA != callback ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:ensures forall address ecA :: ecStatic[ecA] != old(ecStatic[ecA]) ==> (ecA != address(0) && ecA == market.liquidatorGate) || EC_IS_ORACLE(market, ecA)

== function Midnight.flashLoan
# flashLoanCalls (Certora's distinctness requires)
@custom:requires forall uint256 ecI, uint256 ecJ :: ecI < ecJ && ecJ < tokens.length ==> tokens[ecI] != tokens[ecJ]
@custom:requires forall uint256 ecI :: ecI < tokens.length ==> tokens[ecI] != callback
@custom:ensures ecCalls[callback] == old(ecCalls[callback]) + 1
@custom:ensures forall uint256 ecI :: ecI < tokens.length ==> ecCalls[tokens[ecI]] == old(ecCalls[tokens[ecI]]) + 2
@custom:ensures forall address ecA :: ecA != callback && (forall uint256 ecI :: ecI < tokens.length ==> tokens[ecI] != ecA) ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:ensures EC_NO_STATIC
== statement Midnight.flashLoan /for \(uint256 i = 0; i < tokens.length; i\+\+\) \{/#1
@custom:invariant i <= tokens.length
@custom:invariant ecCalls[callback] == old(ecCalls[callback])
@custom:invariant forall uint256 ecI :: ecI < tokens.length ==> ecCalls[tokens[ecI]] == old(ecCalls[tokens[ecI]]) + (ecI < i ? 1 : 0)
@custom:invariant forall address ecA :: ecA != callback && (forall uint256 ecI :: ecI < tokens.length ==> tokens[ecI] != ecA) ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:invariant EC_NO_STATIC
== statement Midnight.flashLoan /for \(uint256 i = 0; i < tokens.length; i\+\+\) \{/#2
@custom:invariant i <= tokens.length
@custom:invariant ecCalls[callback] == old(ecCalls[callback]) + 1
@custom:invariant forall uint256 ecI :: ecI < tokens.length ==> ecCalls[tokens[ecI]] == old(ecCalls[tokens[ecI]]) + (ecI < i ? 2 : 1)
@custom:invariant forall address ecA :: ecA != callback && (forall uint256 ecI :: ecI < tokens.length ==> tokens[ecI] != ecA) ==> ecCalls[ecA] == old(ecCalls[ecA])
@custom:invariant EC_NO_STATIC

== function Midnight.claimSettlementFee
# claimSettlementFeeCalls
@custom:ensures ecCalls[token] == old(ecCalls[token]) + 1
@custom:ensures EC_SAME_CALLS_BUT(token)
@custom:ensures EC_NO_STATIC

== function Midnight.claimContinuousFee
# claimContinuousFeeCalls
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 1
@custom:ensures EC_SAME_CALLS_BUT(market.loanToken)
@custom:ensures EC_NO_STATIC

== function Midnight.isHealthy
# isHealthyCalls
@custom:ensures EC_NO_CALLS
@custom:ensures forall address ecA :: ecStatic[ecA] != old(ecStatic[ecA]) ==> EC_IS_ORACLE(market, ecA)

== function Midnight.multicall
# multicallCalls
@custom:ensures ecDelegate == old(ecDelegate) + calls.length
@custom:ensures EC_NO_CALLS
@custom:ensures EC_NO_STATIC
== statement Midnight.multicall /for \(uint256 i = 0; i < calls.length; i\+\+\) \{/
@custom:invariant i <= calls.length
@custom:invariant ecDelegate == old(ecDelegate) + i
@custom:invariant EC_NO_CALLS
@custom:invariant EC_NO_STATIC

# noExternalCall (and noOtherCall's "no delegatecall outside multicall"): the
# remaining non-view entry points count nothing and make no CALL.
@define EC_NONE @custom:ensures ecG == old(ecG)\n@custom:ensures EC_NO_CALLS\n@custom:ensures EC_NO_STATIC\n@custom:ensures ecDelegate == old(ecDelegate)
== function Midnight.setConfigurator
EC_NONE
== function Midnight.setFeeSetter
EC_NONE
== function Midnight.setFeeClaimer
EC_NONE
== function Midnight.setTickSpacingSetter
EC_NONE
== function Midnight.enableLltv
EC_NONE
== function Midnight.enableLiquidationCursor
EC_NONE
== function Midnight.setMarketTickSpacing
EC_NONE
== function Midnight.setMarketSettlementFee
EC_NONE
== function Midnight.setDefaultSettlementFee
EC_NONE
== function Midnight.setMarketContinuousFee
EC_NONE
== function Midnight.setDefaultContinuousFee
EC_NONE
== function Midnight.setConsumed
EC_NONE
== function Midnight.setIsAuthorized
EC_NONE
== function Midnight.updatePosition
EC_NONE

# ---------------------------------------------------------------- noOtherCall
# With the verifier's built-in frame counters (__valuecalls: CALLs that may carry
# value, by 1 where the value is not 0; __callcodes; __delegatecalls), which count
# every such call the frame executes, assembly included, not only the statements
# listed above: no entry point sends value or runs CALLCODE, and only multicall
# delegatecalls, to Midnight itself.
@define EC_NO_OTHER (forall address ecA :: __valuecalls[ecA] == old(__valuecalls[ecA]) && __callcodes[ecA] == old(__callcodes[ecA]))
@define EC_NO_DELEGATE (forall address ecA :: __delegatecalls[ecA] == old(__delegatecalls[ecA]))
== function Midnight.withdraw
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.take
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.repay
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.supplyCollateral
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.withdrawCollateral
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.liquidate
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.flashLoan
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.claimSettlementFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.claimContinuousFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.isHealthy
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.touchMarket
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setConfigurator
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setFeeSetter
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setFeeClaimer
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setTickSpacingSetter
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.enableLltv
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.enableLiquidationCursor
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setMarketTickSpacing
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setMarketSettlementFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setDefaultSettlementFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setMarketContinuousFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setDefaultContinuousFee
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setConsumed
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.setIsAuthorized
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.updatePosition
@custom:ensures EC_NO_OTHER
@custom:ensures EC_NO_DELEGATE
== function Midnight.multicall
@custom:ensures EC_NO_OTHER
@custom:ensures forall address ecA :: ecA != address(this) ==> __delegatecalls[ecA] == old(__delegatecalls[ecA])
@custom:ensures __delegatecalls[address(this)] == old(__delegatecalls[address(this)]) + calls.length
== statement Midnight.multicall /for \(uint256 i = 0; i < calls.length; i\+\+\) \{/
@custom:invariant EC_NO_OTHER
@custom:invariant forall address ecA :: ecA != address(this) ==> __delegatecalls[ecA] == old(__delegatecalls[ecA])
@custom:invariant __delegatecalls[address(this)] == old(__delegatecalls[address(this)]) + i
# withdrawCalls again, with the built-in CALL counter in place of the statement specs.
== function Midnight.withdraw
@custom:ensures __calls[market.loanToken] == old(__calls[market.loanToken]) + 1
@custom:ensures forall address ecA :: ecA != market.loanToken ==> __calls[ecA] == old(__calls[ecA])

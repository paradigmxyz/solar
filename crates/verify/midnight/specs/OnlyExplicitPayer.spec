# OnlyExplicitPayerCanLoseTokens (certora/specs/OnlyExplicitPayerCanLoseTokens.spec,
# confs/OnlyExplicitPayerCanLoseTokens.conf).
#
# Certora checks every transferFrom Midnight executes against an allowlist:
# msg.sender, a callback that returned CALLBACK_SUCCESS in this call, and (in
# take) the maker. Midnight pulls tokens only through
# SafeTransferLib.safeTransferFrom, called at six statements; each gets the
# allowlist as an assertion on its from argument, proved for every execution
# (callbacks reenter anything, multicall kept). A callback is allowed only
# after the require on its CALLBACK_SUCCESS answer, which every path to the
# pull passes.

@define PAYER_TAKE_OK (payer == msg.sender && !offer.buy && buyerCallback == address(0)) \
  || (payer == buyerCallback && buyerCallback != address(0)) \
  || (payer == offer.maker && offer.buy && buyerCallback == address(0))

== statement Midnight.take /SafeTransferLib.safeTransferFrom\(offer.market.loanToken, payer, address\(this\)/
# takeOnlyExplicitPayer (pull of the settlement fee)
@custom:assert PAYER_TAKE_OK

== statement Midnight.take /SafeTransferLib.safeTransferFrom\(offer.market.loanToken, payer, receiver, sellerAssets\)/
# takeOnlyExplicitPayer (pull of the seller's assets)
@custom:assert PAYER_TAKE_OK

== statement Midnight.repay /SafeTransferLib.safeTransferFrom\(market.loanToken, payer, address\(this\), units\)/
# otherEntryPointsOnlyPullFromCaller (repay): the caller, or the callback that answered onRepay
@custom:assert payer == msg.sender || (payer == callback && callback != address(0))

== statement Midnight.liquidate /SafeTransferLib.safeTransferFrom\(market.loanToken, payer, address\(this\), repaidUnits\)/
# otherEntryPointsOnlyPullFromCaller (liquidate): the caller, or the callback that answered onLiquidate
@custom:assert payer == msg.sender || (payer == callback && callback != address(0))

// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

/// TickLib.tickToPrice's exact value as one opaque spec function, so that callers of tickToPrice
/// (Midnight.take) see an uninterpreted application instead of the formula, a term of megabytes
/// once expanded (specs/Math.spec). The helpers are TickToPriceRules' qOf, rOf, sOf, tOf, expROf,
/// wPosBody, wCode, argOf and priceOfW verbatim, so a reveal yields the same terms; this file
/// imports nothing, so loading it for specs adds no proof obligation to TickLib's run.
library TickPriceSpec {
    function qOf(int256 x) internal pure returns (int256) {
        return (x + 322611214989459870) / 693147180559945309;
    }

    function rOf(int256 x) internal pure returns (int256) {
        return x - qOf(x) * 693147180559945309;
    }

    function sOf(int256 x) internal pure returns (int256) {
        return rOf(x) * rOf(x) / 2000000000000000000;
    }

    function tOf(int256 x) internal pure returns (int256) {
        return sOf(x) * rOf(x) / 3000000000000000000;
    }

    function expROf(int256 x) internal pure returns (int256) {
        return 1000000000000000000 + rOf(x) + sOf(x) + tOf(x);
    }

    function wPosBody(int256 x) internal pure returns (uint256) {
        return uint256(expROf(x)) * 2 ** uint256(qOf(x));
    }

    function wCode(int256 x) internal pure returns (uint256) {
        return x >= 0 ? wPosBody(x) : 1000000000000000000000000000000000000 / wPosBody(int256(0 - x));
    }

    function argOf(uint256 tick) internal pure returns (int256) {
        return int256(4987541511039073 * int256(3372 - int256(tick)));
    }

    function priceOfW(uint256 w) internal pure returns (uint256) {
        return ((1000000000000000000000000000000000000 + (1000000000000000000 + w - 1) / 2)
                / (1000000000000000000 + w) + (100000000000 - 1) / 2) / 100000000000 * 100000000000;
    }

    /// tickToPrice(tick) as its contract stated it before (MATH_PRICEOFW(MATH_W(MATH_TARG(tick))) in
    /// specs/Math.spec). Unbounded: a reveal equates application and body everywhere.
    /// @custom:opaque uninterpreted in specs, unfolded by reveal
    /// @custom:unbounded
    function priceOf(uint256 tick) internal pure returns (uint256) {
        return priceOfW(wCode(argOf(tick)));
    }
}

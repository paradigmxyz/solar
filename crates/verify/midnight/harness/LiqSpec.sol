// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD, ORACLE_PRICE_SCALE, maxLif} from "../src/libraries/ConstantsLib.sol";
import {CollateralParams} from "../src/interfaces/IMidnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Spec-only functions of the liq area, loaded with @custom:spec-import (never compiled into
/// Midnight). Opaque functions without parameters are uninterpreted constants: a property proved for
/// them holds for every value, the way a rule's free variables do.
library LiqSpec {
    /// The market id of the tracked position.
    /// @custom:opaque
    function trackedId() internal pure returns (bytes32) {
        return bytes32(0);
    }

    /// The user of the tracked position.
    /// @custom:opaque
    function trackedUser() internal pure returns (address) {
        return address(0);
    }

    /// Whether the oracle prices are fixed for the transaction (Certora's per-oracle price ghost):
    /// statement assumes tie each price() answer to priceOf(oracle) only under it, so every proof
    /// still covers the model where it is false, which constrains nothing.
    /// @custom:opaque
    function fixedPrices() internal pure returns (bool) {
        return false;
    }

    /// The fixed price of an oracle.
    /// @custom:opaque
    function priceOf(address oracle) internal pure returns (uint256) {
        return uint256(uint160(oracle));
    }

    /// The most significant set bit of b (0 for b < 2), as UtilsLib.msb computes it for b != 0.
    /// Opaque so that sums mention it as one term; @custom:reveal gives its 128 cases.
    /// @custom:opaque
    function msbOf(uint256 b) internal pure returns (uint256) {
        return b >= 170141183460469231731687303715884105728 ? 127 : b >= 85070591730234615865843651857942052864 ? 126 : b >= 42535295865117307932921825928971026432 ? 125 : b >= 21267647932558653966460912964485513216 ? 124 : b >= 10633823966279326983230456482242756608 ? 123 : b >= 5316911983139663491615228241121378304 ? 122 : b >= 2658455991569831745807614120560689152 ? 121 : b >= 1329227995784915872903807060280344576 ? 120 : b >= 664613997892457936451903530140172288 ? 119 : b >= 332306998946228968225951765070086144 ? 118 : b >= 166153499473114484112975882535043072 ? 117 : b >= 83076749736557242056487941267521536 ? 116 : b >= 41538374868278621028243970633760768 ? 115 : b >= 20769187434139310514121985316880384 ? 114 : b >= 10384593717069655257060992658440192 ? 113 : b >= 5192296858534827628530496329220096 ? 112 : b >= 2596148429267413814265248164610048 ? 111 : b >= 1298074214633706907132624082305024 ? 110 : b >= 649037107316853453566312041152512 ? 109 : b >= 324518553658426726783156020576256 ? 108 : b >= 162259276829213363391578010288128 ? 107 : b >= 81129638414606681695789005144064 ? 106 : b >= 40564819207303340847894502572032 ? 105 : b >= 20282409603651670423947251286016 ? 104 : b >= 10141204801825835211973625643008 ? 103 : b >= 5070602400912917605986812821504 ? 102 : b >= 2535301200456458802993406410752 ? 101 : b >= 1267650600228229401496703205376 ? 100 : b >= 633825300114114700748351602688 ? 99 : b >= 316912650057057350374175801344 ? 98 : b >= 158456325028528675187087900672 ? 97 : b >= 79228162514264337593543950336 ? 96 : b >= 39614081257132168796771975168 ? 95 : b >= 19807040628566084398385987584 ? 94 : b >= 9903520314283042199192993792 ? 93 : b >= 4951760157141521099596496896 ? 92 : b >= 2475880078570760549798248448 ? 91 : b >= 1237940039285380274899124224 ? 90 : b >= 618970019642690137449562112 ? 89 : b >= 309485009821345068724781056 ? 88 : b >= 154742504910672534362390528 ? 87 : b >= 77371252455336267181195264 ? 86 : b >= 38685626227668133590597632 ? 85 : b >= 19342813113834066795298816 ? 84 : b >= 9671406556917033397649408 ? 83 : b >= 4835703278458516698824704 ? 82 : b >= 2417851639229258349412352 ? 81 : b >= 1208925819614629174706176 ? 80 : b >= 604462909807314587353088 ? 79 : b >= 302231454903657293676544 ? 78 : b >= 151115727451828646838272 ? 77 : b >= 75557863725914323419136 ? 76 : b >= 37778931862957161709568 ? 75 : b >= 18889465931478580854784 ? 74 : b >= 9444732965739290427392 ? 73 : b >= 4722366482869645213696 ? 72 : b >= 2361183241434822606848 ? 71 : b >= 1180591620717411303424 ? 70 : b >= 590295810358705651712 ? 69 : b >= 295147905179352825856 ? 68 : b >= 147573952589676412928 ? 67 : b >= 73786976294838206464 ? 66 : b >= 36893488147419103232 ? 65 : b >= 18446744073709551616 ? 64 : b >= 9223372036854775808 ? 63 : b >= 4611686018427387904 ? 62 : b >= 2305843009213693952 ? 61 : b >= 1152921504606846976 ? 60 : b >= 576460752303423488 ? 59 : b >= 288230376151711744 ? 58 : b >= 144115188075855872 ? 57 : b >= 72057594037927936 ? 56 : b >= 36028797018963968 ? 55 : b >= 18014398509481984 ? 54 : b >= 9007199254740992 ? 53 : b >= 4503599627370496 ? 52 : b >= 2251799813685248 ? 51 : b >= 1125899906842624 ? 50 : b >= 562949953421312 ? 49 : b >= 281474976710656 ? 48 : b >= 140737488355328 ? 47 : b >= 70368744177664 ? 46 : b >= 35184372088832 ? 45 : b >= 17592186044416 ? 44 : b >= 8796093022208 ? 43 : b >= 4398046511104 ? 42 : b >= 2199023255552 ? 41 : b >= 1099511627776 ? 40 : b >= 549755813888 ? 39 : b >= 274877906944 ? 38 : b >= 137438953472 ? 37 : b >= 68719476736 ? 36 : b >= 34359738368 ? 35 : b >= 17179869184 ? 34 : b >= 8589934592 ? 33 : b >= 4294967296 ? 32 : b >= 2147483648 ? 31 : b >= 1073741824 ? 30 : b >= 536870912 ? 29 : b >= 268435456 ? 28 : b >= 134217728 ? 27 : b >= 67108864 ? 26 : b >= 33554432 ? 25 : b >= 16777216 ? 24 : b >= 8388608 ? 23 : b >= 4194304 ? 22 : b >= 2097152 ? 21 : b >= 1048576 ? 20 : b >= 524288 ? 19 : b >= 262144 ? 18 : b >= 131072 ? 17 : b >= 65536 ? 16 : b >= 32768 ? 15 : b >= 16384 ? 14 : b >= 8192 ? 13 : b >= 4096 ? 12 : b >= 2048 ? 11 : b >= 1024 ? 10 : b >= 512 ? 9 : b >= 256 ? 8 : b >= 128 ? 7 : b >= 64 ? 6 : b >= 32 ? 5 : b >= 16 ? 4 : b >= 8 ? 3 : b >= 4 ? 2 : b >= 2 ? 1 : 0;
    }

    /// The bit msbOf picks is set below b: 1 <= 2^msbOf(b) <= b for b != 0 (b < 2^256).
    /// @custom:broadcast
    /// @custom:requires b != 0
    /// @custom:ensures msbOf(b) < 256 && (1 << msbOf(b)) <= b && (1 << msbOf(b)) >= 1
    function msbBounds(uint256 b) internal pure {
        /// @custom:reveal msbOf(b)
        return;
    }

    /// maxDebt's term for one collateral: collateral value at price, times lltv, rounded down twice.
    function contribDown(uint256 c, uint256 p, uint256 lltv) internal pure returns (uint256) {
        return UtilsLib.mulDivDown(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, WAD);
    }

    /// The bad-debt loop's term: collateral value rounded up, divided by maxLif, rounded up.
    function contribUp(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure returns (uint256) {
        return UtilsLib.mulDivUp(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor));
    }

    /// Sum of contribDown over the set bits of b, highest bit first (isHealthy's loop order).
    /// @custom:opaque
    /// @custom:unbounded
    /// @custom:decreases b
    /// @custom:broadcast-use msbBounds
    function sumDown(CollateralParams[] memory ps, uint128[128] memory c, uint256 b) internal pure returns (uint256) {
        return b == 0 ? 0 : contribDown(c[msbOf(b)], priceOf(ps[msbOf(b)].oracle), ps[msbOf(b)].lltv) + sumDown(ps, c, b - (1 << msbOf(b)));
    }

    /// Sum of contribUp over the set bits of b, highest bit first.
    /// @custom:opaque
    /// @custom:unbounded
    /// @custom:decreases b
    /// @custom:broadcast-use msbBounds
    function sumUp(CollateralParams[] memory ps, uint128[128] memory c, uint256 b) internal pure returns (uint256) {
        return b == 0 ? 0 : contribUp(c[msbOf(b)], priceOf(ps[msbOf(b)].oracle), ps[msbOf(b)].lltv, ps[msbOf(b)].liquidationCursor) + sumUp(ps, c, b - (1 << msbOf(b)));
    }

    /// lltv * maxLif <= WAD^2 for lltv <= WAD and cursor < WAD (ExactMath's
    /// lifTimesLltvIsLessThanOrEqualToOne, which Certora assumes in RealizableBadDebt).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:ensures lltv * maxLif(lltv, cursor) <= WAD * WAD
    /// @custom:ensures maxLif(lltv, cursor) > 0
    function lltvTimesMaxLif(uint256 lltv, uint256 cursor) internal pure {}

    /// One collateral's maxDebt term is at most its bad-debt term:
    /// down(down(c, p, S), lltv, W) <= down(up(c, p, S), lltv, W) <= up(up(c, p, S), lltv, W)
    /// <= up(up(c, p, S), W, maxLif) since lltv * maxLif <= W^2. Requires the applications the
    /// bad-debt loop makes to return (their numerators fit).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:requires c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max
    /// @custom:ensures contribDown(c, p, lltv) <= contribUp(c, p, lltv, cursor)
    function termLe(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure {
        /// @custom:use lltvTimesMaxLif(lltv, cursor)
        return;
    }

    /// termLe where its preconditions hold, as a lemma whose requires always hold (for @custom:use
    /// on paths where the parameter bounds are only known under a hypothesis).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:ensures (lltv <= WAD && cursor < WAD && c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max && UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max) ==> contribDown(c, p, lltv) <= contribUp(c, p, lltv, cursor)
    function termLeIf(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure {
        if (lltv <= WAD && cursor < WAD && c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max) {
            /// @custom:use lltvTimesMaxLif(lltv, cursor)
            return;
        }
    }
}

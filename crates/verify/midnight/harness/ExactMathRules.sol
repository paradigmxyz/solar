// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {maxLif} from "../src/libraries/ConstantsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Certora's ExactMath.spec (helpers/Utils.sol and helpers/MulDiv.sol), one function per rule.
/// Calls to maxLif and UtilsLib.mulDivUp run the code (maxLif) and UtilsLib's contract
/// (specs/Math.spec); a path where a call reverts proves nothing, as in the Certora rules.
/// @custom:broadcast-use MulDivLemmas.MulDivDef
contract ExactMathRules {
    /// @custom:requires lltv <= 10 ** 18
    /// @custom:requires liquidationCursor < 10 ** 18
    function lifTimesLltvIsLessThanOrEqualToOne(uint256 lltv, uint256 liquidationCursor) internal pure {
        uint256 lif = maxLif(lltv, liquidationCursor);
        /// @custom:assert lltv * lif <= 10 ** 18 * 10 ** 18
    }

    function maxLifIsAtLeastWad(uint256 lltv, uint256 liquidationCursor) internal pure {
        uint256 lif = maxLif(lltv, liquidationCursor);
        /// @custom:assert lif >= 10 ** 18
    }

    function mulDivLifLLTV(uint256 a, uint256 lif, uint256 lltv) internal pure {
        uint256 x = UtilsLib.mulDivUp(a, lltv, 10 ** 18);
        uint256 y = UtilsLib.mulDivUp(a, 10 ** 18, lif);
        /// @custom:assert lltv * lif <= 10 ** 18 * 10 ** 18 ==> x <= y
    }

    /// @custom:requires lltv < 10 ** 18
    /// @custom:requires lltv == 10 ** 18 || lltv * lif <= 999 * 10 ** 15 * 10 ** 18
    /// @custom:ensures 10 ** 18 * 10 ** 18 / (10 ** 18 * 10 ** 18 - lif * lltv) <= 1000
    function maxRepaidImprecisionFactorIsAtMostOneThousand(uint256 lltv, uint256 lif) internal pure {}
}
